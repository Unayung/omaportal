//! The clipboards of both computers act as one. What the viewer's user copies in a
//! mirror goes over there at once. What they copied over there only comes when an app
//! here pastes it, and this computer gets its own clipboard back in the end.
use super::{super::record, mirror, whole};
use crate::protocol::{
    CONCEALED, FILES, MAX_TRANSFER, TEXT,
    wire::{KEPT, KEPT_FOLDER, KEPT_HERE, KEPT_NOTHING, KEPT_TOO_LARGE, WANTED},
};
use anyhow::{Context, Result, bail};
use omaportal_session::{
    formats::{self, CONCEALED as HINT, best, offered, paths},
    settings::runtime,
    transfer::{Content, extract, files},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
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

/// Comes with everything from the viewer, so that no mirror sends it back.
const THEIRS: &str = "application/x-omaportal-viewer";
/// What this computer had before that: a format, the end of a line, and the content.
/// The next mirror takes it over from here.
const BEFORE: &str = "application/x-omaportal-before";

/// A change that comes later than this after a press has another reason.
const SOON: Duration = Duration::from_secs(2);
/// Nobody opens a menu and pastes faster than this. Whoever reads earlier only keeps
/// a history, which is no reason to send anything over the network.
const HASTY: Duration = Duration::from_millis(300);
/// The same for a key, which waits until the others have had their answer.
const ALERT: Duration = Duration::from_millis(40);
/// How long an app may take before the next part of what it copied.
const PATIENCE: Duration = Duration::from_secs(4);
/// A click waits for what was there before, so that has to come quickly.
const BRIEF: Duration = Duration::from_millis(300);
const KEEP: usize = 16 << 20;
/// How long the viewer may take, at most.
const LAST: Duration = Duration::from_secs(60);

/// What the viewer's computer has, for apps here.
struct Gift {
    /// The number that the viewer has for it.
    change: u32,
    formats: &'static [&'static str],
    concealed: bool,
    since: Instant,
    /// Someone pressed a key since. It may be the one that pastes.
    keyed: AtomicBool,
    /// An app got it.
    given: AtomicBool,
    before: Option<Vec<u8>>,
    content: Mutex<State>,
    arrived: Condvar,
}
enum State {
    /// Nobody asked for it.
    There,
    /// The viewer was asked, and showed the last sign of life then.
    Coming(Instant),
    Here(Arc<Vec<u8>>),
}

impl Gift {
    fn new(change: u32, formats: &'static [&'static str], concealed: bool, state: State) -> Self {
        Self {
            change,
            formats,
            concealed,
            since: Instant::now(),
            keyed: AtomicBool::new(false),
            given: AtomicBool::new(false),
            before: None,
            content: Mutex::new(state),
            arrived: Condvar::new(),
        }
    }

    /// What an app gets that asks for this format.
    fn give(&self, format: &str, ask: impl FnOnce(u32)) -> Option<Arc<Vec<u8>>> {
        match format {
            HINT => return Some(Arc::new(b"secret".to_vec())),
            BEFORE => return self.before.clone().map(Arc::new),
            format if !self.formats.contains(&format) => return None,
            _ => {}
        }
        if !self.keyed.load(Relaxed) && self.since.elapsed() < HASTY {
            return None;
        }
        let mut content = self.content.lock().unwrap();
        if let State::There = *content {
            *content = State::Coming(Instant::now());
            ask(self.change);
        }
        let begin = Instant::now();
        loop {
            match &*content {
                State::Here(data) => {
                    self.given.store(true, Relaxed);
                    return Some(data.clone());
                }
                State::Coming(news) if news.elapsed() < PATIENCE && begin.elapsed() < LAST => {}
                // The next app may try again.
                _ => {
                    *content = State::There;
                    return None;
                }
            }
            let step = Duration::from_millis(200);
            content = self.arrived.wait_timeout(content, step).unwrap().0;
        }
    }

    /// What an app pasted stays, as if it had been copied here. Otherwise, what was
    /// there before comes back, as it does after a password.
    fn leaves(&self) -> Option<(String, Vec<u8>)> {
        if self.given.load(Relaxed)
            && !self.concealed
            && let State::Here(data) = &*self.content.lock().unwrap()
        {
            return Some((self.formats[0].to_owned(), data.to_vec()));
        }
        self.before.as_deref().and_then(earlier)
    }

    /// The viewer's answer. It has nothing to give if this is empty.
    fn arrive(&self, packet: &[u8]) {
        let state = match unpacked(packet) {
            Ok((formats, data)) if formats == self.formats => State::Here(Arc::new(data)),
            _ => State::There,
        };
        *self.content.lock().unwrap() = state;
        self.arrived.notify_all();
    }
}

