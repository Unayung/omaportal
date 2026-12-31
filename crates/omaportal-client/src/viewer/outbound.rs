use super::{
    clipboard::{self, Newest},
    downloads::{self, Delivery},
    errands::ARRIVALS,
    system::{self, selection::Selection},
};
use crate::protocol::{
    Abilities, COMMAND, CONCEALED, CONTROL, Command, FILES, IMAGE, MAX_TRANSFER, SHIFT, TEXT,
    Typed,
    wire::{CHUNK, KEPT_FOLDER, KEPT_NOTHING, KEPT_TOO_LARGE, KEPT_VISITOR},
};
use crate::local::Stream;
use anyhow::{Result, ensure};
use std::{
    collections::VecDeque,
    io::{self, Write},
    net::Shutdown,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

// How long the Mac may take to answer a copy shortcut.
const COPYING: Duration = Duration::from_secs(1);

type Paths = Option<Vec<PathBuf>>;
enum Job {
    Input(Command, u64),
    Barrier(u64, u64),
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Purpose {
    #[default]
    Paste,
    Drop,
}
/// Something to read before it can leave.
enum Request {
    Paste(u64, Paths),
    /// The change on Linux that was offered.
    Gift(u64),
}
/// The clipboard that Linux offered, for an app on the Mac that waits for it.
/// Input goes on meanwhile. Keys reach that app after the content.
struct Gift {
    change: u32,
    // None while it is read or on its way. Empty if there is nothing to give.
    bytes: Option<Vec<u8>>,
}
fn urgent(cmd: Command) -> bool {
    matches!(
        cmd,
        Command::Key(_, false, ..)
            | Command::Button(_, false, ..)
            | Command::Mute(_)
            | Command::Reset
    )
}

// What is done with the app itself. Nothing else can be left out, such as the
// size of the window or a question that gets an answer.
fn for_the_app(cmd: Command) -> bool {
    use Command::*;
    match cmd {
        Key(..) | Text(_) | Move(..) | Button(..) | Wheel(..) | Offer(..) | Reset => true,
        Menu(row) => row > 0,
        _ => false,
    }
}

enum Publish {
    /// Replaces what was copied on Linux until this change.
    Copy(Vec<u8>, u64),
    Files(Vec<u8>, Arc<Delivery>),
    Notice(&'static str),
}
/// What the Mac sent, until it is where it belongs. The helpers for that can be
/// slow, and the stream must not wait for them.
#[derive(Default)]
struct Publications {
    // The first one says that the session is over.
    queue: Mutex<(bool, VecDeque<Publish>)>,
    news: Condvar,
}
impl Publications {
    const MANY: usize = 8;
    fn push(&self, item: Publish) {
        let items = &mut self.queue.lock().unwrap().1;
        match item {
            // Only the last copy counts.
            Publish::Copy(..) => items.retain(|old| !matches!(old, Publish::Copy(..))),
            Publish::Notice(_) if items.len() >= Self::MANY => return,
            _ => {}
        }
        items.push_back(item);
        self.news.notify_one();
    }
    /// The end of the session leaves files that are here already.
    fn close(&self) {
        let mut queue = self.queue.lock().unwrap();
        queue.0 = true;
        queue.1.retain(|item| matches!(item, Publish::Files(..)));
        self.news.notify_one();
    }
    fn next(&self) -> Option<Publish> {
        let queue = self.queue.lock().unwrap();
        let empty = |q: &mut (bool, VecDeque<Publish>)| !q.0 && q.1.is_empty();
        self.news.wait_while(queue, empty).unwrap().1.pop_front()
    }
}
#[derive(Default)]
struct Queue {
    closed: bool,
    next: u64,
    barrier: Option<u64>,
    purpose: Purpose,
    prepared: Option<Vec<u8>>,
    gift: Option<Gift>,
    // Of the last upload that began.
    upload: u64,
    normal: VecDeque<Job>,
    acks: VecDeque<(u64, u64, Instant)>,
    pings: VecDeque<(u64, Instant, bool)>,
    pace: Pace,
}
#[derive(Default)]
struct State {
    queue: Mutex<Queue>,
    ready: Condvar,
    geometry: AtomicU64,
    max_ack_wait: AtomicU64,
    takes_offers: AtomicBool,
    takes_text: AtomicBool,
    has_menus: AtomicBool,
    has_links: AtomicBool,
    tells_drags: AtomicBool,
    takes_phases: AtomicBool,
    takes_files: AtomicBool,
    linux: AtomicBool,
}
pub struct Sender {
    state: Arc<State>,
    transfers: Option<Transfers>,
}
struct Transfers {
    prepare: SyncSender<Request>,
    publish: Arc<Publications>,
    selection: Option<Arc<Selection>>,
    // The change on Linux that the Mac may ask for, once. Zero if there is none.
    offered: AtomicU64,
    // The last change on the Mac that it told us about.
    heard: AtomicU32,
    copying: Mutex<Option<Instant>>,
    // The drags whose files are on their way, oldest first.
    drags: Mutex<VecDeque<Arc<Delivery>>>,
}
impl Transfers {
    fn start(
        state: &Arc<State>,
        selection: Option<Arc<Selection>>,
        prepare_fn: impl Fn(Paths) -> Result<Vec<u8>> + Send + 'static,
    ) -> Self {
        // Focus can move on from one paste after the other while the first is
        // still being read.
        let (prepare, requests) = sync_channel::<Request>(8);
        let publish = Arc::<Publications>::default();
        let s = state.clone();
        let source = selection.clone();
        thread::spawn(move || {
            let newest = || source.as_ref().map(|s| s.newest()).unwrap_or_default();
            let read = |paths: Paths| {
                let marks = paths.is_none() && s.takes_offers.load(Ordering::Relaxed);
                let secret = || {
                    let newest = newest().1;
                    marks && matches!(newest, Newest::Here { concealed, .. } if concealed)
                };
                let mut concealed = secret();
                let mut bytes = prepare_fn(paths)?;
                // It may have been copied just before it was read.
                concealed |= secret();
                ensure!(
                    (1..=MAX_TRANSFER).contains(&bytes.len()),
                    "Invalid clipboard size"
                );
                if concealed && bytes[0] == b'T' {
                    bytes[0] = b'P';
                }
                Ok(bytes)
            };
            for request in requests {
                if s.queue.lock().unwrap().closed {
                    break;
                }
                match request {
                    Request::Paste(id, paths) => {
                        let result = read(paths);
                        let mut q = s.queue.lock().unwrap();
                        if q.closed || q.barrier != Some(id) {
                            continue;
                        }
                        let failed = result.map(|bytes| q.prepared = Some(bytes)).err();
                        if failed.is_some() {
                            q.barrier = None;
                        }
                        drop(q);
                        s.ready.notify_one();
                        if let Some(e) = failed {
                            clipboard::notify(&e.to_string());
                        }
                    }
                    Request::Gift(change) => {
                        // Whatever was copied in the meantime was never offered.
                        let files = s.takes_files.load(Ordering::Relaxed);
                        let offered = |bytes: &Vec<u8>| {
                            matches!((bytes[0], files), (b'T' | b'P' | b'I', _) | (b'F', true))
                                && newest().0 == change
                        };
                        let bytes = read(None).ok().filter(offered).unwrap_or_default();
                        if let Some(gift) = &mut s.queue.lock().unwrap().gift
                            && gift.change == change as u32
                        {
                            gift.bytes = Some(bytes);
                            s.ready.notify_one();
                        }
                    }
                }
            }
        });
        let publications = publish.clone();
        let target = selection.clone();
        ARRIVALS.run(move || {
            while let Some(item) = publications.next() {
                match item {
                    Publish::Copy(bytes, since) => {
                        let target = target.as_deref().map(|target| (target, since));
                        if let Err(e) = clipboard::publish(bytes, target) {
                            clipboard::notify(&e.to_string());
                        }
                    }
                    Publish::Files(bytes, delivery) => {
                        let saved = downloads::save(&bytes);
                        if let Err(e) = &saved {
                            clipboard::notify(&e.to_string());
                        }
                        delivery.arrived(saved.unwrap_or_default());
                    }
                    Publish::Notice(text) => clipboard::notify(text),
                }
            }
        });
        Self {
            prepare,
            publish,
            selection,
            offered: AtomicU64::new(0),
            heard: AtomicU32::new(0),
            copying: Mutex::default(),
            drags: Mutex::default(),
        }
    }
    // Once Linux knows what it means. News about a change can overtake the
    // content of an earlier one.
    fn hear(&self, change: u32) {
        self.heard.fetch_max(change, Ordering::Release);
        // This is the answer. From now on, it counts what is copied here.
        *self.copying.lock().unwrap() = None;
    }
    // A paste right after a copy must not send what Linux had before it.
    fn mac_has_newest(&self) -> bool {
        let copying = *self.copying.lock().unwrap();
        copying.is_some_and(|at| at.elapsed() < COPYING)
            || self
                .selection
                .as_ref()
                .is_some_and(|s| matches!(s.newest().1, Newest::There | Newest::Nowhere))
    }
}
fn stalled() -> anyhow::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "omaportal input stalled").into()
}
impl Drop for Sender {
    fn drop(&mut self) {
        self.state.queue.lock().unwrap().closed = true;
        self.state.ready.notify_all();
        if let Some(t) = &self.transfers {
            t.publish.close();
            // Whatever they were dropped on needn't wait any longer.
            for delivery in t.drags.lock().unwrap().drain(..) {
                delivery.arrived(vec![]);
            }
        }
    }
}
/// The first thing to say. Whoever sits there sees who is using that computer, and
/// Linux takes the keys of a Mac for what they mean there.
pub fn introduce(mut socket: &Stream) -> io::Result<()> {
    let name = crate::settings::computer().replace(char::is_control, " ");
    let name: String = name.chars().take(60).collect();
    writeln!(socket, "FROM {} {name}", std::env::consts::OS)
}
impl Sender {
    pub fn start(
        socket: &Stream,
        transfers: bool,
        selection: Option<Arc<Selection>>,
    ) -> Result<Self> {
        Self::with_prepare(socket, transfers, selection, |paths| match paths {
            Some(files) => clipboard::files(&files),
            None => system::clipboard::local(),
        })
    }
    fn with_prepare(
        socket: &Stream,
        transfers: bool,
        selection: Option<Arc<Selection>>,
        prepare_fn: impl Fn(Paths) -> Result<Vec<u8>> + Send + 'static,
    ) -> Result<Self> {
        let mut wire = socket.try_clone()?;
        let state = Arc::<State>::default();
        let transfers = transfers.then(|| Transfers::start(&state, selection, prepare_fn));
        let s = state.clone();
        thread::spawn(move || {
            if write_loop(&s, &mut wire).is_err() {
                let _ = wire.shutdown(Shutdown::Both);
            }
        });
        let tx = Self { state, transfers };
        if tx.transfers() {
            tx.send(Command::Clipboard)?;
        }
        Ok(tx)
    }
    pub fn transfers(&self) -> bool {
        self.transfers.is_some()
    }
    pub fn presented(&self, g: u64) {
        self.state.geometry.store(g, Ordering::Release);
    }
    pub fn max_ack_wait(&self) -> u64 {
        self.state.max_ack_wait.load(Ordering::Relaxed)
    }
    pub fn pong(&self, id: u64) {
        // The stream reader validates consecutive pong IDs.
        let mut q = self.state.queue.lock().unwrap();
        if let Some(&(pending, sent, uploading)) = q.pings.front()
            && pending == id
        {
            q.pings.pop_front();
            q.pace.observe(sent.elapsed(), uploading);
        }
    }
    pub fn ack(&self, id: u64, decode_us: u64) -> Result<()> {
        let mut q = self.state.queue.lock().unwrap();
        if q.acks.len() >= 16 {
            return Err(stalled());
        }
        q.acks.push_back((id, decode_us, Instant::now()));
        self.state.ready.notify_one();
        Ok(())
    }
    /// Something was copied on the Mac. Its change has a number there.
    pub fn copied(&self, data: Vec<u8>, change: u32) {
        if let Some(t) = &self.transfers {
            let since = t.selection.as_ref().map(|selection| selection.kept());
            t.hear(change);
            t.publish.push(Publish::Copy(data, since.unwrap_or_default()));
        }
    }
    /// The files of a drag. Nobody else may put any on this computer.
    pub fn files(&self, data: Vec<u8>) {
        if let (Some(t), Some(delivery)) = (&self.transfers, self.delivery()) {
            t.publish.push(Publish::Files(data, delivery));
        }
    }
    fn delivery(&self) -> Option<Arc<Delivery>> {
        let mut drags = self.transfers.as_ref()?.drags.lock().unwrap();
        if self.tells_drags() {
            drags.pop_front()
        } else {
            drags.pop_back()
        }
    }
    /// The Mac says when a drag has files.
    pub fn tells_drags(&self) -> bool {
        self.state.tells_drags.load(Ordering::Relaxed)
    }
    /// Asks for the files of the drag that left the window.
    pub fn drag_out(&self) -> Result<Arc<Delivery>> {
        let delivery = Arc::<Delivery>::default();
        if let Some(t) = &self.transfers {
            let mut drags = t.drags.lock().unwrap();
            if !self.tells_drags() {
                // An older Mac says nothing if there are no files. Those that
                // come most likely belong to the last drag.
                drags.iter().for_each(|before| before.arrived(vec![]));
                let many = drags.len().saturating_sub(8);
                drags.drain(..many);
            }
            drags.push_back(delivery.clone());
        }
        self.send(Command::DragOut)?;
        Ok(delivery)
    }
    pub fn no_files(&self, why: u8) {
        let Some(delivery) = self.delivery() else {
            return;
        };
        delivery.arrived(vec![]);
        self.notice(match why {
            KEPT_TOO_LARGE => "Files over 64 MB can't be dragged to this computer yet",
            KEPT_FOLDER => "Folders can't be dragged to this computer yet. Compress it first.",
            _ => "The app didn't hand over the files",
        });
    }
    pub fn failed(&self) {
        // An older Mac says the same if it can't send files.
        if !self.tells_drags()
            && let Some(delivery) = self.delivery()
        {
            delivery.arrived(vec![]);
        }
        self.notice("The other computer could not accept the transfer");
    }
    fn notice(&self, text: &'static str) {
        if let Some(t) = &self.transfers {
            t.publish.push(Publish::Notice(text));
        }
    }
    pub fn able(&self, host: &Abilities) {
        let able = |flag: &AtomicBool, word| flag.store(host.has(word), Ordering::Relaxed);
        able(&self.state.takes_offers, Abilities::OFFER);
        able(&self.state.takes_text, Abilities::TEXT);
        able(&self.state.has_menus, Abilities::MENU);
        able(&self.state.has_links, Abilities::LINKS);
        able(&self.state.tells_drags, Abilities::DRAGS);
        able(&self.state.takes_phases, Abilities::PHASES);
        able(&self.state.takes_files, Abilities::FILES);
        able(&self.state.linux, Abilities::LINUX);
    }
    /// Tells a Mac that can do it to send links here, once.
    pub fn ask_for_links(&self) -> Result<()> {
        if self.state.has_links.swap(false, Ordering::Relaxed) {
            self.send(Command::Link(1))?;
        }
        Ok(())
    }
    /// The other computer runs Linux, where Ctrl is for shortcuts and menus are in
    /// the windows.
    pub fn linux(&self) -> bool {
        self.state.linux.load(Ordering::Relaxed)
    }
    pub fn has_menus(&self) -> bool {
        self.state.has_menus.load(Ordering::Relaxed)
    }
    /// The Mac wants to know about fingers on a touchpad.
    pub fn takes_phases(&self) -> bool {
        self.state.takes_phases.load(Ordering::Relaxed)
    }
    pub fn takes_text(&self) -> bool {
        self.state.takes_text.load(Ordering::Relaxed)
    }
    pub fn text(&self, text: &str) -> Result<()> {
        for part in Typed::split(text) {
            self.send(Command::Text(part))?;
        }
        Ok(())
    }
    /// The Mac's clipboard changed and Linux isn't getting it, or there is
    /// nothing on it.
    pub fn kept(&self, why: u8, change: u32) {
        let Some(t) = &self.transfers else {
            return;
        };
        match (&t.selection, why) {
            (Some(selection), KEPT_NOTHING) => selection.lost(),
            // Copied in the window of a phone, it comes here and goes to every Mac nearby.
            // This one needn't fetch it.
            (Some(selection), KEPT_VISITOR) if selection.has_just_come() => {}
            (Some(selection), _) => {
                selection.kept();
            }
            _ => {}
        }
        t.hear(change);
        if why == KEPT_TOO_LARGE {
            self.notice("Copied over there only. It is larger than 64 MiB.");
        }
    }
    /// Before a menu can open on the Mac: let it paste what was last copied on
    /// Linux. The content only leaves when something there asks for it.
    pub fn offer(&self) -> Result<()> {
        if let Some(t) = &self.transfers
            && self.state.takes_offers.load(Ordering::Relaxed)
            // First, so that whatever is copied there meanwhile wins.
            && let heard = t.heard.load(Ordering::Acquire)
            && let Some((change, newest)) = t.selection.as_ref().map(|s| s.newest())
            && let Newest::Here { kind, concealed } = newest
            && let Some(kind) = match kind {
                Some(b'T') => Some(TEXT),
                Some(b'I') => Some(IMAGE),
                Some(b'F') if self.state.takes_files.load(Ordering::Relaxed) => Some(FILES),
                _ => None,
            }
        {
            let kinds = kind | if concealed { CONCEALED } else { 0 };
            t.offered.store(change, Ordering::Relaxed);
            // The Mac knows whether it still has the last offer.
            self.send(Command::Offer(kinds, change as u32, heard))?;
        }
        Ok(())
    }
    /// An app on the Mac wants what was offered. It gets that once, and nothing
    /// else, however often the Mac asks.
    pub fn give(&self, wanted: u32) {
        let Some(t) = &self.transfers else {
            return;
        };
        let newest = t.selection.as_ref().map(|s| s.newest().0);
        let mut q = self.state.queue.lock().unwrap();
        if q.gift.as_ref().is_some_and(|gift| gift.change == wanted) {
            return;
        }
        let offered = t.offered.load(Ordering::Relaxed);
        let open = offered != 0 && offered as u32 == wanted && newest == Some(offered);
        if open {
            t.offered.store(0, Ordering::Relaxed);
        }
        let asked = open && t.prepare.try_send(Request::Gift(offered)).is_ok();
        q.gift = Some(Gift {
            change: wanted,
            bytes: (!asked).then(Vec::new),
        });
        self.state.ready.notify_one();
    }
    pub fn send(&self, cmd: Command) -> Result<()> {
        if let (Some(t), Command::Key(7 | 8, true, false, held)) = (&self.transfers, cmd) {
            // Ctrl alone may as well end a program in a terminal.
            let copies = held == COMMAND || self.linux() && held == CONTROL | SHIFT;
            if copies {
                *t.copying.lock().unwrap() = Some(Instant::now());
            }
        }
        self.enqueue(cmd, false)
    }
    pub fn focus_lost(&self, restored: bool) -> Result<()> {
        self.enqueue(Command::Reset, restored)
    }
    /// Releases what is held down, after everything that came before. A paste on
    /// its way goes on.
    pub fn let_go(&self) -> Result<()> {
        let g = self.state.geometry.load(Ordering::Acquire);
        let mut q = self.state.queue.lock().unwrap();
        q.normal.push_back(Job::Input(Command::Reset, g));
        self.state.ready.notify_one();
        Ok(())
    }
    fn enqueue(&self, cmd: Command, restored: bool) -> Result<()> {
        let g = self.state.geometry.load(Ordering::Acquire);
        let mut q = self.state.queue.lock().unwrap();
        if cmd == Command::Reset && q.barrier.is_some() {
            // Preserve only an explicit drop back onto this window. Release
            // held controls immediately and discard typing in either case.
            let keep_drop = q.purpose == Purpose::Drop && restored;
            if !keep_drop {
                q.barrier = None;
                q.prepared = None;
                self.notice("Nothing was pasted, because the window lost the focus");
            }
            let mut before_drop =
                keep_drop && q.normal.iter().any(|j| matches!(j, Job::Barrier(..)));
            q.normal.retain(|job| match job {
                Job::Input(Command::Focus, _) => before_drop,
                Job::Input(cmd, _) => !for_the_app(*cmd),
                Job::Barrier(..) => {
                    before_drop = false;
                    keep_drop
                }
            });
        }
        if matches!(cmd, Command::Move(..))
            && matches!(q.normal.back(),Some(Job::Input(Command::Move(..),last)) if *last==g)
        {
            q.normal.pop_back();
        }
        if q.normal.len() >= 512 {
            return Err(stalled());
        }
        // Release modifiers/buttons already held before a paste without
        // overtaking a matching press that is itself behind the barrier.
        if q.barrier.is_some() && urgent(cmd) {
            // Once the writer owns the barrier, append to the urgent prefix.
            let before = q
                .normal
                .iter()
                .position(|job| matches!(job, Job::Barrier(..)))
                .unwrap_or_else(|| {
                    q.normal
                        .iter()
                        .take_while(|job| matches!(job, Job::Input(c, _) if urgent(*c)))
                        .count()
                });
            let paired = q.normal.iter().skip(before).any(|job| match (cmd, job) {
                (Command::Key(k, ..), Job::Input(Command::Key(other, true, ..), _)) => k == *other,
                (Command::Button(b, ..), Job::Input(Command::Button(other, true, ..), _)) => {
                    b == *other
                }
                _ => false,
            });
            if !paired {
                q.normal.insert(before, Job::Input(cmd, g));
                self.state.ready.notify_one();
                return Ok(());
            }
        }
        q.normal.push_back(Job::Input(cmd, g));
        self.state.ready.notify_one();
        Ok(())
    }
    pub fn paste(&self, paths: Paths) -> Result<()> {
        if paths.is_some() {
            return self.transfer(paths, Purpose::Drop);
        }
        if self.transfers.as_ref().is_some_and(Transfers::mac_has_newest) {
            // Its own copy still has all of its formatting.
            for down in [true, false] {
                self.send(Command::Key(9, down, false, COMMAND))?;
            }
            return Ok(());
        }
        self.transfer(None, Purpose::Paste)
    }
    fn transfer(&self, paths: Paths, purpose: Purpose) -> Result<()> {
        let Some(t) = &self.transfers else {
            return Ok(());
        };
        let mut q = self.state.queue.lock().unwrap();
        if q.normal.len() >= 512 {
            return Err(stalled());
        }
        q.next += 1;
        let id = q.next;
        if q.barrier.is_some() || t.prepare.try_send(Request::Paste(id, paths)).is_err() {
            self.notice("The last paste isn't done yet");
            return Ok(());
        }
        q.barrier = Some(id);
        q.purpose = purpose;
        q.normal.push_back(Job::Barrier(
            id,
            self.state.geometry.load(Ordering::Acquire),
        ));
        self.state.ready.notify_one();
        Ok(())
    }
}

// One 16 KiB chunk every 4 ms caps uploads near 33 Mbit/s. A slow
// heartbeat backs off quickly. Recover gradually toward that ceiling.
const MIN_GAP: Duration = Duration::from_millis(4);
struct Pace {
    idle: Option<Duration>,
    gap: Duration,
}
impl Default for Pace {
    fn default() -> Self {
        Self {
            idle: None,
            gap: MIN_GAP,
        }
    }
}
impl Pace {
    fn observe(&mut self, rtt: Duration, uploading: bool) {
        if !uploading {
            self.idle = Some(self.idle.map_or(rtt, |old| (old * 3 + rtt) / 4));
            return;
        }
        let extra = rtt.saturating_sub(self.idle.unwrap_or(Duration::from_millis(20)));
        if extra > Duration::from_millis(25) {
            self.gap = (self.gap * 2).min(Duration::from_millis(64));
        } else if self.gap > MIN_GAP && extra < Duration::from_millis(10) {
            self.gap = (self.gap * 3 / 4).max(MIN_GAP);
        }
    }
}

#[derive(Clone, Copy)]
enum Goal {
    /// Behind a barrier, for the picture with that geometry.
    Paste(u64, u64),
    Give(u32),
}
struct Transfer {
    id: u64,
    goal: Goal,
    bytes: Vec<u8>,
    offset: usize,
    last_write: Option<Instant>,
}
impl Queue {
    // The Mac expects the numbers in order.
    fn begin(&mut self, goal: Goal, bytes: Vec<u8>) -> Option<Transfer> {
        self.upload += 1;
        Some(Transfer {
            id: self.upload,
            goal,
            bytes,
            offset: 0,
            last_write: None,
        })
    }
    fn wants(&self, goal: Goal) -> bool {
        match goal {
            Goal::Paste(barrier, _) => self.barrier == Some(barrier),
            Goal::Give(change) => self.gift.as_ref().is_some_and(|g| g.change == change),
        }
    }
}

enum WriteOp {
    Done,
    TimedOut,
    Ping(u64),
    Ack(u64, u64, Instant),
    Input(Command, u64),
    Cancel(u64),
    Chunk,
    Commit(u64, u64),
    Give(u64, u32),
    Wait(Duration),
}

fn next_write_op(
    q: &mut Queue,
    active: &mut Option<Transfer>,
    next_ping: Instant,
    ping: &mut u64,
) -> WriteOp {
    if q.closed {
        return WriteOp::Done;
    }
    let now = Instant::now();
    if now >= next_ping {
        if q.pings.len() >= 8 {
            return WriteOp::TimedOut;
        }
        *ping += 1;
        q.pings.push_back((*ping, now, active.is_some()));
        return WriteOp::Ping(*ping);
    }
    if let Some((id, us, start)) = q.acks.pop_front() {
        return WriteOp::Ack(id, us, start);
    }
    loop {
        let waits_for = active.as_ref().map(|t| t.goal);
        if waits_for.is_none_or(|goal| q.wants(goal))
            && let Some(&Job::Input(cmd, g)) = q.normal.front()
            && (!matches!(waits_for, Some(Goal::Paste(..))) || urgent(cmd))
        {
            q.normal.pop_front();
            return WriteOp::Input(cmd, g);
        }
        if let Some(t) = active.as_ref() {
            if !q.wants(t.goal) {
                let id = t.id;
                let had_chunks = t.offset > 0;
                *active = None;
                if had_chunks {
                    return WriteOp::Cancel(id);
                }
                continue;
            }
            if t.offset < t.bytes.len() {
                if let Some(last) = t.last_write {
                    let deadline = (last + q.pace.gap).min(next_ping);
                    if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                        return WriteOp::Wait(wait);
                    }
                }
                return WriteOp::Chunk;
            }
            let (id, goal) = (t.id, t.goal);
            *active = None;
            return match goal {
                Goal::Paste(_, geometry) => {
                    q.barrier = None;
                    WriteOp::Commit(id, geometry)
                }
                Goal::Give(change) => {
                    q.gift = None;
                    WriteOp::Give(id, change)
                }
            };
        }
        // The Mac doesn't let an app wait for long.
        if let Some(gift) = &mut q.gift
            && let Some(bytes) = gift.bytes.take()
        {
            let change = gift.change;
            if bytes.is_empty() {
                q.gift = None;
                return WriteOp::Give(0, change);
            }
            *active = q.begin(Goal::Give(change), bytes);
            continue;
        }
        if let Some(&Job::Barrier(barrier, geometry)) = q.normal.front() {
            if q.barrier != Some(barrier) {
                q.normal.pop_front();
                continue;
            }
            if let Some(bytes) = q.prepared.take() {
                q.normal.pop_front();
                *active = q.begin(Goal::Paste(barrier, geometry), bytes);
                continue;
            }
        }
        return WriteOp::Wait(next_ping.saturating_duration_since(Instant::now()));
    }
}

