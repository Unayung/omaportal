//! What is copied on one computer and pasted on the other.
use super::system::{self, selection::Selection};
use crate::{protocol::MAX_TRANSFER, trouble};
use anyhow::{Context, Result, bail, ensure};
use icu_normalizer::ComposingNormalizerBorrowed;
use omaportal_session::settings::runtime;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// Which computer has the newest copy, as far as this viewer can tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Newest {
    /// Nothing is copied on this one.
    #[default]
    Nowhere,
    /// The kind of packet it would become, if any.
    Here { kind: Option<u8>, concealed: bool },
    /// The Mac still has the original.
    There,
}

/// What other apps here can paste.
pub enum Content<'a> {
    Text(&'a str),
    /// As a PNG.
    Image(&'a [u8]),
    Files(&'a [PathBuf]),
}

pub fn files(paths: &[PathBuf]) -> Result<Vec<u8>> {
    ensure!((1..=64).contains(&paths.len()), "Select 1–64 files");
    let mut bytes = vec![b'F'];
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid filename")?;
        // Macs may write accents apart from their letters. Others see the parts.
        let name = ComposingNormalizerBorrowed::new_nfc().normalize(name);
        ensure!(
            name.len() <= 255 && !name.contains(':'),
            "Unsupported filename"
        );
        // Inspect the descriptor we will actually read. Refuse final
        // symlinks, and never block opening a FIFO dropped into the window.
        let file = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)?;
        let info = file.metadata()?;
        ensure!(info.is_file(), "Only regular files can be transferred");
        ensure!(
            info.len() <= MAX_TRANSFER as u64
                && bytes.len() + 6 + name.len() + info.len() as usize <= MAX_TRANSFER,
            "Transfer exceeds 64 MiB"
        );
        bytes.extend((name.len() as u16).to_be_bytes());
        bytes.extend((info.len() as u32).to_be_bytes());
        bytes.extend(name.as_bytes());
        ensure!(
            file.take(info.len() + 1).read_to_end(&mut bytes)? as u64 == info.len(),
            "File changed during transfer"
        );
    }
    Ok(bytes)
}
// Clipboard managers may keep their names after the viewer exits. Give delayed
// readers an hour, sweep on the next file transfer and cap the entire spool.
const RETENTION: std::time::Duration = std::time::Duration::from_secs(3600);
const SPOOL_LIMIT: u64 = 4 * MAX_TRANSFER as u64;

struct Staged {
    dir: tempfile::TempDir,
    files: Vec<PathBuf>,
}

