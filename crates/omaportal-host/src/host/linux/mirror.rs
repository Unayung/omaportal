//! One window of this computer on a stage of its own, for a viewer that sees it and
//! types there.
use super::{
    super::{record, send},
    apps::{Apps, clean},
    audio,
    capture::{Camera, GONE, Subject},
    clipboard, desktop, exit, fail, greet,
    hands::Hands,
    keys, rate, screens,
    sign::{self, Seen},
    stage::{SCALE, Stage, lua},
    video,
    windows::{self, Window},
};
use crate::protocol::{
    COMMAND, Size,
    wire::{CHILD_WINDOW, END},
};
use anyhow::{Context, Result, anyhow, bail};
use omaportal_session::hyprland;
use std::{
    os::unix::net::UnixStream,
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct Session {
    stage: Mutex<Stage>,
    /// Without them, the viewer only looks.
    hands: Option<Hands>,
    pressed: Mutex<keys::Pressed>,
    /// What the viewer asked for, or what followed when that closed.
    window: Mutex<Window>,
    /// Keys get to a window on the stage, or to the program that locked this computer.
    /// The viewer sees that one instead.
    focused: AtomicBool,
}
static SESSION: OnceLock<Session> = OnceLock::new();

/// How long an app may take to open its first window. The viewer waits longer.
const OPENING: Duration = Duration::from_secs(12);
/// Some apps start through a helper, and then nothing tells whose window it is. But
/// there is hardly another one that opens just now.
const ANY: Duration = Duration::from_secs(2);
/// V, which pastes.
pub const PASTE: i32 = 9;
/// A window has the focus after this time, or it doesn't get it.
const FOCUSING: Duration = Duration::from_millis(150);

/// What is too small is a helper that nobody wants to see.
pub fn worthwhile(window: &Window) -> bool {
    window.size.0 >= 100 && window.size.1 >= 60
}

/// The size of a stage that shows this window as it is.
fn size(window: &Window) -> Size {
    let pixels = |points: i64| points.clamp(100, 2048) as i32 * SCALE;
    let (w, h) = rate::fit(pixels(window.size.0), pixels(window.size.1));
    Size(w, h)
}

pub fn window(id: u32, pid: i32, rate: i32, allowed: bool) -> Result<()> {
    desktop::check()?;
    let windows = windows::all()?;
    let window = windows.into_iter().find(|w| w.id == id && w.pid == pid);
    let window = window.context(GONE)?;
    let apps = Apps::installed();
    let name = apps.name(&apps.owner(&window).context(GONE)?, &window);
    show(Stage::raise(size(&window))?, window, name, rate, allowed)
}

pub fn mirror(bundle: &str, rate: i32, allowed: bool, front: bool) -> Result<()> {
    desktop::check()?;
    let apps = Apps::installed();
    let all = windows::all()?;
    let mut windows = all.clone();
    windows.retain(|w| worthwhile(w) && apps.owner(w).as_deref() == Some(bundle));
    let alone = |w: &Window| windows::parent(w, &all).is_none();
    if windows.iter().any(alone) {
        // Dialogs come along.
        windows.retain(alone);
    }
    if windows.len() > 1 && !front {
        send(b"CHOOSE\n");
        exit(0);
    }
    let (stage, window) = match windows.into_iter().next() {
        Some(window) => (Stage::raise(size(&window))?, window),
        None => {
            // Large enough for any app. The viewer says what it wants later.
            let stage = Stage::raise(Size(2400, 1600))?;
            let window = open(&apps, bundle, &stage)?;
            (stage, window)
        }
    };
    let (id, pid) = (window.id, window.pid);
    let (name, title) = (apps.name(bundle, &window), clean(window.title_or_class()));
    send(format!("TARGET\t{id}\t{pid}\t{name}\t{title}\n").as_bytes());
    show(stage, window, name, rate, allowed)
}

/// Starts an app on this stage and waits for its window.
fn open(apps: &Apps, bundle: &str, stage: &Stage) -> Result<Window> {
    let app = apps
        .get(bundle)
        .context("Application no longer installed")?;
    let before: Vec<_> = windows::all()?.iter().map(|w| w.id).collect();
    let (command, name) = (lua(&app.command()?), lua(&stage.name));
    windows::run(&format!("hl.exec_cmd({command},{{monitor={name}}})"))?;
    let begin = Instant::now();
    while begin.elapsed() < OPENING {
        thread::sleep(Duration::from_millis(50));
        let mut new = windows::all()?;
        new.retain(|w| !before.contains(&w.id) && worthwhile(w));
        let own = |w: &Window| apps.owner(w).as_deref() == Some(bundle) || stage.shows(w);
        let any = |_: &Window| begin.elapsed() > ANY;
        if let Some(i) = new.iter().position(own).or(new.iter().position(any)) {
            return Ok(new.swap_remove(i));
        }
    }
    bail!("App opened without a shareable window. Try Desktop.")
}

fn show(mut stage: Stage, window: Window, name: String, rate: i32, allowed: bool) -> Result<()> {
    // Nothing gets lost between this and the first look.
    let events = hyprland::events().context("Hyprland doesn't answer")?;
    stage.take(&window.address)?;
    let camera = Camera::new(&Subject::Screen(&stage.name), true)?;
    let hands = allowed.then(|| Hands::new(&stage.name, false));
    let hands = hands.transpose()?;
    let size = stage.size();
    let app = window.pid;
    let session = SESSION.get_or_init(|| Session {
        stage: Mutex::new(stage),
        hands,
        pressed: Default::default(),
        window: Mutex::new(window),
        focused: AtomicBool::new(screens::locked()),
    });
    sign::show(Seen::App(name), allowed);
    greet(size, Size(size.0 / SCALE, size.1 / SCALE), 0, allowed);
    video::start(rate, |error| fail(&error));
    audio::start(app);
    thread::spawn(|| session.follow(events));
    camera.film().inspect_err(|error| fail(error))
}

/// Nothing went wrong, so the viewer doesn't try again.
fn over() -> ! {
    record(END, &[]);
    exit(0)
}

impl Session {
    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap()
    }
    fn window(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap()
    }

    /// Everything that Hyprland does concerns the stage as well.
    fn follow(&self, events: UnixStream) -> ! {
        for (event, of) in windows::events(events) {
            // An address, and then what else there is to say.
            let address = format!("0x{}", of.split(',').next().unwrap_or_default());
            match event.as_str() {
                "activewindowv2" => self.look(&address),
                "openwindow" => self.opened(&address),
                "closewindow" => self.closed(&address),
                "movewindowv2" => self.moved(&address),
                "openlayer" => self.cover(),
                "configreloaded" => self.again(),
                _ => {}
            }
        }
        fail(&anyhow!("Hyprland ended"))
    }

    fn find(&self, address: &str) -> Option<Window> {
        let windows = windows::all().ok()?;
        windows.into_iter().find(|w| w.address == address)
    }

    /// Whether the window with the focus is here. There is none while this computer
    /// is locked.
    fn look(&self, address: &str) {
        let here = match self.find(address) {
            Some(window) => self.stage().shows(&window),
            None => screens::locked(),
        };
        self.focused.store(here, Ordering::Release);
    }

    /// Another window of the app gets its own mirror. A dialog stays where it is.
    fn opened(&self, address: &str) {
        let Ok(windows) = windows::all() else {
            return;
        };
        let Some(window) = windows.iter().find(|w| w.address == address) else {
            return;
        };
        if window.floating {
            // Hyprland opens everything on the screen with the focus. That isn't the
            // stage while someone uses this computer.
            let mut stage = self.stage();
            let ours = windows::parent(window, &windows).is_some_and(|w| stage.shows(w));
            if !ours && !stage.shows(window) {
                return;
            }
            let _ = stage.join(window);
            drop(stage);
            // If it only floats because of a rule, it was taken for one of the windows
            // behind. Those for X11 know better when they want the focus.
            if self.focused.load(Ordering::Acquire) && !window.x11 && !window.pinned {
                let _ = windows::focus(address);
            }
            return;
        }
        if self.hands.is_none() || !self.stage().shows(window) {
            return;
        }
        let apps = Apps::installed();
        let Some(id) = apps.owner(window) else {
            return;
        };
        let short = |text: String| text.chars().take(160).collect::<String>();
        let name = short(apps.name(&id, window));
        let title = short(clean(window.title_or_class()));
        let row = format!("{}\t{}\ttile\t{name}\t{title}", window.id, window.pid);
        record(CHILD_WINDOW, row.as_bytes());
    }

    /// The end, unless there is another one to show.
    fn closed(&self, address: &str) {
        let mut window = self.window();
        let mut stage = self.stage();
        if window.address != address {
            let _ = stage.less();
            return;
        }
        let mut windows = windows::all().unwrap_or_default();
        windows.retain(|w| stage.shows(w) && worthwhile(w));
        if let Some(next) = windows.into_iter().next() {
            let _ = stage.fill(&next.address);
            let _ = stage.less();
            audio::follow(next.pid);
            *window = next;
            return;
        }
        drop((window, stage));
        over()
    }

    /// The end, if another mirror takes the window, or whoever sits here does.
    fn moved(&self, address: &str) {
        let ours = self.window().address == address;
        if ours && self.find(address).is_some_and(|w| !self.stage().shows(&w)) {
            over()
        }
    }

    /// Only the window is for the viewer, and not the bar of this computer.
    fn cover(&self) {
        let address = self.window().address.clone();
        let _ = self.stage().cover(&address);
    }

    /// Hyprland has read its configuration, and forgotten everything else.
    fn again(&self) {
        let _ = self.stage().rule();
        if let Some(hands) = &self.hands {
            hands.rule();
        }
        let address = self.window().address.clone();
        let _ = self.stage().fill(&address);
    }

    /// Which window gets the keys. It may be a dialog.
    fn front(&self) -> String {
        let first = self.window().address.clone();
        let mut windows = windows::all().unwrap_or_default();
        let stage = self.stage();
        windows.retain(|w| w.address == first || w.floating && !w.pinned && stage.shows(w));
        windows.into_iter().next().map_or(first, |w| w.address)
    }

    /// Makes sure that keys get to the stage, and not to whoever sits here.
    fn focus(&self) -> bool {
        let here = || self.focused.load(Ordering::Acquire);
        if here() {
            return true;
        }
        let _ = windows::focus(&self.front());
        let begin = Instant::now();
        while !here() && begin.elapsed() < FOCUSING {
            thread::sleep(Duration::from_millis(2));
        }
        here()
    }
}

