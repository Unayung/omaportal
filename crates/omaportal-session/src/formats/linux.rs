//! The names that programs on Linux have for what is copied.
use crate::transfer::Content;
use anyhow::{Result, anyhow, ensure};
use std::{
    borrow::Cow,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
use url::Url;

/// Password managers add this to what they copy.
pub const CONCEALED: &str = "x-kde-passwordManagerHint";

/// The richest format we can transfer, and the kind of packet it becomes.
pub fn best(offered: impl Fn(&str) -> bool) -> Option<(&'static str, u8)> {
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
/// The files in a list of addresses.
pub fn paths(uris: &[u8]) -> Result<Vec<PathBuf>> {
    let lines = std::str::from_utf8(uris)?.lines();
    lines
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let path = Url::parse(line)?.to_file_path();
            path.map_err(|()| anyhow!("Only local files are supported"))
        })
        .collect()
}

// wl-copy offers these for any kind of text.
pub const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];
/// The names that apps here have for it, and what they get.
pub fn offered<'a>(content: &Content<'a>) -> Result<(&'static [&'static str], Cow<'a, [u8]>)> {
    Ok(match content {
        Content::Text(text) => (&TEXT, text.as_bytes().into()),
        Content::Image(png) => (&["image/png"], (*png).into()),
        Content::Files(files) => {
            let mut uris = String::new();
            for file in *files {
                let uri = Url::from_file_path(file);
                uris.push_str(uri.map_err(|()| anyhow!("Invalid file path"))?.as_str());
                uris.push_str("\r\n");
            }
            (&["text/uri-list"], uris.into_bytes().into())
        }
    })
}
/// wl-copy stays behind to serve the data after this process exits.
pub fn serve(mime: &str, data: &[u8]) -> Result<()> {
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
