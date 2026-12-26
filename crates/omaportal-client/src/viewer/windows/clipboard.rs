//! The clipboard of Windows. Nothing looks at its contents until a paste.
use crate::{
    protocol::MAX_TRANSFER,
    viewer::{
        clipboard::{Content, files},
        display::error,
    },
};
use anyhow::{Context, Result, bail, ensure};
use sdl3_sys::everything::*;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::null_mut,
    slice, thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardFormatNameW,
                GetClipboardSequenceNumber, GetUpdatedClipboardFormats, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{Error, HSTRING},
};

/// Password managers add these to what they copy.
pub(super) const CONCEALED: &[&str] = &[
    "ExcludeClipboardContentFromMonitorProcessing",
    "Clipboard Viewer Ignore",
];

/// Windows has no names for its own formats.
const KNOWN: [(u16, &str); 4] = [
    (CF_HDROP.0, "CF_HDROP"),
    (CF_DIB.0, "CF_DIB"),
    (CF_DIBV5.0, "CF_DIBV5"),
    (CF_UNICODETEXT.0, "CF_UNICODETEXT"),
];
const PNG: &str = "PNG";
fn registered(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}
fn name(format: u32) -> String {
    if let Some((_, name)) = KNOWN.iter().find(|(known, _)| u32::from(*known) == format) {
        return (*name).to_owned();
    }
    let mut name = [0; 256];
    let len = unsafe { GetClipboardFormatNameW(format, &mut name) };
    String::from_utf16_lossy(&name[..len.max(0) as usize])
}

