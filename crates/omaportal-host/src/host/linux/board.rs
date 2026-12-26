//! The clipboard of a Wayland session.
use super::{
    super::clipboard::{self, BEFORE, Gift, KEEP, LAST, PATIENCE, THEIRS},
    mirror, whole,
};
use crate::protocol::{
    MAX_TRANSFER,
    wire::{KEPT_HERE, KEPT_TOO_LARGE},
};
use anyhow::{Context, Result, bail};
use omaportal_session::{
    formats::{self, CONCEALED as HINT, best, offered, paths},
    settings::runtime,
    transfer::{Content, extract},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_callback::{self, WlCallback},
        wl_registry,
        wl_seat::WlSeat,
    },
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

/// A click waits for what was there before, so that has to come quickly.
const BRIEF: Duration = Duration::from_millis(300);

pub struct Board {
    connection: Connection,
    handle: QueueHandle<Events>,
    manager: Manager,
    device: Device,
    offer: Arc<Mutex<Option<Copied>>>,
}
/// What is on the clipboard, and its formats.
type Copied = (Offer, Vec<String>);

pub fn focused() -> bool {
    whole::focused().unwrap_or_else(mirror::focused)
}

/// What apps here call the content of such a packet.
fn formats(kind: u8) -> &'static [&'static str] {
    match kind {
        b'F' => &["text/uri-list"],
        b'I' => &["image/png"],
        _ => &formats::TEXT,
    }
}
/// What apps here get of a packet.
pub fn unpacked(packet: &[u8]) -> Result<Vec<u8>> {
    let (&kind, data) = packet.split_first().context("Nothing to paste")?;
    let mut staged = None;
    let content = match kind {
        b'T' | b'P' => Content::Text(str::from_utf8(data)?),
        b'I' => Content::Image(data),
        b'F' => {
            let root = runtime().context("No runtime directory")?;
            Content::Files(&staged.insert(extract(data, &root)?).files)
        }
        _ => bail!("Invalid clipboard data"),
    };
    let data = offered(&content)?.1.into_owned();
    if let Some(staged) = staged {
        staged.keep();
    }
    Ok(data)
}

/// A format, the end of a line, and the content.
pub fn noted(kind: u8, content: &[u8]) -> Vec<u8> {
    note(formats(kind)[0], content)
}
fn note(format: &str, content: &[u8]) -> Vec<u8> {
    [format.as_bytes(), b"\n", content].concat()
}
fn read_note(note: &[u8]) -> Option<(&str, &[u8])> {
    let end = note.iter().position(|byte| *byte == b'\n')?;
    Some((str::from_utf8(&note[..end]).ok()?, &note[end + 1..]))
}
/// What this process offers ends with it.
pub fn restore(note: Option<&[u8]>) {
    if let Some((format, content)) = note.and_then(read_note) {
        let _ = formats::serve(format, content);
    }
}

