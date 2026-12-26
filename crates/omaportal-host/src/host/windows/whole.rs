//! The main screen of this computer, for a viewer that wants all of it.
use super::{
    super::{
        Desktop,
        pictures::{rate, video},
    },
    capture::{Camera, Subject},
    clipboard, desktop, exit, fail, greet,
    hands::Hands,
    pointer,
    windows::{self, size},
};
use crate::protocol::Size;
use ::windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    UI::{
        HiDpi::GetDpiForSystem,
        WindowsAndMessaging::{EVENT_OBJECT_NAMECHANGE, OBJID_CURSOR},
    },
};
use anyhow::{Result, ensure};
use std::{sync::OnceLock, thread};

struct Session {
    /// Where the screen is among all of them, in pixels.
    area: RECT,
    /// Without them, the viewer only looks.
    hands: Option<Hands>,
}
static SESSION: OnceLock<Session> = OnceLock::new();

pub fn show(wanted: Desktop) -> Result<()> {
    desktop::check()?;
    ensure!(
        !wanted.bench,
        "Only a Mac can do this. Try --bench-pattern."
    );
    ensure!(
        wanted.main,
        "Windows has no other screen than its own. Open its desktop without --virtual."
    );
    // The screen stays on for as long as this thread, which films.
    desktop::stay_awake();
    let mut about = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: These only ask.
    let (screen, dots) = unsafe {
        let screen = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(screen, &mut about).ok()?;
        (screen, GetDpiForSystem())
    };
    let area = about.rcMonitor;
    let (w, h) = size(&area);
    let points = |pixels: i32| pixels * 96 / dots.max(96) as i32;
    let points = (points(w), points(h));
    let camera = Camera::new(Subject::Screen(screen))?;
    SESSION.get_or_init(|| Session {
        area,
        hands: wanted.allowed.then(Hands::default),
    });
    let events = windows::events();
    greet(
        rate::possible(w, h),
        Size(points.0, points.1),
        1,
        wanted.allowed,
    );
    video::start(wanted.rate, |error| fail(&error));
    thread::spawn(move || {
        pointer::tell((w, h), points);
        for event in events {
            if (event.kind, event.part) == (EVENT_OBJECT_NAMECHANGE, OBJID_CURSOR.0) {
                pointer::tell((w, h), points);
            }
        }
    });
    if let Err(error) = camera.film() {
        fail(&error);
    }
    exit(0)
}

/// Does what the viewer did. None if it has a window instead of a whole screen.
pub fn post(kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> Option<bool> {
    let session = SESSION.get()?;
    if kind == b'K' && b != 0 {
        clipboard::keyed();
    }
    let hands = session.hands.as_ref();
    Some(hands.is_some_and(|hands| hands.post(Some(&session.area), kind, a, b, c, modifiers)))
}

pub fn text(text: &str) -> Option<bool> {
    let session = SESSION.get()?;
    Some(session.hands.as_ref().is_some_and(|hands| hands.text(text)))
}

/// Everything that has the focus here is on the screen that the viewer sees.
pub fn focused() -> Option<bool> {
    SESSION.get().map(|session| session.hands.is_some())
}
