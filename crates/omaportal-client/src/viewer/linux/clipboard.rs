// Wayland owns clipboard negotiation. Never inspect it until a paste gesture.
use crate::{
    protocol::MAX_TRANSFER,
    viewer::clipboard::{Content, files},
};
use anyhow::{Context, Result, ensure};
use omaportal_session::formats::paths;
pub(super) use omaportal_session::formats::{best, offered, serve};
use std::{
    io::Read,
    process::{Command, Stdio},
};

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
pub fn local() -> Result<Vec<u8>> {
    let formats = String::from_utf8(paste(&["--list-types"])?)?;
    let (mime, kind) = best(|mime| formats.lines().any(|m| m == mime))
        .context("Copy text, a PNG image or regular files first")?;
    let data = paste(&["-n", "-t", mime])?;
    if kind == b'F' {
        return files(&paths(&data)?);
    }
    let mut packet = vec![kind];
    packet.extend(data);
    Ok(packet)
}

/// Where a window can't follow the clipboard.
pub fn copy(content: &Content) -> Result<()> {
    let (formats, data) = offered(content)?;
    serve(formats[0], &data)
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
