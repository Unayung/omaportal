//! The clipboards of both computers act as one. What the viewer's user copies in a
//! mirror goes over there at once. What they copied over there only comes when an app
//! here pastes it, and this computer gets its own clipboard back in the end.
use super::{
    record,
    system::board::{self, Board},
};
use crate::protocol::{
    CONCEALED, FILES, MAX_TRANSFER, TEXT,
    wire::{KEPT, KEPT_FOLDER, KEPT_HERE, KEPT_NOTHING, KEPT_TOO_LARGE, WANTED},
};
use anyhow::{Context, Result};
use std::{
    mem,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

/// Comes with everything from the viewer, so that no mirror sends it back.
pub const THEIRS: &str = "application/x-omaportal-viewer";
/// What this computer had before that, as its board writes it down. The next mirror takes
/// it over from here.
pub const BEFORE: &str = "application/x-omaportal-before";
/// What is larger doesn't come back.
pub const KEEP: usize = 16 << 20;

/// A change that comes later than this after a press has another reason.
const SOON: Duration = Duration::from_secs(2);
/// Nobody opens a menu and pastes faster than this. Whoever reads earlier only keeps
/// a history, which is no reason to send anything over the network.
const HASTY: Duration = Duration::from_millis(300);
/// The same for a key, which waits until the others have had their answer.
const ALERT: Duration = Duration::from_millis(40);
/// How long an app or the viewer may take before the next part of what they copied.
pub const PATIENCE: Duration = Duration::from_secs(4);
/// How long they may take, at most.
pub const LAST: Duration = Duration::from_secs(60);

/// What the viewer's computer has, for apps here.
pub struct Gift {
    /// The number that the viewer has for it.
    change: u32,
    /// The kind of packet that it comes in.
    pub kind: u8,
    pub concealed: bool,
    since: Instant,
    /// Someone pressed a key since. It may be the one that pastes.
    keyed: AtomicBool,
    /// An app got it.
    given: AtomicBool,
    pub before: Option<Vec<u8>>,
    content: Mutex<State>,
    arrived: Condvar,
}
enum State {
    /// Nobody asked for it.
    There,
    /// The viewer was asked, and showed the last sign of life then.
    Coming(Instant),
    /// As apps here want it.
    Here(Arc<Vec<u8>>),
}

impl Gift {
    fn new(change: u32, kind: u8, concealed: bool, state: State) -> Self {
        Self {
            change,
            kind,
            concealed,
            since: Instant::now(),
            keyed: AtomicBool::new(false),
            given: AtomicBool::new(false),
            before: None,
            content: Mutex::new(state),
            arrived: Condvar::new(),
        }
    }

    /// What an app gets that asks for it. It waits until the viewer has sent it.
    pub fn give(&self) -> Option<Arc<Vec<u8>>> {
        self.fetch(|change| record(WANTED, &change.to_be_bytes()))
    }
    fn fetch(&self, ask: impl FnOnce(u32)) -> Option<Arc<Vec<u8>>> {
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
    fn leaves(&self) -> Option<Vec<u8>> {
        if self.given.load(Relaxed)
            && !self.concealed
            && let State::Here(data) = &*self.content.lock().unwrap()
        {
            return Some(board::noted(self.kind, data));
        }
        self.before.clone()
    }

    /// The viewer's answer. It has nothing to give if this is empty.
    fn arrive(&self, packet: &[u8]) {
        let right = kind(packet).is_some_and(|(kind, _)| kind == self.kind);
        let content = right.then(|| board::unpacked(packet).ok()).flatten();
        let state = content.map_or(State::There, |data| State::Here(Arc::new(data)));
        *self.content.lock().unwrap() = state;
        self.arrived.notify_all();
    }
}

/// What is in a packet, and whether it is a password.
fn kind(packet: &[u8]) -> Option<(u8, bool)> {
    match packet.first()? {
        b'P' => Some((b'T', true)),
        kind => Some((*kind, false)),
    }
}

#[derive(Default)]
struct Now {
    /// The number of the last change that an app here made.
    change: u32,
    /// The clipboard still has that, and the viewer knows of it.
    told: bool,
    /// What this process offers, until something else is copied.
    gift: Option<Arc<Gift>>,
    /// When the viewer's user last pressed something.
    pressed: Option<Instant>,
}

struct Shared {
    board: Board,
    now: Mutex<Now>,
}
static SHARED: OnceLock<Option<Shared>> = OnceLock::new();

fn shared() -> Option<&'static Shared> {
    SHARED.get()?.as_ref()
}
fn gift() -> Option<Arc<Gift>> {
    shared()?.now().gift.clone()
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
    SHARED.get_or_init(|| {
        let opened = Board::open();
        let (board, empty) = opened
            .inspect_err(|e| eprintln!("The clipboard stays here: {e}"))
            .ok()?;
        if empty {
            // What the viewer once got from here is only there now.
            tell(KEPT_NOTHING, 0);
        }
        Some(Shared {
            board,
            now: Mutex::default(),
        })
    });
}

/// The viewer's user pressed something, which may copy.
pub fn pressed() {
    if let Some(shared) = shared() {
        shared.now().pressed = Some(Instant::now());
    }
}

/// A key follows, and may paste.
pub fn keyed() {
    if let Some(gift) = gift().filter(|gift| !gift.keyed.load(Relaxed)) {
        thread::sleep(ALERT.saturating_sub(gift.since.elapsed()));
        gift.keyed.store(true, Relaxed);
    }
}

/// The viewer's clipboard has something new, unless this one's is newer.
pub fn offer(kinds: u32, change: u32, heard: u32) {
    let kinds = kinds as i32;
    let Some(shared) = shared() else {
        return;
    };
    let now = shared.now();
    let newer = now.told && now.change != heard;
    let known = now.gift.as_ref().is_some_and(|gift| gift.change == change);
    drop(now);
    if !newer && !known {
        let kind = if kinds & TEXT != 0 {
            b'T'
        } else if kinds & FILES != 0 {
            b'F'
        } else {
            b'I'
        };
        let concealed = kinds & CONCEALED != 0;
        let offered = shared.put(Gift::new(change, kind, concealed, State::There));
        let _ = offered.inspect_err(|e| eprintln!("The clipboard over there stays there: {e}"));
    }
}

/// A part of the answer is here.
pub fn arrives() {
    if let Some(gift) = gift()
        && let State::Coming(news) = &mut *gift.content.lock().unwrap()
    {
        *news = Instant::now();
    }
}

pub fn provide(change: u32, packet: &[u8]) {
    if let Some(gift) = gift().filter(|gift| gift.change == change) {
        gift.arrive(packet);
    }
}

/// Takes what the viewer pastes. The key comes right after this.
pub fn import(packet: &[u8]) -> bool {
    let imported = shared()
        .context("There is no clipboard")
        .and_then(|shared| shared.import(packet));
    imported
        .inspect_err(|e| eprintln!("Could not paste: {e}"))
        .is_ok()
}

/// The end of the mirror.
pub fn leave() {
    let gift = shared().and_then(|shared| shared.now().gift.take());
    if let Some(gift) = gift {
        let left = gift.leaves();
        // An app that still waits for it would keep the clipboard.
        gift.arrive(&[]);
        board::restore(left.as_deref());
    }
}

/// An app here copied something, or there is nothing that the viewer's user could want.
pub fn changed(news: bool) {
    let Some(shared) = SHARED.wait() else {
        return;
    };
    let mut now = shared.now();
    now.told = news;
    if !news {
        return;
    }
    now.change = next(now.change);
    let change = now.change;
    let pressed = now.pressed.is_some_and(|at| at.elapsed() < SOON);
    drop(now);
    if pressed && board::focused() {
        thread::spawn(move || shared.publish(change));
    } else {
        tell(KEPT_HERE, change);
    }
}

/// Something else took the place of this.
pub fn lost(gift: &Arc<Gift>) {
    if let Some(shared) = shared() {
        shared.now().gift.take_if(|own| Arc::ptr_eq(own, gift));
    }
}

/// These files, or why the viewer doesn't get them.
pub fn files(paths: &[PathBuf]) -> Result<Vec<u8>, u8> {
    let size = |path| std::fs::metadata(path).map_or(0, |file| file.len());
    if paths.iter().any(|path| path.is_dir()) {
        Err(KEPT_FOLDER)
    } else if paths.iter().map(size).sum::<u64>() > MAX_TRANSFER as u64 {
        Err(KEPT_TOO_LARGE)
    } else {
        omaportal_session::transfer::files(paths).map_err(|_| KEPT_HERE)
    }
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    /// Sends what was copied. Each waits for the one before.
    fn publish(&self, change: u32) {
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap();
        let current = |now: &Now| now.told && now.change == change;
        if !current(&self.now()) {
            return;
        }
        let packet = self.board.packet();
        // By now, it may be out of date.
        if current(&self.now()) {
            match packet {
                Ok(packet) => super::clipboard(&packet, change, false),
                Err(why) => tell(why, change),
            }
        }
    }

    fn put(&self, mut gift: Gift) -> Result<()> {
        let last = self.now().gift.clone();
        gift.before = match last {
            Some(last) => last.before.clone(),
            None => self.board.before(),
        };
        gift.since = Instant::now();
        let gift = Arc::new(gift);
        // Something else can take its place as soon as it is there.
        let mut now = self.now();
        let last = (mem::take(&mut now.told), now.gift.replace(gift.clone()));
        drop(now);
        self.board.put(&gift).inspect_err(|_| {
            let mut now = self.now();
            (now.told, now.gift) = last;
        })
    }

    fn import(&self, packet: &[u8]) -> Result<()> {
        let (kind, concealed) = kind(packet).context("Nothing to paste")?;
        let state = State::Here(Arc::new(board::unpacked(packet)?));
        self.put(Gift::new(0, kind, concealed, state))?;
        self.board.settle()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::output::{OUTPUT, Output};
    use std::sync::mpsc;

    fn gift(state: State) -> Gift {
        let gift = Gift::new(7, b'T', false, state);
        gift.keyed.store(true, Relaxed);
        gift
    }
    /// As apps here get it.
    fn text(text: &str) -> Vec<u8> {
        board::unpacked(format!("T{text}").as_bytes()).unwrap()
    }
    const NOBODY: fn(u32) = |_| panic!("nobody has to be asked");

    #[test]
    fn an_app_waits_for_the_viewer() {
        let gift = gift(State::There);
        let (asked, asks) = mpsc::channel();
        thread::scope(|scope| {
            let app = scope.spawn(|| gift.fetch(|change| asked.send(change).unwrap()));
            assert_eq!(asks.recv().unwrap(), 7);
            // Another one asks, too, but not the viewer again.
            let other = scope.spawn(|| gift.fetch(NOBODY));
            gift.arrive("T字".as_bytes());
            for app in [app, other] {
                assert_eq!(**app.join().unwrap().unwrap(), text("字"));
            }
        });
        assert!(gift.given.load(Relaxed));
        assert_eq!(**gift.fetch(NOBODY).unwrap(), text("字"));
    }

    #[test]
    fn the_viewer_has_nothing_to_give() {
        let gift = gift(State::There);
        let (asked, asks) = mpsc::channel();
        for packet in [&b""[..], b"I\x89PNG"] {
            thread::scope(|scope| {
                let app = scope.spawn(|| gift.fetch(|change| asked.send(change).unwrap()));
                asks.recv().unwrap();
                gift.arrive(packet);
                assert_eq!(app.join().unwrap(), None);
            });
        }
        assert!(!gift.given.load(Relaxed));
    }

    #[test]
    fn a_history_gets_nothing() {
        let gift = Gift::new(1, b'T', true, State::There);
        assert_eq!(gift.fetch(NOBODY), None);
        gift.keyed.store(true, Relaxed);
        gift.arrive(b"Pword");
        assert!(gift.fetch(NOBODY).is_some());
    }

    #[test]
    fn what_stays() {
        let mut gift = gift(State::Here(Arc::new(text("theirs"))));
        let before = Some(board::noted(b'T', &text("line\nline")));
        gift.before = before.clone();
        assert_eq!(gift.leaves(), before);
        gift.fetch(NOBODY).unwrap();
        assert_eq!(gift.leaves(), Some(board::noted(b'T', &text("theirs"))));
        gift.concealed = true;
        assert_eq!(gift.leaves(), before);
        gift.before = None;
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
