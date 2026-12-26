//! The names that programs on Windows have for what is copied, and the way to it.
use anyhow::{Result, bail};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    slice, thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, GetClipboardFormatNameW,
                GetUpdatedClipboardFormats, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{Error, HSTRING},
};

/// Password managers add these to what they copy.
pub const CONCEALED: &[&str] = &[
    "ExcludeClipboardContentFromMonitorProcessing",
    "Clipboard Viewer Ignore",
];

pub const TEXT: u32 = CF_UNICODETEXT.0 as u32;
pub const FILES: u32 = CF_HDROP.0 as u32;
/// A picture for apps that don't know PNG.
pub const PIXELS: u32 = CF_DIB.0 as u32;
/// The same, and how much one can see through it.
pub const CLEAR_PIXELS: u32 = CF_DIBV5.0 as u32;
pub const PNG: &str = "PNG";

/// Windows has no names for its own formats.
const KNOWN: [(u32, &str); 4] = [
    (FILES, "CF_HDROP"),
    (PIXELS, "CF_DIB"),
    (CLEAR_PIXELS, "CF_DIBV5"),
    (TEXT, "CF_UNICODETEXT"),
];
pub fn registered(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}
fn name(format: u32) -> String {
    if let Some((_, name)) = KNOWN.iter().find(|(known, _)| *known == format) {
        return (*name).to_owned();
    }
    let mut name = [0; 256];
    let len = unsafe { GetClipboardFormatNameW(format, &mut name) };
    String::from_utf16_lossy(&name[..len.max(0) as usize])
}
/// The names of everything on the clipboard.
pub fn there() -> Vec<String> {
    let (mut formats, mut count) = ([0; 128], 0);
    let known = unsafe { GetUpdatedClipboardFormats(&mut formats, &mut count) };
    let count = known.map_or(0, |()| count as usize);
    formats[..count]
        .iter()
        .map(|format| name(*format))
        .collect()
}
/// The kind of packet that the best format we can transfer becomes. Tables come as pictures,
/// too, but whoever copies one wants the text.
pub fn best(offered: impl Fn(&str) -> bool) -> Option<u8> {
    let known = [
        ("CF_HDROP", b'F'),
        ("CF_UNICODETEXT", b'T'),
        (PNG, b'I'),
        ("CF_DIB", b'I'),
    ];
    let mut known = known.into_iter();
    known.find_map(|(format, kind)| offered(format).then_some(kind))
}

/// Everybody else has to wait for as long as this exists.
pub struct Open;
impl Open {
    /// Windows asks the owner for what it offers without giving it.
    pub fn by(owner: Option<HWND>) -> Result<Self> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(10));
        }
        bail!("Another app is busy with the clipboard")
    }
    pub fn now() -> Result<Self> {
        Self::by(None)
    }
    pub fn data(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: Nobody takes it away while the clipboard is open.
        unsafe {
            let data = HGLOBAL(GetClipboardData(format).ok()?.0);
            let start = GlobalLock(data);
            if start.is_null() {
                return None;
            }
            let copy = slice::from_raw_parts(start.cast(), GlobalSize(data)).to_vec();
            let _ = GlobalUnlock(data);
            Some(copy)
        }
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        // SAFETY: Nobody takes them away while the clipboard is open.
        unsafe {
            let Ok(files) = GetClipboardData(FILES) else {
                return vec![];
            };
            let files = HDROP(files.0);
            let path = |number| {
                let mut path = vec![0; DragQueryFileW(files, number, None) as usize + 1];
                let len = DragQueryFileW(files, number, Some(&mut path));
                OsString::from_wide(&path[..len as usize]).into()
            };
            (0..DragQueryFileW(files, u32::MAX, None))
                .map(path)
                .collect()
        }
    }
    pub fn offer(&self, format: u32, bytes: &[u8]) -> Result<()> {
        give(format, bytes)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}