#[derive(Default)]
struct Now {
    /// The number of the last change that an app here made.
    change: u32,
    /// The clipboard still has that, and the viewer knows of it.
    told: bool,
    offer: Option<(Offer, Vec<String>)>,
    /// What this process offers, until something else is copied.
    gift: Option<Arc<Gift>>,
    /// When the viewer's user last pressed something.
    pressed: Option<Instant>,
}

struct Board {
    connection: Connection,
    handle: QueueHandle<Events>,
    manager: Manager,
    device: Device,
    now: Mutex<Now>,
}
static BOARD: OnceLock<Option<Board>> = OnceLock::new();

fn board() -> Option<&'static Board> {
    BOARD.get()?.as_ref()
}

fn tell(why: u8, change: u32) {
    let [a, b, c, d] = change.to_be_bytes();
    record(KEPT, &[why, a, b, c, d]);
}

/// Numbers go on where those of an earlier mirror ended.
fn next(change: u32) -> u32 {
    let time = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    (change + 1).max(time.as_secs() as u32)
}

pub fn watch() {
    BOARD.get_or_init(|| {
        let board = Board::open();
        board
            .inspect_err(|e| eprintln!("The clipboard stays here: {e}"))
            .ok()
    });
}

/// The viewer's user pressed something, which may copy.
pub fn pressed() {
    if let Some(board) = board() {
        board.now().pressed = Some(Instant::now());
    }
}

/// A key follows, and may paste.
pub fn keyed() {
    let gift = board().and_then(|board| board.now().gift.clone());
    if let Some(gift) = gift.filter(|gift| !gift.keyed.load(Relaxed)) {
        thread::sleep(ALERT.saturating_sub(gift.since.elapsed()));
        gift.keyed.store(true, Relaxed);
    }
}

/// The viewer's clipboard has something new, unless this one's is newer.
pub fn offer(kinds: u32, change: u32, heard: u32) {
    let kinds = kinds as i32;
    let Some(board) = board() else {
        return;
    };
    let now = board.now();
    let newer = now.told && now.change != heard;
    let known = now.gift.as_ref().is_some_and(|gift| gift.change == change);
    drop(now);
    if !newer && !known {
        let formats: &[&str] = if kinds & TEXT != 0 {
            &formats::TEXT
        } else if kinds & FILES != 0 {
            &["text/uri-list"]
        } else {
            &["image/png"]
        };
        let concealed = kinds & CONCEALED != 0;
        board.put(Gift::new(change, formats, concealed, State::There));
    }
}

/// A part of the answer is here.
pub fn arrives() {
    if let Some(board) = board()
        && let Some(gift) = &board.now().gift
        && let State::Coming(news) = &mut *gift.content.lock().unwrap()
    {
        *news = Instant::now();
    }
}

pub fn provide(change: u32, packet: &[u8]) {
    if let Some(board) = board()
        && let Some(gift) = &board.now().gift
        && gift.change == change
    {
        gift.arrive(packet);
    }
}

/// Takes what the viewer pastes. The key comes right after this.
pub fn import(packet: &[u8]) -> bool {
    let imported = board()
        .context("There is no clipboard")
        .and_then(|b| b.import(packet));
    imported
        .inspect_err(|e| eprintln!("Could not paste: {e}"))
        .is_ok()
}

/// The end of the mirror.
pub fn leave() {
    let gift = board().and_then(|board| board.now().gift.take());
    if let Some((format, content)) = gift.and_then(|gift| gift.leaves()) {
        let _ = formats::serve(&format, &content);
    }
}

/// What apps here can have of a packet, and what they call it.
fn unpacked(packet: &[u8]) -> Result<(&'static [&'static str], Vec<u8>)> {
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
    let (formats, data) = offered(&content)?;
    let data = data.into_owned();
    if let Some(staged) = staged {
        staged.keep();
    }
    Ok((formats, data))
}

fn earlier(before: &[u8]) -> Option<(String, Vec<u8>)> {
    let end = before.iter().position(|byte| *byte == b'\n')?;
    let format = str::from_utf8(&before[..end]).ok()?;
    Some((format.to_owned(), before[end + 1..].into()))
}

