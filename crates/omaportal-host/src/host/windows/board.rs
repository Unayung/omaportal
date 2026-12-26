//! The clipboard of Windows. What this process offers belongs to a window that nobody sees:
//! Windows tells it about changes, and asks it for the content when an app pastes.
use super::{
    super::{
        clipboard::{self, BEFORE, Gift, KEEP, THEIRS},
        pictures::still,
    },
    apps, mirror, whole,
    windows::{handle, number},
};
use crate::protocol::{
    MAX_TRANSFER,
    wire::{KEPT_HERE, KEPT_TOO_LARGE},
};
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::HBITMAP,
        System::{
            DataExchange::{
                AddClipboardFormatListener, CountClipboardFormats, EmptyClipboard,
                GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable, SetClipboardData,
            },
            LibraryLoader::GetModuleHandleW,
            Ole::CF_BITMAP,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
            PostMessageW, RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
            WM_CLIPBOARDUPDATE, WM_DESTROYCLIPBOARD, WM_RENDERFORMAT, WNDCLASSW,
        },
    },
    core::w,
};
use anyhow::{Context, Result, bail};
use omaportal_session::{
    formats::{
        CLEAR_PIXELS, CONCEALED, FILES, Open, PNG, TEXT, give, letters_of, list_of, pixels_of,
        registered, text_of,
    },
    settings::runtime,
    transfer::extract,
};
use resvg::tiny_skia::Pixmap;
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};

/// What people copied before comes back with how it looked.
const LOOKS: [&str; 2] = ["HTML Format", "Rich Text Format"];

type Job = Box<dyn FnOnce() + Send>;
static WINDOW: OnceLock<u32> = OnceLock::new();
static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
thread_local! {
    /// What the window offers.
    static OWN: RefCell<Option<Arc<Gift>>> = const { RefCell::new(None) };
}

/// There is only one, and nobody else can use it while it is open.
pub struct Board;

pub fn focused() -> bool {
    whole::focused().unwrap_or_else(mirror::focused)
}

/// The thread of the window does this. Whoever waits for it can't wait for a slow app.
pub fn run<T: Send + 'static>(
    patience: Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let window = *WINDOW.get()?;
    let (done, answer) = mpsc::channel();
    let job = move || {
        // Whoever asked may have given up.
        let _ = done.send(job());
    };
    JOBS.lock().unwrap().push_back(Box::new(job));
    // SAFETY: It only leaves a message.
    unsafe { PostMessageW(Some(handle(window)), WM_APP, WPARAM(0), LPARAM(0)) }.ok()?;
    answer.recv_timeout(patience).ok()
}

fn has(name: &str) -> bool {
    unsafe { IsClipboardFormatAvailable(registered(name)) }.is_ok()
}

/// What apps here call the content of such a packet.
fn formats(kind: u8) -> Vec<u32> {
    match kind {
        b'F' => vec![FILES],
        b'I' => vec![registered(PNG), CLEAR_PIXELS],
        _ => vec![TEXT],
    }
}
/// What apps here get of a packet. A picture is a PNG until one wants its pixels.
pub fn unpacked(packet: &[u8]) -> Result<Vec<u8>> {
    let (&kind, data) = packet.split_first().context("Nothing to paste")?;
    Ok(match kind {
        b'T' | b'P' => letters_of(str::from_utf8(data)?),
        b'I' => data.to_vec(),
        b'F' => {
            let root = runtime().context("No runtime directory")?;
            let staged = extract(data, &root)?;
            let list = list_of(&staged.files);
            staged.keep();
            list
        }
        _ => bail!("Invalid clipboard data"),
    })
}

/// The number of a format, how many bytes follow, and those.
pub fn noted(kind: u8, content: &[u8]) -> Vec<u8> {
    note(formats(kind)[0], content)
}
fn note(format: u32, content: &[u8]) -> Vec<u8> {
    let size = content.len() as u32;
    [&format.to_le_bytes(), &size.to_le_bytes(), content].concat()
}
fn read_notes(mut notes: &[u8]) -> Vec<(u32, &[u8])> {
    let mut all = vec![];
    while let Some((format, rest)) = notes.split_first_chunk()
        && let Some((size, rest)) = rest.split_first_chunk()
        && let Some((content, rest)) = rest.split_at_checked(u32::from_le_bytes(*size) as usize)
    {
        all.push((u32::from_le_bytes(*format), content));
        notes = rest;
    }
    all
}
pub fn restore(notes: Option<&[u8]>) {
    let Ok(open) = Open::now() else {
        return;
    };
    // SAFETY: The clipboard is open.
    let _ = unsafe { EmptyClipboard() };
    for (format, content) in read_notes(notes.unwrap_or_default()) {
        let _ = open.offer(format, content);
        if format == registered(PNG)
            && let Some(pixels) = pixels(content)
        {
            let _ = open.offer(CLEAR_PIXELS, &pixels);
        }
    }
}

