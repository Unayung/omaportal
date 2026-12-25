// Wayland owns clipboard negotiation. Never inspect it until a paste gesture.
use crate::{
    protocol::MAX_TRANSFER,
    viewer::clipboard::{Content, files},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    io::{Read, Write},
    process::{Command, Stdio},
};
use url::Url;

fn paste(args: &[&str]) -> Result<Vec<u8>> {
    let mut child = Command::new("timeout")
        .args(["-k", "1", "4", "wl-paste"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(MAX_TRANSFER as u64 + 1)
        .read_to_end(&mut bytes);
    let status = child.wait()?;
    result?;
    ensure!(
        status.success() && bytes.len() < MAX_TRANSFER,
        "Clipboard unavailable or larger than 64 MiB"
    );
    Ok(bytes)
}
/// The richest format we can transfer, and the kind of packet it becomes.
pub(super) fn best(offered: impl Fn(&str) -> bool) -> Option<(&'static str, u8)> {
    [
        ("text/uri-list", b'F'),
        ("image/png", b'I'),
        ("text/plain;charset=utf-8", b'T'),
        ("text/plain", b'T'),
        ("UTF8_STRING", b'T'),
    ]
    .into_iter()
    .find(|(mime, _)| offered(mime))
}
pub fn local() -> Result<Vec<u8>> {
    let formats = String::from_utf8(paste(&["--list-types"])?)?;
    let (mime, kind) = best(|mime| formats.lines().any(|m| m == mime))
        .context("Copy text, a PNG image or regular files first")?;
    let data = paste(&["-n", "-t", mime])?;
    if kind == b'F' {
        let paths = std::str::from_utf8(&data)?
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
            .map(|s| {
                Url::parse(s)?
                    .to_file_path()
                    .map_err(|_| anyhow::anyhow!("Only local files are supported"))
            })
            .collect::<Result<Vec<_>>>()?;
        return files(&paths);
    }
    let mut packet = vec![kind];
    packet.extend(data);
    Ok(packet)
}

// wl-copy offers these for any kind of text.
const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];
/// The names that apps here have for it, and what they get.
pub(super) fn offered<'a>(
    content: &Content<'a>,
) -> Result<(&'static [&'static str], Cow<'a, [u8]>)> {
    Ok(match content {
        Content::Text(text) => (&TEXT, text.as_bytes().into()),
        Content::Image(png) => (&["image/png"], (*png).into()),
        Content::Files(files) => {
            let mut uris = String::new();
            for file in *files {
                let uri = Url::from_file_path(file);
                uris.push_str(
                    uri.map_err(|()| anyhow::anyhow!("Invalid file path"))?
                        .as_str(),
                );
                uris.push_str("\r\n");
            }
            (&["text/uri-list"], uris.into_bytes().into())
        }
    })
}
/// Where a window can't follow the clipboard.
pub fn copy(content: &Content) -> Result<()> {
    let (formats, data) = offered(content)?;
    serve(formats[0], &data)
}
/// wl-copy stays behind to serve the data after this process exits.
pub(super) fn serve(mime: &str, data: &[u8]) -> Result<()> {
    let mut copy = Command::new("timeout")
        .args(["-k", "1", "5", "wl-copy"])
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .spawn()?;
    let written = copy.stdin.take().unwrap().write_all(data);
    let status = copy.wait()?;
    written?;
    ensure!(status.success(), "Wayland refused clipboard data");
    Ok(())
}

#[test]
fn clipboard_formats() -> Result<()> {
    use crate::viewer::clipboard::publish;
    use std::{fs, path::Path};
    // Run with isolated stand-ins for wl-clipboard. Never talk to the user's
    // compositor or mutate the environment of another test thread.
    let Some(fixture) = std::env::var_os("OMAPORTAL_TEST_CLIPBOARD") else {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        for (name, script) in [
            ("wl-copy", r#"printf '%s' "$2" > mime; cat > data"#),
            (
                "wl-paste",
                r#"if [ "$1" = --list-types ]; then cat mime; else test "$3" = "$(cat mime)" && cat data; fi"#,
            ),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}\n"))?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
        for tool in ["timeout", "cat"] {
            std::os::unix::fs::symlink(format!("/usr/bin/{tool}"), dir.path().join(tool))?;
        }
        let status = Command::new(std::env::current_exe()?)
            .args(["--exact", "viewer::system::clipboard::clipboard_formats"])
            .current_dir(dir.path())
            .env("PATH", dir.path())
            .env("XDG_RUNTIME_DIR", dir.path())
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("OMAPORTAL_TEST_CLIPBOARD", dir.path())
            .status()?;
        ensure!(status.success(), "Clipboard format test failed");
        return Ok(());
    };
    assert_eq!(
        std::env::current_dir()?,
        Path::new(&fixture).canonicalize()?
    );
    assert_eq!(std::env::var_os("PATH"), Some(fixture));
    let path = std::env::current_dir()?.join("omaportal file #1");
    fs::write(&path, [255, 0, 3])?;
    for packet in [
        "TEmoji 👋\n".as_bytes().to_vec(),
        b"I\x89PNG\r\n\x1a\n".to_vec(),
        files(&[path])?,
    ] {
        publish(packet.clone(), None)?;
        assert_eq!(local()?, packet);
    }
    fs::remove_file("wl-paste")?;
    fs::remove_file("wl-copy")?;
    assert!(local().is_err());
    assert!(publish(b"Ttest".to_vec(), None).is_err());
    Ok(())
}