impl Board {
    fn open() -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
        let handle = queue.handle();
        let manager: Manager = globals.bind(&handle, 1..=2, ())?;
        let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
        let device = manager.get_data_device(&seat, &handle, ());
        let mut events = Events::default();
        queue.roundtrip(&mut events)?;
        let now = Now {
            offer: events.first.take(),
            ..Now::default()
        };
        if now.offer.is_none() {
            // What the viewer once got from here is only there now.
            tell(KEPT_NOTHING, 0);
        }
        events.begun = true;
        thread::spawn(move || while queue.blocking_dispatch(&mut events).is_ok() {});
        Ok(Self {
            connection,
            handle,
            manager,
            device,
            now: Mutex::new(now),
        })
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    /// An app here copied something, or cleared the clipboard.
    fn changed(&'static self, offer: Option<(Offer, Vec<String>)>) {
        let mut now = self.now();
        let empty = offer.is_none();
        let theirs = offer.as_ref().is_some_and(|(_, f)| has(f, THEIRS));
        if let Some((old, _)) = std::mem::replace(&mut now.offer, offer) {
            old.destroy();
        }
        now.told = !empty && !theirs;
        if !now.told {
            return;
        }
        now.change = next(now.change);
        let change = now.change;
        let pressed = now.pressed.is_some_and(|at| at.elapsed() < SOON);
        drop(now);
        if pressed && whole::focused().unwrap_or_else(mirror::focused) {
            thread::spawn(move || self.publish(change));
        } else {
            tell(KEPT_HERE, change);
        }
    }

    /// Sends what was copied. Each waits for the one before.
    fn publish(&self, change: u32) {
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap();
        let current = |now: &Now| (now.told && now.change == change).then(|| now.offer.clone());
        let Some((offer, formats)) = current(&self.now()).flatten() else {
            return;
        };
        let packet = self.packet(&offer, &formats);
        // By now, it may be out of date.
        if current(&self.now()).is_some() {
            match packet {
                Ok(packet) => super::super::clipboard(&packet, change, false),
                Err(why) => tell(why, change),
            }
        }
    }