impl Board {
    /// And whether nothing is there.
    pub fn open() -> Result<(Self, bool)> {
        let (tell, window) = mpsc::channel();
        thread::spawn(move || {
            let made = listener();
            let there = made.is_ok();
            let _ = tell.send(made);
            let mut message = MSG::default();
            // SAFETY: The window belongs to this thread.
            while there && unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
                unsafe { DispatchMessageW(&message) };
            }
        });
        let _ = WINDOW.set(window.recv()??);
        Ok((Self, unsafe { CountClipboardFormats() } == 0))
    }

    /// What the viewer gets, or why it doesn't.
    pub fn packet(&self) -> Result<Vec<u8>, u8> {
        let open = Open::now().map_err(|_| KEPT_HERE)?;
        if CONCEALED.iter().any(|name| has(name)) {
            return Err(KEPT_HERE);
        }
        let paths = open.paths();
        if !paths.is_empty() {
            drop(open);
            return clipboard::files(&paths);
        }
        let (kind, data) = match open.data(TEXT) {
            Some(text) => (b'T', text_of(&text).into_bytes()),
            None => (b'I', picture(open).ok_or(KEPT_HERE)?),
        };
        if data.len() >= MAX_TRANSFER {
            return Err(KEPT_TOO_LARGE);
        }
        Ok([vec![kind], data].concat())
    }

    /// What this computer has now, to put it back.
    pub fn before(&self) -> Option<Vec<u8>> {
        let open = Open::now().ok()?;
        if has(BEFORE) {
            return open.data(registered(BEFORE));
        }
        if has(THEIRS) || CONCEALED.iter().any(|name| has(name)) {
            return None;
        }
        let formats = [FILES, TEXT].into_iter().chain(LOOKS.map(registered));
        let all = formats.filter_map(|format| Some(note(format, &open.data(format)?)));
        let mut notes = all.collect::<Vec<_>>().concat();
        if notes.is_empty() {
            notes = note(registered(PNG), &picture(open)?);
        }
        (notes.len() <= KEEP).then_some(notes)
    }

    /// Only the thread of the window can do this.
    pub fn put(&self, gift: &Arc<Gift>) -> Result<()> {
        let window = WINDOW.get().context("There is no window")?;
        let open = Open::by(Some(handle(*window)))?;
        // SAFETY: The clipboard is open. A format without content comes when an app wants it.
        unsafe {
            EmptyClipboard()?;
            OWN.set(Some(gift.clone()));
            let before = gift.before.as_ref().map(|_| registered(BEFORE));
            for format in formats(gift.kind).into_iter().chain(before) {
                let _ = SetClipboardData(format, None);
            }
        }
        // No history needs it, and none is worth asking the viewer for it.
        for mark in [THEIRS, CONCEALED[0]] {
            open.offer(registered(mark), &[1])?;
        }
        Ok(())
    }

    /// Keys only come to an app after this.
    pub fn settle(&self) -> Result<()> {
        Ok(())
    }
}

fn listener() -> Result<u32> {
    let class = WNDCLASSW {
        lpfnWndProc: Some(hear),
        hInstance: unsafe { GetModuleHandleW(None) }?.into(),
        lpszClassName: w!("OmaportalClipboard"),
        ..Default::default()
    };
    // SAFETY: The window is this thread's, which takes its messages until the end.
    unsafe {
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(class.hInstance),
            None,
        )?;
        AddClipboardFormatListener(window)?;
        Ok(number(window))
    }
}