impl Board {
    /// And whether nothing is there.
    pub fn open() -> Result<(Self, bool)> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let manager: Manager = globals.bind(&handle, 1..=2, ())?;
        let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
        let device = manager.get_data_device(&seat, &handle, ());
        let mut events = Events::default();
        queue.roundtrip(&mut events)?;
        let offer = events.offer.clone();
        let empty = offer.lock().unwrap().is_none();
        events.begun = true;
        thread::spawn(move || while queue.blocking_dispatch(&mut events).is_ok() {});
        let board = Self {
            connection,
            handle,
            manager,
            device,
            offer,
        };
        Ok((board, empty))
    }

    fn copied(&self) -> Option<Copied> {
        self.offer.lock().unwrap().clone()
    }

    /// What the viewer gets, or why it doesn't.
    pub fn packet(&self) -> Result<Vec<u8>, u8> {
        let (offer, formats) = self.copied().ok_or(KEPT_HERE)?;
        let best = best(|format| has(&formats, format));
        let Some((format, kind)) = best.filter(|_| !has(&formats, HINT)) else {
            return Err(KEPT_HERE);
        };
        let data = self.read(&offer, format, MAX_TRANSFER - 1, PATIENCE, LAST)?;
        if kind == b'F' {
            return clipboard::files(&paths(&data).map_err(|_| KEPT_HERE)?);
        }
        let mut packet = vec![kind];
        packet.extend(data);
        Ok(packet)
    }

    fn read(
        &self,
        offer: &Offer,
        format: &str,
        limit: usize,
        patience: Duration,
        last: Duration,
    ) -> Result<Vec<u8>, u8> {
        let (mut reader, writer) = io::pipe().map_err(|_| KEPT_HERE)?;
        offer.receive(format.to_owned(), writer.as_fd());
        self.connection.flush().map_err(|_| KEPT_HERE)?;
        drop(writer);
        let begin = Instant::now();
        let mut data = vec![];
        let mut part = vec![0; 1 << 16];
        loop {
            let left = patience.min(last.saturating_sub(begin.elapsed()));
            let mut poll = libc::pollfd {
                fd: reader.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if unsafe { libc::poll(&mut poll, 1, left.as_millis() as i32) } <= 0 {
                return Err(KEPT_HERE);
            }
            match reader.read(&mut part) {
                Ok(0) => return Ok(data),
                Ok(n) => data.extend(&part[..n]),
                Err(_) => return Err(KEPT_HERE),
            }
            if data.len() > limit {
                return Err(KEPT_TOO_LARGE);
            }
        }
    }

    /// What this computer has now, to put it back.
    pub fn before(&self) -> Option<Vec<u8>> {
        let (offer, formats) = self.copied()?;
        if has(&formats, BEFORE) {
            return self.read(&offer, BEFORE, KEEP, BRIEF, BRIEF).ok();
        }
        let secret = has(&formats, HINT) || has(&formats, THEIRS);
        let (format, _) = best(|f| has(&formats, f)).filter(|_| !secret)?;
        let data = self.read(&offer, format, KEEP, BRIEF, BRIEF).ok()?;
        Some(note(format, &data))
    }

    pub fn put(&self, gift: &Arc<Gift>) -> Result<()> {
        let source = self.manager.create_data_source(&self.handle, gift.clone());
        let more = [
            (THEIRS, true),
            (HINT, gift.concealed),
            (BEFORE, gift.before.is_some()),
        ];
        let more = more
            .iter()
            .filter(|(_, there)| *there)
            .map(|(name, _)| name);
        for format in formats(gift.kind).iter().chain(more) {
            source.offer(format.to_string());
        }
        self.device.set_selection(Some(&source));
        Ok(self.connection.flush()?)
    }

    /// The key takes another way to Hyprland, and must not overtake this. The thread
    /// with the events reads the answer: A second one that reads can miss it.
    pub fn settle(&self) -> Result<()> {
        let (done, answer) = mpsc::channel();
        self.connection.display().sync(&self.handle, done);
        self.connection.flush()?;
        let answer = answer.recv_timeout(PATIENCE);
        answer.context("Hyprland doesn't answer")
    }
}

fn has(formats: &[String], format: &str) -> bool {
    formats.iter().any(|f| f == format)
}

#[derive(Default)]
struct Events {
    offer: Arc<Mutex<Option<Copied>>>,
    /// What was there before isn't new.
    begun: bool,
}

impl Dispatch<Device, ()> for Events {
    fn event(
        events: &mut Self,
        device: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::Selection { id } => {
                let offer = id.map(|offer| {
                    let formats = offer.data::<Mutex<Vec<String>>>().unwrap();
                    let formats = std::mem::take(&mut *formats.lock().unwrap());
                    (offer, formats)
                });
                let new = offer.as_ref().is_some_and(|(_, f)| !has(f, THEIRS));
                let old = std::mem::replace(&mut *events.offer.lock().unwrap(), offer);
                if let Some((old, _)) = old {
                    old.destroy();
                }
                if events.begun {
                    clipboard::changed(new);
                }
            }
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            device::Event::Finished => device.destroy(),
            _ => {}
        }
    }
    event_created_child!(Events, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, Mutex::default()),
    ]);
}
impl Dispatch<Offer, Mutex<Vec<String>>> for Events {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: offer::Event,
        formats: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            formats.lock().unwrap().push(mime_type);
        }
    }
}
impl Dispatch<Source, Arc<Gift>> for Events {
    fn event(
        _: &mut Self,
        source: &Source,
        event: source::Event,
        gift: &Arc<Gift>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } => {
                let gift = gift.clone();
                thread::spawn(move || hand(&gift, &mime_type, fd));
            }
            source::Event::Cancelled => {
                source.destroy();
                clipboard::lost(gift);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlCallback, mpsc::Sender<()>> for Events {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        done: &mpsc::Sender<()>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Whoever asked may have given up.
        let _ = done.send(());
    }
}
delegate_noop!(Events: Manager);
delegate_noop!(Events: ignore WlSeat);

/// An app that asks for nothing gets the end at once.
fn hand(gift: &Gift, format: &str, app: OwnedFd) {
    let data = match format {
        HINT => Some(Arc::new(b"secret".to_vec())),
        BEFORE => gift.before.clone().map(Arc::new),
        format if formats(gift.kind).contains(&format) => gift.give(),
        _ => None,
    };
    if let Some(data) = data {
        // Some apps don't want to wait for their own end, and set that for both.
        unsafe {
            let flags = libc::fcntl(app.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(app.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
        let _ = File::from(app).write_all(&data);
    }
}

#[test]
fn notes_can_be_read() {
    let written = noted(b'T', b"line\nline");
    let read = read_note(&written).unwrap();
    assert_eq!(read, (formats::TEXT[0], &b"line\nline"[..]));
    assert_eq!(read_note(b"text/plain"), None);
}
