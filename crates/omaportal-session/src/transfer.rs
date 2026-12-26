//! What goes from the clipboard of one computer to that of the other: a letter that
//! says what it is, and then the content.
use crate::system;
use anyhow::{Context, Result, ensure};
use icu_normalizer::ComposingNormalizerBorrowed;
use omaportal_proto::protocol::MAX_TRANSFER;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// What other apps here can paste.
pub enum Content<'a> {
    Text(&'a str),
    /// As a PNG.
    Image(&'a [u8]),
    Files(&'a [PathBuf]),
}

/// A packet with these files.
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
        // Inspect the descriptor we will actually read.
        let file = system::open_itself(path)?;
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

/// Files that go away again, unless somebody keeps them.
pub struct Staged {
    dir: tempfile::TempDir,
    pub files: Vec<PathBuf>,
}
impl Staged {
    pub fn keep(self) -> PathBuf {
        self.dir.keep()
    }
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
            // Windows keeps those that an app has open.
            let _ = fs::remove_dir_all(path);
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
/// What a file can be called here, if other systems allow more.
pub use crate::system::file_name;
/// Writes the files of a packet where only this user can see them.
pub fn extract(data: &[u8], runtime: &Path) -> Result<Staged> {
    let unpacked = unpack(data)?;
    ensure!(runtime.is_absolute(), "Invalid runtime directory");
    let root = runtime.join("omaportal-transfers");
    system::private_folder(&root)?;
    let lock = system::lock_of(&root)?;
    ensure!(
        root.symlink_metadata()?.is_dir(),
        "Invalid transfer directory"
    );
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
        let name = file_name(name);
        let mut path = files.join(&*name);
        // Other systems may tell names apart that are the same here.
        for number in 2.. {
            if !path.exists() {
                break;
            }
            path = files.join(format!("{number} {name}"));
        }
        fs::File::create_new(&path)?.write_all(bytes)?;
        paths.push(path);
    }
    Ok(Staged { dir, files: paths })
}

#[test]
fn file_round_trip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a b#界");
    let b = root.path().join("empty e\u{301}");
    fs::write(&a, [0, 255, 2])?;
    fs::write(&b, [])?;
    #[cfg(unix)]
    {
        let link = root.path().join("symlink");
        std::os::unix::fs::symlink(&a, &link)?;
        assert!(files(&[link]).is_err());
    }
    assert!(files(&[root.path().into()]).is_err());
    let packet = files(&[a, b])?;
    let staged = extract(&packet[1..], root.path())?;
    assert_eq!(staged.files.len(), 2);
    assert_eq!(fs::read(&staged.files[0])?, [0, 255, 2]);
    assert_eq!(staged.files[0].file_name(), Some("a b#界".as_ref()));
    assert_eq!(staged.files[1].file_name(), Some("empty é".as_ref()));
    // Two of one name both arrive.
    let staged = extract(b"\0\x01\0\0\0\x01ax\0\x01\0\0\0\x01ay", root.path())?;
    assert_eq!(fs::read(&staged.files[0])?, b"x");
    assert_eq!(fs::read(&staged.files[1])?, b"y");
    assert_eq!(staged.files[1].file_name(), Some("2 a".as_ref()));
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

#[cfg(unix)]
#[test]
fn staged_files_expire_without_following_links() -> Result<()> {
    let root = tempfile::tempdir()?;
    let batch = extract(b"\x00\x01\x00\x00\x00\x01xy", root.path())?;
    let path = batch.keep();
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