extern "system" fn hear(window: HWND, message: u32, what: WPARAM, more: LPARAM) -> LRESULT {
    match message {
        WM_APP => {
            let next = || JOBS.lock().unwrap().pop_front();
            while let Some(job) = next() {
                job();
            }
        }
        WM_CLIPBOARDUPDATE => {
            // SAFETY: These only ask.
            let owner = unsafe { GetClipboardOwner() };
            let there = unsafe { CountClipboardFormats() } > 0;
            if owner.ok() != Some(window) {
                clipboard::changed(there && !has(THEIRS));
            }
        }
        WM_DESTROYCLIPBOARD => {
            if let Some(gift) = OWN.take() {
                clipboard::lost(&gift);
            }
        }
        WM_RENDERFORMAT => hand(what.0 as u32),
        // SAFETY: These are its own arguments.
        _ => return unsafe { DefWindowProcW(window, message, what, more) },
    }
    LRESULT(0)
}

/// An app wants what the window offers, and waits. It has the clipboard open.
fn hand(format: u32) {
    let Some(gift) = OWN.with_borrow(Clone::clone) else {
        return;
    };
    let data = if format == registered(BEFORE) {
        gift.before.clone()
    } else {
        let content = gift.give();
        content.and_then(|content| match format {
            CLEAR_PIXELS => pixels(&content),
            _ => Some(content.to_vec()),
        })
    };
    if let Some(data) = data {
        let _ = give(format, &data);
    }
}

/// The one on the clipboard, as PNG.
fn picture(open: Open) -> Option<Vec<u8>> {
    let png = open.data(registered(PNG));
    let png = png.filter(|png| png.starts_with(b"\x89PNG\r\n\x1a\n"));
    if png.is_some() {
        return png;
    }
    // SAFETY: Nobody takes it away while the clipboard is open.
    let picture = unsafe { GetClipboardData(CF_BITMAP.0.into()) }.ok()?;
    let (mut pixels, width, height) = apps::pixels(HBITMAP(picture.0))?;
    drop(open);
    // Whoever knows how much one can see through it knows PNG, too.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    still::png(pixels, width, height)
}
/// A PNG for apps that don't know those.
fn pixels(png: &[u8]) -> Option<Vec<u8>> {
    let picture = Pixmap::decode_png(png).ok()?;
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let rows = picture.pixels().chunks(width).map(|row| {
        let pixels = row.iter().map(|pixel| pixel.demultiply());
        let bytes = pixels.flat_map(|p| [p.blue(), p.green(), p.red(), p.alpha()]);
        bytes.collect::<Vec<_>>()
    });
    Some(pixels_of(width, height, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_can_be_read() {
        let notes = [note(TEXT, b"one"), note(FILES, b""), note(7, b"three")].concat();
        let read: [(u32, &[u8]); 3] = [(TEXT, b"one"), (FILES, b""), (7, b"three")];
        assert_eq!(read_notes(&notes), read);
        assert_eq!(read_notes(&notes[..notes.len() - 1]), read[..2]);
        assert_eq!(read_notes(&noted(b'F', b"x")), [(FILES, &b"x"[..])]);
        assert!(read_notes(&[]).is_empty());
    }

    #[test]
    fn pictures_survive_apps_that_know_no_png() {
        // Red that lets half of the light through, and green below it.
        let png = still::png(vec![0, 0, 128, 128, 0, 255, 0, 255], 1, 2).unwrap();
        let dib = pixels(&png).unwrap();
        assert_eq!(dib[124..], [0, 255, 0, 255, 0, 0, 255, 128]);
        assert_eq!(pixels(b"nothing"), None);
    }

    #[test]
    #[ignore = "takes the clipboard away from whoever uses this computer"]
    fn everything_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("備忘錄 #1");
        std::fs::write(&path, "x").unwrap();
        let files = clipboard::files(&[path]).unwrap();
        let png = still::png(vec![9, 8, 7, 255], 1, 1).unwrap();
        for packet in ["TEmoji 👋\n".as_bytes(), &[b"I", &png[..]].concat(), &files] {
            let content = unpacked(packet).unwrap();
            restore(Some(&noted(packet[0], &content)));
            assert_eq!(Board.packet().unwrap(), packet);
            let before = Board.before().unwrap();
            restore(None);
            assert_eq!(Board.packet(), Err(KEPT_HERE));
            assert_eq!(Board.before(), None);
            restore(Some(&before));
            assert_eq!(Board.packet().unwrap(), packet);
        }
        // A picture of an app that only knows pixels.
        let open = Open::now().unwrap();
        unsafe { EmptyClipboard() }.unwrap();
        open.offer(CLEAR_PIXELS, &pixels(&png).unwrap()).unwrap();
        drop(open);
        assert_eq!(Board.packet().unwrap()[1..], png);
    }
}