fn prune(root: &Path, now: std::time::SystemTime) -> Result<u64> {
    let mut used = 0u64;
    for item in fs::read_dir(root)? {
        let item = item?;
        if !item.file_type()?.is_dir()
            || !item.file_name().as_encoded_bytes().starts_with(b"batch-")
        {
            continue;
        }
        let path = item.path();
        let files = path.join("files");
        if !path
            .join(".omaportal-v1")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
            || !files.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            continue;
        }
        if now
            .duration_since(item.metadata()?.modified()?)
            .unwrap_or_default()
            >= RETENTION
        {
            fs::remove_dir_all(path)?;
            continue;
        }
        for f in fs::read_dir(files)? {
            match f.and_then(|entry| entry.metadata()) {
                Ok(meta) => used = used.saturating_add(meta.len().max(4096)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(used)
}

/// The names and contents of the files in a packet.
pub fn unpack(mut data: &[u8]) -> Result<Vec<(&str, &[u8])>> {
    let mut files = vec![];
    while !data.is_empty() {
        ensure!(files.len() < 64 && data.len() >= 6, "Invalid file header");
        let n = u16::from_be_bytes(data[0..2].try_into()?) as usize;
        let len = u32::from_be_bytes(data[2..6].try_into()?) as usize;
        data = &data[6..];
        ensure!(
            (1..=255).contains(&n) && n + len <= data.len(),
            "Invalid file size"
        );
        let name = std::str::from_utf8(&data[..n])?;
        ensure!(
            !name.contains(['/', '\\', '\0']) && !matches!(name, "." | ".."),
            "Invalid filename"
        );
        files.push((name, &data[n..n + len]));
        data = &data[n + len..];
    }
    ensure!(!files.is_empty(), "Empty file list");
    Ok(files)
}
fn extract(data: &[u8], runtime: &Path) -> Result<Staged> {
    use std::os::unix::fs::DirBuilderExt;
    let unpacked = unpack(data)?;
    ensure!(runtime.is_absolute(), "Invalid runtime directory");
    let root = runtime.join("omaportal-transfers");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)?;
    ensure!(
        root.symlink_metadata()?.is_dir(),
        "Invalid transfer directory"
    );
    let lock = fs::File::open(&root)?;
    lock.lock()?;
    let mut used = prune(&root, std::time::SystemTime::now())?;
    let dir = tempfile::Builder::new()
        .prefix("batch-")
        .tempdir_in(&root)?;
    let files = dir.path().join("files");
    fs::create_dir(&files)?;
    fs::File::create_new(dir.path().join(".omaportal-v1"))?;
    let mut paths = vec![];
    for (name, bytes) in unpacked {
        used = used.saturating_add((bytes.len() as u64).max(4096));
        ensure!(
            used <= SPOOL_LIMIT,
            "Temporary file transfer storage full. Try again later."
        );
        let path = files.join(name);
        fs::File::create_new(&path)?.write_all(bytes)?;
        paths.push(path);
    }
    Ok(Staged { dir, files: paths })
}
/// Takes over what was copied on the Mac, unless something was copied here
/// after the given change.
pub fn publish(packet: Vec<u8>, selection: Option<(&Selection, u64)>) -> Result<()> {
    let (&kind, data) = packet.split_first().context("Missing clipboard type")?;
    let mut staged = None;
    let content = match kind {
        b'T' => Content::Text(std::str::from_utf8(data)?),
        b'I' if data.starts_with(b"\x89PNG\r\n\x1a\n") => Content::Image(data),
        b'F' => {
            let root = runtime().context("No runtime directory")?;
            Content::Files(&staged.insert(extract(data, &root)?).files)
        }
        _ => bail!("Invalid clipboard data"),
    };
    match selection {
        Some((selection, since)) => selection.publish(&content, since)?,
        None => system::clipboard::copy(&content)?,
    }
    if let Some(batch) = staged {
        let _ = batch.dir.keep();
    }
    Ok(())
}
pub fn notify(error: &str) {
    // Tests don't bother whoever runs them.
    if cfg!(test) || !trouble::tell("omaportal transfer", error) {
        eprintln!("Omaportal transfer failed: {error}");
    }
}
#[test]
fn file_round_trip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a b#界");
    let b = root.path().join("empty e\u{301}");
    fs::write(&a, [0, 255, 2])?;
    fs::write(&b, [])?;
    let link = root.path().join("symlink");
    std::os::unix::fs::symlink(&a, &link)?;
    assert!(files(&[link]).is_err());
    let packet = files(&[a, b])?;
    let staged = extract(&packet[1..], root.path())?;
    assert_eq!(staged.files.len(), 2);
    assert_eq!(fs::read(&staged.files[0])?, [0, 255, 2]);
    assert_eq!(staged.files[0].file_name(), Some("a b#界".as_ref()));
    assert_eq!(staged.files[1].file_name(), Some("empty é".as_ref()));
    for bytes in [
        &packet[1..packet.len() - 1],
        b"\0\x03\0\0\0\0../",
        b"\0\x02\0\0\0\0..",
        b"",
    ] {
        assert!(extract(bytes, root.path()).is_err());
    }
    Ok(())
}

#[test]
fn staged_files_expire_without_following_links() -> Result<()> {
    let root = tempfile::tempdir()?;
    let batch = extract(b"\x00\x01\x00\x00\x00\x01xy", root.path())?;
    let path = batch.dir.keep();
    let spool = path.parent().unwrap();
    let outside = root.path().join("unrelated");
    fs::create_dir(&outside)?;
    std::os::unix::fs::symlink(&outside, spool.join("batch-link"))?;
    let now = std::time::SystemTime::now();
    let sparse = path.join("files/sparse-fixture");
    fs::create_dir(spool.join("batch-unrelated"))?;
    fs::File::create_new(&sparse)?.set_len(SPOOL_LIMIT)?;
    assert!(extract(b"\x00\x01\x00\x00\x00\x01xy", root.path()).is_err());
    fs::remove_file(sparse)?;
    assert_eq!(prune(spool, now)?, 4096);
    assert_eq!(fs::read(path.join("files/x"))?, b"y");
    assert_eq!(
        prune(spool, now + RETENTION + std::time::Duration::from_secs(10))?,
        0
    );
    assert!(spool.join("batch-unrelated").exists());
    assert!(!path.exists() && outside.exists() && spool.join("batch-link").is_symlink());
    Ok(())
}