fn write_loop(s: &State, w: &mut Stream) -> io::Result<()> {
    let mut active: Option<Transfer> = None;
    let mut next_ping = Instant::now();
    let mut ping = 0u64;
    loop {
        let op = {
            let mut q = s.queue.lock().unwrap();
            let op = next_write_op(&mut q, &mut active, next_ping, &mut ping);
            if let WriteOp::Wait(wait) = op {
                drop(s.ready.wait_timeout(q, wait).unwrap());
                continue;
            }
            op
        };
        match op {
            WriteOp::Done => return Ok(()),
            WriteOp::TimedOut => return Err(io::ErrorKind::TimedOut.into()),
            WriteOp::Ping(id) => {
                writeln!(w, "PING {id}")?;
                next_ping = Instant::now() + Duration::from_secs(1);
            }
            WriteOp::Ack(id, us, start) => {
                s.max_ack_wait
                    .fetch_max(start.elapsed().as_micros() as u64, Ordering::Relaxed);
                writeln!(w, "A {id} {us}")?;
            }
            WriteOp::Input(cmd, g) => writeln!(w, "I {g} {cmd}")?,
            WriteOp::Cancel(id) => writeln!(w, "CANCEL {id}")?,
            WriteOp::Chunk => {
                let t = active.as_mut().unwrap();
                let data = &t.bytes[t.offset..];
                let len = data.len().min(CHUNK);
                writeln!(w, "X {} {} {} {len}", t.id, t.bytes.len(), t.offset)?;
                w.write_all(&data[..len])?;
                t.offset += len;
                t.last_write = Some(Instant::now());
            }
            WriteOp::Commit(id, geometry) => writeln!(w, "COMMIT {id} {geometry}")?,
            WriteOp::Give(id, change) => writeln!(w, "GIVE {id} {change}")?,
            WriteOp::Wait(_) => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local;
    use crate::protocol::line;
    use std::io::{BufRead, BufReader, Read};

    #[test]
    fn says_whose_viewer_it_is() -> Result<()> {
        let (socket, peer) = local::pair()?;
        introduce(&socket)?;
        drop(socket);
        let said: Vec<_> = BufReader::new(peer).lines().collect::<io::Result<_>>()?;
        let system = match () {
            () if cfg!(target_os = "macos") => "macos",
            () if cfg!(windows) => "windows",
            () => "linux",
        };
        assert_eq!(said, [format!("FROM {system} {}", crate::settings::computer())]);
        Ok(())
    }

    #[test]
    fn delayed_paste_does_not_starve_feedback() -> Result<()> {
        let (socket, peer) = local::pair()?;
        peer.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut reader = BufReader::new(peer);
        let (release, ready) = sync_channel(1);
        let n = 128 * CHUNK;
        let tx = Sender::with_prepare(&socket, true, None, move |_| {
            ready.recv_timeout(Duration::from_secs(4))?;
            Ok(vec![0x5a; n])
        })?;
        let start = Instant::now();
        tx.presented(7);
        tx.paste(None)?;
        tx.send(Command::Key(1, true, false, 0))?;
        tx.send(Command::Key(1, false, false, 0))?;
        tx.ack(1, 34)?;
        let mut text = String::new();
        let mut prep_ack = false;
        let mut transfer_ack = false;
        let mut ping_during = false;
        let mut count = 0;
        let mut committed = false;
        let mut transfer_started = None;
        loop {
            line(&mut reader, &mut text)?;
            match text.as_str() {
                "I 0 C" | "I 7 C" => {}
                "PING 1" => tx.pong(1),
                "A 1 34" => {
                    assert_eq!(count, 0);
                    prep_ack = true;
                }
                "PING 2" => {
                    assert!(prep_ack);
                    eprintln!("prep ACK received, ping 2 at {:?}", start.elapsed());
                    tx.pong(2);
                    release.send(())?;
                }
                "A 2 56" => {
                    assert!(count > 0 && count < n);
                    transfer_ack = true;
                    eprintln!("transfer ACK after {count} bytes at {:?}", start.elapsed());
                }
                "COMMIT 1 7" => {
                    assert_eq!(count, n);
                    assert!(transfer_ack && ping_during);
                    committed = true;
                }
                "I 7 K 1 1 0 0" => {
                    assert!(committed);
                    line(&mut reader, &mut text)?;
                    assert_eq!(text, "I 7 K 1 0 0 0");
                    break;
                }
                // One, or more on a slow computer.
                ping if ping.starts_with("PING ") => {
                    ping_during |= count > 0 && count < n;
                    tx.pong(ping[5..].parse()?);
                    eprintln!("{ping} after {count} bytes at {:?}", start.elapsed());
                }
                _ => {
                    assert_eq!(text, format!("X 1 {n} {count} {CHUNK}"));
                    let mut data = [0; CHUNK];
                    reader.read_exact(&mut data)?;
                    assert!(data.iter().all(|&x| x == 0x5a));
                    if count == 0 {
                        transfer_started = Some(Instant::now());
                        tx.ack(2, 56)?;
                    }
                    count += CHUNK;
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
        eprintln!(
            "commit before typing, {count} bytes in {:?}, max ACK wait {} us",
            transfer_started.unwrap().elapsed(),
            tx.max_ack_wait()
        );
        Ok(())
    }

    struct Mac {
        reader: BufReader<Stream>,
        tx: Sender,
        linux: Arc<Selection>,
        pings: u64,
    }
    impl Mac {
        fn new(prepare: impl Fn(Paths) -> Result<Vec<u8>> + Send + 'static) -> Result<Self> {
            let (socket, peer) = local::pair()?;
            peer.set_read_timeout(Some(Duration::from_secs(3)))?;
            let linux = Selection::without_desktop();
            let mut mac = Self {
                reader: BufReader::new(peer),
                tx: Sender::with_prepare(&socket, true, Some(linux.clone()), prepare)?,
                linux,
                pings: 0,
            };
            mac.tx.presented(7);
            assert!(mac.next()?.ends_with(" C"));
            Ok(mac)
        }
        /// The next command, with any upload read as "kind: text".
        fn next(&mut self) -> Result<String> {
            let mut text = String::new();
            loop {
                line(&mut self.reader, &mut text)?;
                if text.starts_with("PING ") {
                    self.pings += 1;
                    self.tx.pong(self.pings);
                } else if text.starts_with("X ") {
                    let len = text.rsplit(' ').next().unwrap().parse()?;
                    let mut data = vec![0; len];
                    self.reader.read_exact(&mut data)?;
                    return Ok(format!("X {}", String::from_utf8(data)?));
                } else {
                    return Ok(text);
                }
            }
        }
        fn expect(&mut self, commands: &[&str]) -> Result<()> {
            // Anything sent by mistake shows up before this marker.
            self.tx.send(Command::Focus)?;
            for expected in commands.iter().chain(&["I 7 F"]) {
                assert_eq!(self.next()?, *expected);
            }
            Ok(())
        }
    }
    const LINUX_TEXT: Newest = Newest::Here {
        kind: Some(b'T'),
        concealed: false,
    };

    #[test]
    fn paste_gives_the_newest_copy() -> Result<()> {
        const NATIVE: [&str; 2] = ["I 7 K 9 1 0 8", "I 7 K 9 0 0 8"];
        let mut mac = Mac::new(|_| Ok(b"Thi".to_vec()))?;
        // Nothing to send. The Mac may still have something.
        mac.tx.paste(None)?;
        mac.expect(&NATIVE)?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.paste(None)?;
        mac.expect(&["X Thi", "COMMIT 1 7"])?;
        // Copied in this mirror, in another mirror of the same Mac, or on the
        // Mac itself. It has the original and more formats than we do.
        mac.tx.copied(b"Tfrom the Mac".to_vec(), 1);
        mac.tx.paste(None)?;
        mac.expect(&NATIVE)?;
        mac.linux.changed(LINUX_TEXT);
        mac.linux.changed(Newest::There);
        mac.tx.paste(None)?;
        mac.expect(&NATIVE)?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.kept(0, 2);
        mac.tx.paste(None)?;
        mac.expect(&NATIVE)?;
        // A file dropped on the window is always Linux's.
        mac.tx.paste(Some(vec![]))?;
        mac.expect(&["X Thi", "COMMIT 2 7"])?;
        // Too quick for the Mac's answer. Its clipboard decides.
        mac.linux.changed(LINUX_TEXT);
        mac.tx.send(Command::Key(8, true, false, COMMAND))?;
        mac.tx.paste(None)?;
        mac.expect(&["I 7 K 8 1 0 8", NATIVE[0], NATIVE[1]])?;
        // A failed copy doesn't hide the Linux clipboard for long.
        let t = mac.tx.transfers.as_ref().unwrap();
        *t.copying.lock().unwrap() = Instant::now().checked_sub(COPYING);
        mac.tx.paste(None)?;
        mac.expect(&["X Thi", "COMMIT 3 7"])?;
        // Once the answer is here, whatever is copied on Linux is newer.
        mac.tx.send(Command::Key(8, true, false, COMMAND))?;
        mac.tx.copied(b"Tfrom the Mac".to_vec(), 3);
        mac.linux.changed(LINUX_TEXT);
        mac.tx.paste(None)?;
        mac.expect(&["I 7 K 8 1 0 8", "X Thi", "COMMIT 4 7"])
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_copy_from_a_phone_can_come_twice() -> Result<()> {
        let mut mac = Mac::new(|_| Ok(b"Thi".to_vec()))?;
        mac.linux.came(LINUX_TEXT);
        mac.tx.kept(KEPT_VISITOR, 1);
        mac.tx.paste(None)?;
        mac.expect(&["X Thi", "COMMIT 1 7"])?;
        // Without its window, only the Mac has it.
        mac.linux.changed(LINUX_TEXT);
        mac.tx.kept(KEPT_VISITOR, 2);
        mac.tx.paste(None)?;
        mac.expect(&["I 7 K 9 1 0 8", "I 7 K 9 0 0 8"])
    }

    #[test]
    fn menus_on_the_mac_can_paste_from_linux() -> Result<()> {
        let mut mac = Mac::new(|_| Ok(b"Thi".to_vec()))?;
        mac.linux.changed(LINUX_TEXT);
        // Older hosts would end the session.
        mac.tx.offer()?;
        mac.expect(&[])?;
        mac.tx.able(&Abilities::parse("0.3.0 offer"));
        // The Mac knows whether it still has the last one.
        mac.tx.offer()?;
        mac.tx.offer()?;
        mac.expect(&["I 7 O 1 1 0", "I 7 O 1 1 0"])?;
        mac.tx.kept(0, 41);
        // What was copied there before that took longer to arrive.
        mac.tx.copied(b"Tearlier".to_vec(), 40);
        mac.tx.offer()?;
        mac.expect(&[])?;
        for (kind, concealed, sent) in [
            (Some(b'T'), true, &["I 7 O 5 2 41"][..]),
            (Some(b'I'), false, &["I 7 O 2 3 41"]),
            (Some(b'F'), false, &[]),
            (None, false, &[]),
        ] {
            mac.linux.changed(Newest::Here { kind, concealed });
            mac.tx.offer()?;
            mac.expect(sent)?;
        }
        mac.linux.changed(Newest::There);
        mac.tx.offer()?;
        mac.expect(&[])?;
        // Clipboard managers on the Mac must not keep a password.
        mac.linux.changed(Newest::Here {
            kind: Some(b'T'),
            concealed: true,
        });
        mac.tx.paste(None)?;
        mac.expect(&["X Phi", "COMMIT 1 7"])
    }

    #[test]
    fn the_mac_only_gets_what_was_offered() -> Result<()> {
        let content = Arc::new(Mutex::new(b"Thi".to_vec()));
        let (reads, copy) = (Arc::<AtomicU32>::default(), content.clone());
        let count = reads.clone();
        let (reading, begun) = sync_channel(8);
        let (release, gate) = sync_channel(8);
        let mut mac = Mac::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            reading.send(())?;
            gate.recv_timeout(Duration::from_secs(4))?;
            Ok(copy.lock().unwrap().clone())
        })?;
        let ask = |mac: &mut Mac, change: u32| -> Result<String> {
            mac.tx.give(change);
            mac.next()
        };
        mac.tx.able(&Abilities::parse("0.3.0 offer"));
        // Nothing was, so nobody even looks at the clipboard.
        assert_eq!(ask(&mut mac, 0)?, "GIVE 0 0");
        mac.linux.changed(LINUX_TEXT);
        assert_eq!(ask(&mut mac, 1)?, "GIVE 0 1");
        mac.tx.offer()?;
        assert_eq!(mac.next()?, "I 7 O 1 1 0");
        assert_eq!(ask(&mut mac, 2)?, "GIVE 0 2");
        release.send(())?;
        assert_eq!(ask(&mut mac, 1)?, "X Thi");
        assert_eq!(mac.next()?, "GIVE 1 1");
        // Once.
        assert_eq!(ask(&mut mac, 1)?, "GIVE 0 1");
        // Something else was copied since, or while it was being read.
        mac.tx.offer()?;
        assert_eq!(mac.next()?, "I 7 O 1 1 0");
        mac.linux.changed(LINUX_TEXT);
        assert_eq!(ask(&mut mac, 1)?, "GIVE 0 1");
        assert_eq!(ask(&mut mac, 2)?, "GIVE 0 2");
        begun.recv()?;
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        mac.tx.offer()?;
        assert_eq!(mac.next()?, "I 7 O 1 2 0");
        mac.tx.give(2);
        begun.recv()?;
        mac.linux.changed(LINUX_TEXT);
        release.send(())?;
        assert_eq!(mac.next()?, "GIVE 0 2");
        // Never a file.
        *content.lock().unwrap() = b"Fsecret".to_vec();
        mac.tx.offer()?;
        release.send(())?;
        assert_eq!(mac.next()?, "I 7 O 1 3 0");
        assert_eq!(ask(&mut mac, 3)?, "GIVE 0 3");
        // Unless it takes them, and knows that it gets some.
        mac.tx.able(&Abilities::parse("0.4.0 offer files"));
        mac.linux.changed(Newest::Here {
            kind: Some(b'F'),
            concealed: false,
        });
        mac.tx.offer()?;
        assert_eq!(mac.next()?, "I 7 O 8 4 0");
        release.send(())?;
        assert_eq!(ask(&mut mac, 4)?, "X Fsecret");
        assert_eq!(mac.next()?, "GIVE 2 4");
        Ok(())
    }

    #[test]
    fn input_goes_on_while_an_app_waits() -> Result<()> {
        let mut mac = Mac::new(|_| anyhow::bail!("empty"))?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.able(&Abilities::parse("0.3.0 offer"));
        mac.tx.offer()?;
        mac.tx.give(1);
        for expected in ["I 7 O 1 1 0", "GIVE 0 1"] {
            assert_eq!(mac.next()?, expected);
        }
        let (release, gate) = sync_channel(4);
        let long = "x".repeat(4 * CHUNK - 1);
        let text = format!("T{long}");
        let mut mac = Mac::new(move |_| {
            gate.recv_timeout(Duration::from_secs(4))?;
            Ok(text.clone().into_bytes())
        })?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.able(&Abilities::parse("0.3.0 offer"));
        mac.tx.offer()?;
        assert_eq!(mac.next()?, "I 7 O 1 1 0");
        mac.tx.give(1);
        // The menu that asked is gone by the time focus moves on.
        mac.tx.focus_lost(false)?;
        assert_eq!(mac.next()?, "I 7 R 0 0 0 0");
        mac.tx.send(Command::Key(0, true, false, 0))?;
        assert_eq!(mac.next()?, "I 7 K 0 1 0 0");
        // Asked again, it is the same content. A paste waits for it, and what is
        // typed then for the paste.
        mac.tx.give(1);
        mac.tx.paste(None)?;
        mac.tx.send(Command::Key(1, true, false, 0))?;
        release.send(())?;
        release.send(())?;
        let mut order = vec![];
        while order.len() < 11 {
            let next = mac.next()?;
            order.push(if next.starts_with("X ") { "X".into() } else { next });
        }
        let upload = ["X"; 4];
        let expected = [&upload[..], &["GIVE 1 1"], &upload, &["COMMIT 2 7", "I 7 K 1 1 0 0"]];
        assert_eq!(order, expected.concat());
        // An older offer gives way to a newer one.
        mac.linux.changed(LINUX_TEXT);
        mac.tx.offer()?;
        mac.tx.give(2);
        release.send(())?;
        assert_eq!(mac.next()?, "I 7 O 1 2 0");
        assert!(mac.next()?.starts_with("X "));
        mac.tx.give(3);
        loop {
            match mac.next()?.as_str() {
                chunk if chunk.starts_with("X ") => {}
                next => {
                    assert_eq!(next, "CANCEL 3");
                    break;
                }
            }
        }
        assert_eq!(mac.next()?, "GIVE 0 3");
        Ok(())
    }

    #[test]
    fn letting_go_waits_for_the_paste() -> Result<()> {
        let (release, gate) = sync_channel(1);
        let mut mac = Mac::new(move |_| {
            gate.recv_timeout(Duration::from_secs(4))?;
            Ok(b"Thi".to_vec())
        })?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.paste(None)?;
        mac.tx.send(Command::Key(2, true, false, 0))?;
        mac.tx.let_go()?;
        // One after the other, but this isn't the end of the session.
        mac.tx.paste(None)?;
        release.send(())?;
        mac.expect(&["X Thi", "COMMIT 1 7", "I 7 K 2 1 0 0", "I 7 R 0 0 0 0"])
    }

    #[test]
    fn losing_the_focus_only_ends_what_was_for_the_app() -> Result<()> {
        let (release, gate) = sync_channel(1);
        let mut mac = Mac::new(move |_| {
            gate.recv_timeout(Duration::from_secs(4))?;
            Ok(b"Thi".to_vec())
        })?;
        mac.linux.changed(LINUX_TEXT);
        mac.tx.paste(None)?;
        for cmd in [
            Command::Key(2, true, false, 0),
            Command::Resize(crate::protocol::Size(640, 480), crate::protocol::Scale(150)),
            Command::Menu(0),
            Command::Menu(3),
            Command::Link(1),
        ] {
            mac.tx.send(cmd)?;
        }
        mac.tx.drag_out()?;
        mac.tx.focus_lost(false)?;
        release.send(())?;
        mac.expect(&["I 7 S 640 480 150", "I 7 N 0", "I 7 H 1", "I 7 D", "I 7 R 0 0 0 0"])
    }

    #[test]
    fn every_drag_gets_its_own_files() -> Result<()> {
        let mut mac = Mac::new(|_| anyhow::bail!("empty"))?;
        let waiting = |mac: &Mac| mac.tx.transfers.as_ref().unwrap().drags.lock().unwrap().len();
        let none = |d: &Delivery| d.settled() && d.uris().is_empty();
        // Nobody asked for any.
        mac.tx.files(b"F\0\x01\0\0\0\x01ax".to_vec());
        assert_eq!(waiting(&mac), 0);
        mac.tx.able(&Abilities::parse("0.3.0 drags"));
        let drags = [mac.tx.drag_out()?, mac.tx.drag_out()?, mac.tx.drag_out()?];
        mac.expect(&["I 7 D"; 3])?;
        // A failed paste isn't an answer to them.
        mac.tx.failed();
        assert!(!drags.iter().any(|d| d.settled()));
        mac.tx.no_files(0);
        assert!(none(&drags[0]) && !drags[1].settled());
        mac.tx.no_files(0);
        assert!(none(&drags[1]) && !drags[2].settled());
        // Nothing comes after the end.
        drop(mac);
        assert!(none(&drags[2]));

        // An older Mac only answers if there are files.
        let mac = Mac::new(|_| anyhow::bail!("empty"))?;
        let (first, second) = (mac.tx.drag_out()?, mac.tx.drag_out()?);
        assert!(none(&first) && !second.settled());
        mac.tx.failed();
        assert!(none(&second) && waiting(&mac) == 1);
        Ok(())
    }

    #[test]
    fn slow_helpers_never_end_a_session() {
        let p = Publications::default();
        p.push(Publish::Copy(vec![1], 0));
        p.push(Publish::Files(vec![2], Arc::default()));
        p.push(Publish::Copy(vec![3], 0));
        for _ in 0..20 {
            p.push(Publish::Notice("late"));
        }
        let left = || p.queue.lock().unwrap().1.len();
        assert_eq!(left(), Publications::MANY);
        assert!(matches!(p.next(), Some(Publish::Files(..))));
        assert!(matches!(p.next(), Some(Publish::Copy(b, _)) if b == [3]));
        p.push(Publish::Files(vec![4], Arc::default()));
        p.close();
        // They are here, and somebody waits for them.
        assert!(matches!(p.next(), Some(Publish::Files(b, _)) if b == [4]));
        assert!(p.next().is_none());
    }

    #[test]
    fn refocus_preserves_only_explicit_drops() -> Result<()> {
        for (file, restored) in [(true, true), (true, false), (false, true)] {
            let (socket, peer) = local::pair()?;
            peer.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut reader = BufReader::new(peer);
            let (release, gate) = sync_channel(1);
            let tx = Sender::with_prepare(&socket, true, None, move |_| {
                gate.recv()?;
                Ok(vec![42])
            })?;
            let mut buf = String::new();
            line(&mut reader, &mut buf)?;
            assert_eq!(buf, "PING 1");
            line(&mut reader, &mut buf)?;
            assert_eq!(buf, "I 0 C");
            tx.presented(7);
            tx.paste(file.then(|| vec!["image.png".into()]))?;
            tx.send(Command::Key(2, true, false, 0))?;
            tx.focus_lost(restored)?;
            line(&mut reader, &mut buf)?;
            assert_eq!(buf, "I 7 R 0 0 0 0");
            tx.send(Command::Focus)?;
            release.send(())?;
            if file && restored {
                line(&mut reader, &mut buf)?;
                assert_eq!(buf, "X 1 1 0 1");
                let mut byte = [0];
                reader.read_exact(&mut byte)?;
                assert_eq!(byte, [42]);
                line(&mut reader, &mut buf)?;
                assert_eq!(buf, "COMMIT 1 7");
            }
            line(&mut reader, &mut buf)?;
            assert_eq!(buf, "I 7 F");
        }
        Ok(())
    }

    #[test]
    fn reset_abandons_pending_paste() -> Result<()> {
        let (socket, peer) = local::pair()?;
        peer.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut reader = BufReader::new(peer);
        let (_hold, gate) = sync_channel::<()>(1);
        let tx = Sender::with_prepare(&socket, true, None, move |_| {
            let _ = gate.recv();
            Ok(vec![1])
        })?;
        let mut buf = String::new();
        line(&mut reader, &mut buf)?;
        assert_eq!(buf, "PING 1");
        line(&mut reader, &mut buf)?;
        assert_eq!(buf, "I 0 C");
        tx.presented(7);
        tx.paste(None)?;
        tx.send(Command::Key(2, true, false, 0))?;
        tx.send(Command::Key(2, false, false, 0))?;
        tx.send(Command::Key(55, false, false, 0))?;
        line(&mut reader, &mut buf)?;
        assert_eq!(buf, "I 7 K 55 0 0 0");
        tx.send(Command::Reset)?;
        line(&mut reader, &mut buf)?;
        assert_eq!(buf, "I 7 R 0 0 0 0");
        Ok(())
    }
}

#[cfg(test)]
mod pacing_tests;