/// Everybody else has to wait for as long as this exists.
struct Open;
impl Open {
    fn now() -> Result<Self> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(10));
        }
        bail!("Another app is busy with the clipboard")
    }
    fn data(&self, format: u32) -> Option<Vec<u8>> {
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
    fn paths(&self) -> Vec<PathBuf> {
        // SAFETY: Nobody takes them away while the clipboard is open.
        unsafe {
            let Ok(files) = GetClipboardData(CF_HDROP.0.into()) else {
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
    fn offer(&self, format: u32, bytes: &[u8]) -> Result<()> {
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
}
/// Memory that other apps can have.
pub(super) fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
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
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// The one that all apps use. There is no other.
pub(super) struct Board;
impl Board {
    pub fn everybodys() -> Self {
        Self
    }
    /// Tests that need one need a computer for themselves, one after the other.
    #[cfg(test)]
    pub fn private() -> Self {
        let _open = Open::now().unwrap();
        unsafe { EmptyClipboard() }.unwrap();
        Self
    }
    pub fn changes(&self) -> i64 {
        unsafe { GetClipboardSequenceNumber() }.into()
    }
    pub fn formats(&self) -> Vec<String> {
        let (mut formats, mut count) = ([0; 128], 0);
        let known = unsafe { GetUpdatedClipboardFormats(&mut formats, &mut count) };
        let count = known.map_or(0, |()| count as usize);
        formats[..count]
            .iter()
            .map(|format| name(*format))
            .collect()
    }
    /// What a paste would send.
    pub fn read(&self) -> Result<Vec<u8>> {
        let open = Open::now()?;
        let paths = open.paths();
        if !paths.is_empty() {
            return files(&paths);
        }
        let png = open.data(registered(PNG));
        let png = png.filter(|png| png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let picture = || png_of(&bmp(&open.data(CF_DIB.0.into())?)?);
        let (kind, data) = if let Some(png) = png.or_else(picture) {
            (b'I', png)
        } else {
            let text = open.data(CF_UNICODETEXT.0.into());
            let text = text.context("Copy text, an image or regular files first")?;
            (b'T', text_of(&text).into_bytes())
        };
        ensure!(data.len() < MAX_TRANSFER, "Clipboard larger than 64 MiB");
        Ok([vec![kind], data].concat())
    }
    /// With a format that says where it comes from.
    pub fn write(&self, content: &Content, mark: &str) -> Result<()> {
        let offers = offered(content)?;
        let open = Open::now()?;
        unsafe { EmptyClipboard() }?;
        for (format, bytes) in offers {
            open.offer(format, &bytes)?;
        }
        if !mark.is_empty() {
            open.offer(registered(mark), &[1])?;
        }
        Ok(())
    }
}

/// Letters as Windows wants them, and the end of them.
fn wide(letters: impl Iterator<Item = u16>) -> impl Iterator<Item = u8> {
    letters.chain([0]).flat_map(u16::to_le_bytes)
}
/// Files as they are in CF_HDROP.
pub(super) fn list_of(files: &[PathBuf]) -> Vec<u8> {
    // Where the names begin, nothing about a place, and that they have wide letters.
    let start = [20_u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes);
    let names = files
        .iter()
        .flat_map(|file| wide(file.as_os_str().encode_wide()));
    start.chain(names).chain([0, 0]).collect()
}
fn offered(content: &Content) -> Result<Vec<(u32, Vec<u8>)>> {
    Ok(match content {
        Content::Text(text) => {
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            vec![(CF_UNICODETEXT.0.into(), wide(text.encode_utf16()).collect())]
        }
        Content::Image(png) => vec![
            (registered(PNG), png.to_vec()),
            (CF_DIBV5.0.into(), dib(png)?),
        ],
        Content::Files(files) => vec![(CF_HDROP.0.into(), list_of(files))],
    })
}

fn text_of(data: &[u8]) -> String {
    let letters = data
        .as_chunks()
        .0
        .iter()
        .map(|two| u16::from_le_bytes(*two));
    let letters: Vec<_> = letters.take_while(|letter| *letter != 0).collect();
    String::from_utf16_lossy(&letters).replace("\r\n", "\n")
}

/// A picture as apps copy it, with the beginning that it would have in a file.
fn bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let (header, bits, packing, colors) = (number(0)?, number(12)? >> 16, number(16)?, number(32)?);
    let masks = match (header, packing) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let colors = match colors {
        0 if bits <= 8 => 1 << bits,
        colors => colors.min(256),
    };
    let start = 14 + header.checked_add(masks + 4 * colors)?;
    let mut file = b"BM".to_vec();
    file.extend((14 + dib.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend(start.to_le_bytes());
    file.extend(dib);
    Some(file)
}
fn png_of(bmp: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: Everything lives until the end, and goes there.
    unsafe {
        let picture = SDL_LoadBMP_IO(SDL_IOFromConstMem(bmp.as_ptr().cast(), bmp.len()), true);
        if picture.is_null() {
            return None;
        }
        let file = SDL_IOFromDynamicMem();
        let mut png = None;
        if SDL_SavePNG_IO(picture, file, false) {
            let memory = SDL_GetPointerProperty(
                SDL_GetIOProperties(file),
                SDL_PROP_IOSTREAM_DYNAMIC_MEMORY_POINTER,
                null_mut(),
            );
            let len = SDL_GetIOSize(file).max(0) as usize;
            if !memory.is_null() {
                png = Some(slice::from_raw_parts(memory.cast(), len).to_vec());
            }
        }
        SDL_CloseIO(file);
        SDL_DestroySurface(picture);
        png
    }
}
/// A picture as apps paste it that don't know PNG.
fn dib(png: &[u8]) -> Result<Vec<u8>> {
    // SAFETY: Everything lives until the end, and goes there.
    unsafe {
        let loaded = SDL_LoadPNG_IO(SDL_IOFromConstMem(png.as_ptr().cast(), png.len()), true);
        ensure!(!loaded.is_null(), error());
        let picture = SDL_ConvertSurface(loaded, SDL_PIXELFORMAT_BGRA32);
        SDL_DestroySurface(loaded);
        ensure!(!picture.is_null(), error());
        let (w, h, pitch) = ((*picture).w, (*picture).h, (*picture).pitch as usize);
        let row = 4 * w as usize;
        let header = [
            [
                124,
                w as u32,
                h as u32,
                32 << 16 | 1,
                3,
                (row * h as usize) as u32,
            ],
            // No size on paper, all colors, and where each of them is in a pixel.
            [0, 0, 0, 0, 0xff_0000, 0xff00],
            // "sRGB".
            [0xff, 0xff00_0000, 0x7352_4742, 0, 0, 0],
            [0; 6],
            // Pictures, not drawings.
            [0, 0, 0, 4, 0, 0],
        ];
        let mut dib: Vec<u8> = header
            .concat()
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        dib.extend([0; 4]);
        let pixels = slice::from_raw_parts((*picture).pixels.cast::<u8>(), pitch * h as usize);
        // From the bottom.
        for line in pixels.chunks(pitch).rev() {
            dib.extend(&line[..row]);
        }
        SDL_DestroySurface(picture);
        Ok(dib)
    }
}

/// The kind of packet that the richest format we can transfer becomes.
pub(super) fn best(offered: impl Fn(&str) -> bool) -> Option<u8> {
    let known = [
        ("CF_HDROP", b'F'),
        (PNG, b'I'),
        ("CF_DIB", b'I'),
        ("CF_UNICODETEXT", b'T'),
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

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    // One pixel, red, green, blue and alpha: 255, 0, 0, 128.
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DQAAAEgQGAxVH8CQAAAABJRU5ErkJggg==";

    #[test]
    fn pictures_survive_apps_that_know_no_png() -> Result<()> {
        let png = STANDARD.decode(DOT)?;
        let dib = dib(&png)?;
        assert_eq!(dib[..4], 124_u32.to_le_bytes());
        assert_eq!(dib.len(), 124 + 4);
        assert_eq!(dib[124..], [0, 0, 255, 128]);
        let again = png_of(&bmp(&dib).unwrap()).context("Not a picture")?;
        assert_eq!(super::dib(&again)?, dib);
        // Many leave out how much one can see through it.
        let mut old = [40_u32, 1, 1, 32 << 16 | 1, 0, 0, 0, 0, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        old.extend([0, 0, 255, 0]);
        let whole = png_of(&bmp(&old).unwrap()).context("Not a picture")?;
        assert_eq!(super::dib(&whole)?[124..], [0, 0, 255, 255]);
        assert!(bmp(&[40, 0, 0]).is_none());
        Ok(())
    }

    #[test]
    fn text_has_the_ends_of_lines_of_each_system() -> Result<()> {
        let offers = offered(&Content::Text("a\nb\r\n👋"))?;
        let (format, data) = &offers[0];
        assert_eq!(*format, u32::from(CF_UNICODETEXT.0));
        assert_eq!(data.len(), 2 * "a.\nb.\n....".len() - 2);
        assert_eq!(text_of(data), "a\nb\n👋");
        // What comes after its end is no part of it.
        assert_eq!(text_of(&[b'x', 0, 0, 0, b'y', 0]), "x");
        Ok(())
    }

    #[test]
    fn knows_what_a_paste_would_send() {
        let kind = |formats: &[&str]| best(|name| formats.contains(&name));
        assert_eq!(kind(&["CF_UNICODETEXT", "HTML Format"]), Some(b'T'));
        assert_eq!(kind(&["CF_DIBV5", "CF_DIB", "HTML Format"]), Some(b'I'));
        assert_eq!(kind(&["CF_UNICODETEXT", "CF_HDROP"]), Some(b'F'));
        assert_eq!(kind(&["Rich Text Format"]), None);
    }

    #[test]
    #[ignore = "takes the clipboard away from whoever uses this computer"]
    fn everything_comes_back_as_it_was() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("omaportal file #1 é");
        std::fs::write(&path, [255, 0, 3])?;
        let other = folder.path().join("備忘錄");
        std::fs::write(&other, "x")?;
        let paths = [path, other];
        let png = STANDARD.decode(DOT)?;
        let board = Board::private();
        assert!(board.read().is_err());
        for (content, packet, format) in [
            (
                Content::Text("Emoji 👋\n"),
                "TEmoji 👋\n".as_bytes().to_vec(),
                "CF_UNICODETEXT",
            ),
            (
                Content::Image(&png),
                [b"I".to_vec(), png.clone()].concat(),
                "CF_DIB",
            ),
            (Content::Files(&paths), files(&paths)?, "CF_HDROP"),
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
}