    /// What the viewer gets, or why it doesn't.
    fn packet(&self, offer: &Offer, formats: &[String]) -> Result<Vec<u8>, u8> {
        let best = best(|format| has(formats, format));
        let Some((format, kind)) = best.filter(|_| !has(formats, HINT)) else {
            return Err(KEPT_HERE);
        };
        let data = self.read(offer, format, MAX_TRANSFER - 1, PATIENCE, LAST)?;
        if kind == b'F' {
            let paths = paths(&data).map_err(|_| KEPT_HERE)?;
            let size = |path| std::fs::metadata(path).map_or(0, |file| file.len());
            return if paths.iter().any(|path| path.is_dir()) {
                Err(KEPT_FOLDER)
            } else if paths.iter().map(size).sum::<u64>() > MAX_TRANSFER as u64 {
                Err(KEPT_TOO_LARGE)
            } else {
                files(&paths).map_err(|_| KEPT_HERE)
            };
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
    fn before(&self) -> Option<Vec<u8>> {
        let now = self.now();
        if let Some(gift) = &now.gift {
            return gift.before.clone();
        }
        let (offer, formats) = now.offer.clone()?;
        drop(now);
        if has(&formats, BEFORE) {
            return self.read(&offer, BEFORE, KEEP, BRIEF, BRIEF).ok();
        }
        let secret = has(&formats, HINT) || has(&formats, THEIRS);
        let (format, _) = best(|f| has(&formats, f)).filter(|_| !secret)?;
        let data = self.read(&offer, format, KEEP, BRIEF, BRIEF).ok()?;
        Some([format.as_bytes(), b"\n", &data].concat())
    }

    fn put(&self, mut gift: Gift) {
        gift.before = self.before();
        gift.since = Instant::now();
        let gift = Arc::new(gift);
        let mut now = self.now();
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
        for format in gift.formats.iter().chain(more) {
            source.offer(format.to_string());
        }
        now.gift = Some(gift);
        now.told = false;
        self.device.set_selection(Some(&source));
        let _ = self.connection.flush();
    }

    fn import(&self, packet: &[u8]) -> Result<()> {
        let (formats, data) = unpacked(packet)?;
        let state = State::Here(Arc::new(data));
        self.put(Gift::new(0, formats, packet[0] == b'P', state));
        // The key takes another way to Hyprland, and must not overtake this. The thread
        // with the events reads the answer: A second one that reads can miss it.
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
    /// What was there before anything happened.
    first: Option<(Offer, Vec<String>)>,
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
                if !events.begun {
                    events.first = offer;
                } else if let Some(board) = BOARD.wait() {
                    board.changed(offer);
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
                if let Some(board) = board() {
                    board.now().gift.take_if(|own| Arc::ptr_eq(own, gift));
                }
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
    let ask = |change: u32| record(WANTED, &change.to_be_bytes());
    if let Some(data) = gift.give(format, ask) {
        // Some apps don't want to wait for their own end, and set that for both.
        unsafe {
            let flags = libc::fcntl(app.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(app.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
        let _ = File::from(app).write_all(&data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::output::{OUTPUT, Output};

    fn gift(formats: &'static [&'static str], state: State) -> Gift {
        let gift = Gift::new(7, formats, false, state);
        gift.keyed.store(true, Relaxed);
        gift
    }
    const NOBODY: fn(u32) = |_| panic!("nobody has to be asked");

    #[test]
    fn an_app_waits_for_the_viewer() {
        let gift = gift(&formats::TEXT, State::There);
        assert_eq!(gift.give("image/png", NOBODY), None);
        let (asked, asks) = std::sync::mpsc::channel();
        thread::scope(|scope| {
            let app = scope.spawn(|| gift.give("text/plain", |change| asked.send(change).unwrap()));
            assert_eq!(asks.recv().unwrap(), 7);
            // Another one asks, too, but not the viewer again.
            let other = scope.spawn(|| gift.give("UTF8_STRING", NOBODY));
            gift.arrive("T字".as_bytes());
            for app in [app, other] {
                assert_eq!(**app.join().unwrap().unwrap(), *"字".as_bytes());
            }
        });
        assert!(gift.given.load(Relaxed));
        assert_eq!(gift.give("TEXT", NOBODY).unwrap().len(), 3);
    }

    #[test]
    fn the_viewer_has_nothing_to_give() {
        let gift = gift(&formats::TEXT, State::There);
        let (asked, asks) = std::sync::mpsc::channel();
        for packet in [&b""[..], b"I\x89PNG"] {
            thread::scope(|scope| {
                let app = scope.spawn(|| gift.give("TEXT", |change| asked.send(change).unwrap()));
                asks.recv().unwrap();
                gift.arrive(packet);
                assert_eq!(app.join().unwrap(), None);
            });
        }
        assert!(!gift.given.load(Relaxed));
    }

    #[test]
    fn a_history_gets_nothing() {
        let gift = Gift::new(1, &formats::TEXT, true, State::There);
        assert_eq!(gift.give("text/plain", NOBODY), None);
        assert_eq!(**gift.give(HINT, NOBODY).unwrap(), *b"secret");
        gift.keyed.store(true, Relaxed);
        gift.arrive(b"Pword");
        assert!(gift.give("text/plain", NOBODY).is_some());
    }

    #[test]
    fn what_stays() {
        let here = || State::Here(Arc::new(b"theirs".to_vec()));
        let mut gift = gift(&formats::TEXT, here());
        gift.before = Some(b"text/plain\nline\nline".to_vec());
        let before = Some(("text/plain".to_owned(), b"line\nline".to_vec()));
        assert_eq!(gift.leaves(), before);
        gift.give("TEXT", NOBODY).unwrap();
        let theirs = (formats::TEXT[0].to_owned(), b"theirs".to_vec());
        assert_eq!(gift.leaves(), Some(theirs));
        gift.concealed = true;
        assert_eq!(gift.leaves(), before);
        gift.before = Some(b"text/plain".to_vec());
        assert_eq!(gift.leaves(), None);
    }

    #[test]
    #[ignore = "takes the clipboard away from whoever uses this computer"]
    fn every_paste_gets_through() {
        OUTPUT.get_or_init(|| Output::new(false));
        watch();
        let (done, pastes) = mpsc::channel();
        thread::spawn(move || {
            for i in 0..5000 {
                done.send(import(format!("T{i}").as_bytes())).unwrap();
            }
        });
        for i in 0..5000 {
            let imported = pastes.recv_timeout(Duration::from_secs(2));
            assert_eq!(imported, Ok(true), "paste {i}");
        }
    }

    #[test]
    fn numbers_only_grow() {
        let first = next(0);
        assert!(first > 1_700_000_000);
        assert_eq!(next(first + 5), first + 6);
    }
}
