//! The Mac's clipboard. Nothing looks at its contents until a paste.
use crate::{
    protocol::MAX_TRANSFER,
    viewer::clipboard::{Content, files},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    ffi::{CString, OsString, c_char, c_void},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    slice,
};

type Ptr = *mut c_void;
unsafe extern "C" {
    fn omaportal_board(everybody: bool) -> Ptr;
    fn omaportal_board_free(board: Ptr);
    fn omaportal_board_changes(board: Ptr) -> i64;
    fn omaportal_board_formats(board: Ptr, length: *mut usize) -> *mut u8;
    fn omaportal_board_read(board: Ptr, kind: *mut u8, length: *mut usize) -> *mut u8;
    fn omaportal_board_write(
        board: Ptr,
        kind: u8,
        data: *const u8,
        length: usize,
        mark: *const c_char,
    ) -> bool;
}

/// Password managers add this to what they copy.
pub(super) const CONCEALED: &[&str] = &["org.nspasteboard.ConcealedType"];

pub(super) struct Board(Ptr);
// It asks another process for everything.
unsafe impl Send for Board {}
unsafe impl Sync for Board {}
impl Drop for Board {
    fn drop(&mut self) {
        unsafe { omaportal_board_free(self.0) }
    }
}
/// Takes over what the other side allocated.
fn taken(data: *mut u8, len: usize) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    // SAFETY: It has that many bytes, and nobody else frees them.
    unsafe {
        let copy = slice::from_raw_parts(data, len).to_vec();
        libc::free(data.cast());
        Some(copy)
    }
}
impl Board {
    /// The one that all apps use.
    pub fn everybodys() -> Self {
        Self(unsafe { omaportal_board(true) })
    }
    #[cfg(test)]
    pub fn private() -> Self {
        Self(unsafe { omaportal_board(false) })
    }
    pub fn changes(&self) -> i64 {
        unsafe { omaportal_board_changes(self.0) }
    }
    pub fn formats(&self) -> Vec<String> {
        let mut len = 0;
        let names = taken(unsafe { omaportal_board_formats(self.0, &mut len) }, len);
        let names = String::from_utf8(names.unwrap_or_default()).unwrap_or_default();
        names.lines().map(str::to_owned).collect()
    }
    /// What a paste would send.
    pub fn read(&self) -> Result<Vec<u8>> {
        let (mut kind, mut len) = (0, 0);
        let data = unsafe { omaportal_board_read(self.0, &mut kind, &mut len) };
        let data = taken(data, len).context("Copy text, an image or regular files first")?;
        if kind == b'F' {
            let paths = data
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty());
            let paths: Vec<_> = paths
                .map(|path| PathBuf::from(OsString::from_vec(path.to_vec())))
                .collect();
            return files(&paths);
        }
        ensure!(data.len() < MAX_TRANSFER, "Clipboard larger than 64 MiB");
        Ok([vec![kind], data].concat())
    }
    /// With a format that says where it comes from.
    pub fn write(&self, content: &Content, mark: &str) -> Result<()> {
        let (kind, data) = offered(content);
        let mark = CString::new(mark)?;
        let (bytes, len) = (data.as_ptr(), data.len());
        ensure!(
            unsafe { omaportal_board_write(self.0, kind, bytes, len, mark.as_ptr()) },
            "macOS refused clipboard data"
        );
        Ok(())
    }
}
fn offered<'a>(content: &Content<'a>) -> (u8, Cow<'a, [u8]>) {
    match content {
        Content::Text(text) => (b'T', text.as_bytes().into()),
        Content::Image(png) => (b'I', (*png).into()),
        Content::Files(files) => {
            let mut paths = vec![];
            for file in *files {
                paths.extend(file.as_os_str().as_bytes());
                paths.push(0);
            }
            (b'F', paths.into())
        }
    }
}

/// The kind of packet that the richest format we can transfer becomes.
pub(super) fn best(offered: impl Fn(&str) -> bool) -> Option<u8> {
    let known = [
        ("public.file-url", b'F'),
        ("public.png", b'I'),
        ("public.tiff", b'I'),
        ("public.utf8-plain-text", b'T'),
    ];
    let mut known = known.into_iter();
    known.find_map(|(format, kind)| offered(format).then_some(kind))
}

pub fn local() -> Result<Vec<u8>> {
    Board::everybodys().read()
}
/// Without knowing where it comes from.
pub fn copy(content: &Content) -> Result<()> {
    Board::everybodys().write(content, "")
}

#[test]
fn everything_comes_back_as_it_was() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("omaportal file #1 é");
    std::fs::write(&path, [255, 0, 3])?;
    let other = folder.path().join("備忘錄");
    std::fs::write(&other, "x")?;
    let paths = [path, other];
    let png = {
        use base64::{Engine, engine::general_purpose::STANDARD};
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")?
    };
    let board = Board::private();
    assert!(board.read().is_err());
    for (content, packet, format) in [
        (
            Content::Text("Emoji 👋\n"),
            "TEmoji 👋\n".as_bytes().to_vec(),
            "public.utf8-plain-text",
        ),
        (
            Content::Image(&png),
            [b"I".to_vec(), png.clone()].concat(),
            "public.png",
        ),
        (Content::Files(&paths), files(&paths)?, "public.file-url"),
    ] {
        let before = board.changes();
        board.write(&content, "io.github.unayung.omaportal.test")?;
        assert!(board.changes() > before);
        assert_eq!(board.read()?, packet);
        let formats = board.formats();
        let has = |name: &str| formats.iter().any(|format| format == name);
        assert!(
            has(format) && has("io.github.unayung.omaportal.test"),
            "{formats:?}"
        );
        assert_eq!(best(has), Some(packet[0]));
    }
    Ok(())
}
