//! The clipboard of Windows. Nothing looks at its contents until a paste.
use crate::{
    protocol::MAX_TRANSFER,
    viewer::{
        clipboard::{Content, files},
        display::error,
    },
};
use anyhow::{Context, Result, ensure};
use omaportal_session::formats::{
    CLEAR_PIXELS, FILES, Open, PIXELS, PNG, TEXT, letters_of, pixels_of, registered, text_of, there,
};
pub(super) use omaportal_session::formats::{CONCEALED, best, global, list_of};
use sdl3_sys::everything::*;
use std::{ptr::null_mut, slice};
use windows::Win32::System::DataExchange::{EmptyClipboard, GetClipboardSequenceNumber};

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
        there()
    }
    /// What a paste would send.
    pub fn read(&self) -> Result<Vec<u8>> {
        let open = Open::now()?;
        let paths = open.paths();
        if !paths.is_empty() {
            return files(&paths);
        }
        let text = open.data(TEXT).map(|text| text_of(&text).into_bytes());
        let (kind, data) = if let Some(text) = text {
            (b'T', text)
        } else {
            let png = open.data(registered(PNG));
            let png = png.filter(|png| png.starts_with(b"\x89PNG\r\n\x1a\n"));
            let picture = || png_of(&bmp(&open.data(PIXELS)?)?);
            let png = png.or_else(picture);
            (
                b'I',
                png.context("Copy text, an image or regular files first")?,
            )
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

fn offered(content: &Content) -> Result<Vec<(u32, Vec<u8>)>> {
    Ok(match content {
        Content::Text(text) => vec![(TEXT, letters_of(text))],
        Content::Image(png) => vec![(registered(PNG), png.to_vec()), (CLEAR_PIXELS, dib(png)?)],
        Content::Files(files) => vec![(FILES, list_of(files))],
    })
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
        let pixels = slice::from_raw_parts((*picture).pixels.cast::<u8>(), pitch * h as usize);
        let rows = pixels.chunks(pitch).map(|row| &row[..4 * w as usize]);
        let dib = pixels_of(w as usize, h as usize, rows);
        SDL_DestroySurface(picture);
        Ok(dib)
    }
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
