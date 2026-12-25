//! A whole screen of this computer for the viewer: the one in front, or one more that
//! is as large as the viewer wants, with workspaces of its own.
use super::{
    super::{Desktop, reconnect},
    audio,
    capture::{self, Camera, Subject},
    clipboard, desktop, fail, greet,
    hands::Hands,
    rate, screens,
    sign::{self, Seen},
    stage::{self, Stage, lua},
    video, windows,
};
use crate::{
    host::output,
    protocol::{Scale, Size},
};
use anyhow::{Context, Result, anyhow, ensure};
use omaportal_session::hyprland;
use std::{
    os::unix::net::UnixStream,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct Session {
    /// The one that the viewer sees.
    screen: Mutex<String>,
    /// Whether it belongs to whoever sits here.
    own: bool,
    /// None if there is nothing to put back at the end.
    stage: Option<Mutex<Stage>>,
    /// Without them, the viewer only looks.
    hands: Option<Hands>,
    /// Keys get to this screen.
    focused: AtomicBool,
    /// When the viewer pressed a key or a button.
    pressed: Mutex<Option<Instant>>,
}
static SESSION: OnceLock<Session> = OnceLock::new();

/// What happens within this time after a key is what it was for.
const FOLLOWS: Duration = Duration::from_millis(500);
/// Until Hyprland no longer lists a screen that has nothing to show.
const NOTICED: Duration = Duration::from_millis(200);

pub fn show(wanted: Desktop) -> Result<()> {
    desktop::check()?;
    ensure!(
        !wanted.bench,
        "Only a Mac can do this. Try --bench-pattern."
    );
    // Nothing gets lost between this and the first look.
    let events = hyprland::events().context("Hyprland doesn't answer")?;
    screens::settle();
    let all = screens::all();
    // Without any display, there has to be one more in any case.
    let there = stage::front(&all).filter(|_| wanted.main).cloned();
    let own = there.is_some();
    let (screen, stage) = if let Some(screen) = there {
        screens::wake(&screen.name);
        // Someone who only looks sees what is in every other picture of it.
        let stage = wanted.allowed.then(|| Stage::share(&screen)).transpose()?;
        (screen, stage)
    } else {
        let Size(w, h) = wanted.size;
        let (w, h) = rate::fit(w, h);
        let stage = Stage::add(Size(w, h))?;
        (stage.screen().context("The screen is gone")?, Some(stage))
    };
    // They also see the pointer of whoever sits here.
    let mut camera = Camera::new(&Subject::Screen(&screen.name), wanted.allowed)?;
    let hands = wanted.allowed.then(|| Hands::new(&screen.name, true));
    let hands = hands.transpose()?;
    let (w, h) = screen.pixels;
    let size = rate::possible(w as i32, h as i32);
    let points = screen.size();
    let session = SESSION.get_or_init(|| Session {
        own,
        stage: stage.map(Mutex::new),
        hands,
        focused: AtomicBool::new(screen.focused),
        pressed: Mutex::default(),
        screen: Mutex::new(screen.name),
    });
    // What the viewer opens belongs here.
    focus();
    let points = Size(points.0 as i32, points.1 as i32);
    let seen = if own { Seen::Desktop } else { Seen::Screen };
    sign::show(seen, wanted.allowed);
    greet(size, points, 1, wanted.allowed);
    video::start(wanted.rate, |error| fail(&error));
    if wanted.audio {
        audio::start(0);
    }
    thread::spawn(|| session.follow(events));
    loop {
        if let Err(error) = camera.film() {
            thread::sleep(NOTICED);
            let name = session.screen();
            if !session.own || screens::all().iter().any(|s| s.name == name) {
                fail(&error);
            }
        }
        camera = session.turn().unwrap_or_else(|error| fail(&error));
    }
}

impl Session {
    fn screen(&self) -> String {
        self.screen.lock().unwrap().clone()
    }

    fn follow(&self, events: UnixStream) -> ! {
        for (event, of) in windows::events(events) {
            match event.as_str() {
                "configreloaded" => self.again(),
                "monitoradded" | "monitorremoved" => self.check(),
                "focusedmon" => self.look(of.split(',').next().unwrap_or_default()),
                _ => {}
            }
        }
        fail(&anyhow!("Hyprland ended"))
    }

    /// Hyprland has read its configuration, and forgotten everything else.
    fn again(&self) {
        if let Some(stage) = &self.stage {
            let _ = stage.lock().unwrap().rule();
        }
        if let Some(hands) = &self.hands {
            hands.rule();
        }
    }

    /// A display came or went. The viewer may need another screen.
    fn check(&self) {
        let stage = self.stage.as_ref().map(|stage| stage.lock().unwrap());
        if stage.is_some_and(|stage| !stage.fits()) {
            reconnect();
        }
    }

    /// Another screen has the focus. If the viewer went there with a shortcut, it
    /// wants to see that one. Someone who sits here can go wherever they want.
    fn look(&self, name: &str) {
        let here = name == self.screen();
        self.focused.store(here, Ordering::Release);
        let pressed = *self.pressed.lock().unwrap();
        if self.own && !here && pressed.is_some_and(|at| at.elapsed() < FOLLOWS) {
            capture::stop();
        }
    }

    /// Goes on with the screen that is in front now.
    fn turn(&self) -> Result<Camera> {
        let all = screens::all();
        let Some(next) = stage::front(&all) else {
            // The viewer asks again, and gets a screen of its own.
            reconnect();
            loop {
                thread::park();
            }
        };
        // What the viewer pressed until now was for the other one.
        output::geometry_changed();
        *self.screen.lock().unwrap() = next.name.clone();
        self.focused.store(next.focused, Ordering::Release);
        screens::wake(&next.name);
        if let Some(stage) = &self.stage {
            stage.lock().unwrap().turn(next)?;
        }
        if let Some(hands) = &self.hands {
            hands.aim(&next.name)?;
        }
        Camera::new(&Subject::Screen(&next.name), self.hands.is_some())
    }

    /// Gives the keyboard to the screen that the viewer sees.
    fn focus(&self) {
        if self.hands.is_some() && !self.focused.load(Ordering::Acquire) {
            let name = lua(&self.screen());
            let _ = windows::run(&format!("hl.dispatch(hl.dsp.focus({{monitor={name}}}))"));
        }
    }
}

/// Whether the viewer sees what has the focus. None if it has a window instead of a
/// whole screen.
pub fn focused() -> Option<bool> {
    Some(SESSION.get()?.focused.load(Ordering::Acquire))
}

pub fn focus() -> Option<()> {
    SESSION.get().map(Session::focus)
}

/// Does what the viewer did.
pub fn post(kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> Option<bool> {
    let session = SESSION.get()?;
    if kind == b'K' && b != 0 {
        session.focus();
        clipboard::keyed();
    }
    if matches!(kind, b'K' | b'B') {
        *session.pressed.lock().unwrap() = Some(Instant::now());
    }
    let hands = session.hands.as_ref();
    Some(hands.is_some_and(|hands| hands.post(kind, a, b, c, modifiers)))
}

pub fn text(text: &str) -> Option<bool> {
    let session = SESSION.get()?;
    session.focus();
    Some(session.hands.as_ref().is_some_and(|hands| hands.text(text)))
}

/// Only the screen that is here for the viewer can have another size.
pub fn resize(size: Size, scale: Scale) -> Option<()> {
    let session = SESSION.get()?;
    if let Some(stage) = session.stage.as_ref().filter(|_| !session.own)
        && let Err(error) = stage.lock().unwrap().resize(size, scale)
    {
        eprintln!("Could not resize: {error}");
    }
    Some(())
}

/// The end of the session, whatever the reason.
pub fn end() {
    if let Some(stage) = SESSION.get().and_then(|session| session.stage.as_ref()) {
        stage.lock().unwrap().strike();
    }
}