/// Does what the viewer did, if that gets to the right window.
pub fn post(kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> bool {
    let Some((session, hands)) = control() else {
        return false;
    };
    if kind != b'K' {
        let modifiers = keys::shortcut(kind, a, modifiers, terminal);
        return hands.post(kind, a, b, c, modifiers);
    }
    if keys::modifier(a) == Some(COMMAND) {
        return true;
    }
    if b == 0 {
        let key = session.pressed.lock().unwrap().up(a);
        return hands.post(kind, key, 0, 0, modifiers);
    }
    clipboard::keyed();
    if !session.focus() {
        return false;
    }
    // Apps repeat a key by themselves while it is held.
    if c != 0 {
        return true;
    }
    let (key, modifiers) = session.pressed.lock().unwrap().down(a, modifiers, terminal);
    hands.post(kind, key, b, 0, modifiers)
}

fn control() -> Option<(&'static Session, &'static Hands)> {
    let session = SESSION.get()?;
    Some((session, session.hands.as_ref()?))
}

pub fn text(text: &str) -> bool {
    control().is_some_and(|(session, hands)| session.focus() && hands.text(text))
}

pub fn focused() -> bool {
    control().is_some_and(|(session, _)| session.focused.load(Ordering::Acquire))
}

/// Whether the stage has the focus, after a try to get it.
pub fn focus() -> bool {
    control().is_some_and(|(session, _)| session.focus())
}

/// Whether the window with the focus takes its shortcuts with Shift.
fn terminal() -> bool {
    let windows = windows::all().unwrap_or_default();
    let window = windows.first();
    window.is_some_and(|window| window.terminal || Apps::installed().terminal(window))
}

/// What is held with the key that pastes.
pub fn paste() -> i32 {
    keys::shortcut(b'K', PASTE, COMMAND, terminal)
}

pub fn resize(Size(w, h): Size) {
    if let Some(session) = SESSION.get() {
        let (w, h) = rate::fit(w & !1, h & !1);
        if let Err(error) = session.stage().resize(Size(w, h)) {
            eprintln!("Could not resize: {error}");
        }
    }
}

/// The end of the session, whatever the reason.
pub fn end() {
    if let Some(session) = SESSION.get() {
        session.stage().strike();
    }
}