/// The clipboard has to be open. It is if someone asks for what this process offers.
pub fn give(format: u32, bytes: &[u8]) -> Result<()> {
    let data = global(bytes)?;
    // SAFETY: It belongs to Windows if that takes it.
    unsafe {
        if SetClipboardData(format, Some(HANDLE(data.0))).is_ok() {
            return Ok(());
        }
        let _ = GlobalFree(Some(data));
    }
    bail!("Windows refused clipboard data")
}
/// Memory that other apps can have.
pub fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    // SAFETY: There is room for all of them.
    unsafe {
        let data = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let start = GlobalLock(data).cast::<u8>();
        if start.is_null() {
            let _ = GlobalFree(Some(data));
            return Err(Error::from_win32());
        }
        start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(data);
        Ok(data)
    }
}

/// Letters as Windows wants them, and the end of them.
fn wide(letters: impl Iterator<Item = u16>) -> impl Iterator<Item = u8> {
    letters.chain([0]).flat_map(u16::to_le_bytes)
}
/// Text as it is in CF_UNICODETEXT.
pub fn letters_of(text: &str) -> Vec<u8> {
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    wide(text.encode_utf16()).collect()
}
pub fn text_of(data: &[u8]) -> String {
    let letters = data.as_chunks().0.iter();
    let letters = letters.map(|two| u16::from_le_bytes(*two));
    let letters: Vec<_> = letters.take_while(|letter| *letter != 0).collect();
    String::from_utf16_lossy(&letters).replace("\r\n", "\n")
}
/// Files as they are in CF_HDROP.
pub fn list_of(files: &[PathBuf]) -> Vec<u8> {
    // Where the names begin, nothing about a place, and that they have wide letters.
    let start = [20_u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes);
    let names = files
        .iter()
        .flat_map(|file| wide(file.as_os_str().encode_wide()));
    start.chain(names).chain([0, 0]).collect()
}

/// Pixels as they are in CF_DIBV5: from the bottom to the top, with blue first.
pub fn pixels_of(w: usize, h: usize, rows: impl DoubleEndedIterator<Item: AsRef<[u8]>>) -> Vec<u8> {
    let header = [
        [124, w as u32, h as u32, 32 << 16 | 1, 3, (4 * w * h) as u32],
        // No size on paper, all colors, and where each of them is in a pixel.
        [0, 0, 0, 0, 0xff_0000, 0xff00],
        // "sRGB".
        [0xff, 0xff00_0000, 0x7352_4742, 0, 0, 0],
        [0; 6],
        // Pictures, not drawings.
        [0, 0, 0, 4, 0, 0],
    ];
    let header = header.concat().into_iter().flat_map(u32::to_le_bytes);
    let mut pixels: Vec<u8> = header.chain([0; 4]).collect();
    rows.rev().for_each(|row| pixels.extend(row.as_ref()));
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_has_the_ends_of_lines_of_each_system() {
        let data = letters_of("a\nb\r\n👋");
        assert_eq!(data.len(), 2 * "a.\nb.\n....".len() - 2);
        assert_eq!(text_of(&data), "a\nb\n👋");
        // What comes after its end is no part of it.
        assert_eq!(text_of(&[b'x', 0, 0, 0, b'y', 0]), "x");
    }

    #[test]
    fn knows_what_a_paste_would_send() {
        let kind = |formats: &[&str]| best(|name| formats.contains(&name));
        assert_eq!(kind(&["CF_UNICODETEXT", "HTML Format"]), Some(b'T'));
        assert_eq!(kind(&["CF_DIBV5", "CF_DIB", "HTML Format"]), Some(b'I'));
        assert_eq!(kind(&["CF_DIB", "PNG", "CF_UNICODETEXT"]), Some(b'T'));
        assert_eq!(kind(&["CF_UNICODETEXT", "CF_HDROP"]), Some(b'F'));
        assert_eq!(kind(&["Rich Text Format"]), None);
    }
}
