//! What is different on Linux. A desktop only shows windows to its own programs,
//! and only Hyprland lets them do everything that this needs.
mod desktop;
mod encoder;
mod pattern;
mod picture;
mod rate;
mod video;

use super::{Desktop, output::Feedback};
use crate::protocol::{CONTROL, LINUX, Size};
use anyhow::{Result, bail};
use std::{path::PathBuf, process, sync::Mutex, thread, time::Duration};

pub use desktop::launch;

pub const ABILITIES: &str = LINUX;
/// The key that pastes, and what is held with it.
pub const PASTE: (i32, i32) = (9, CONTROL);

pub fn folder() -> PathBuf {
    let runtime = desktop::runtime();
    if runtime.is_dir() {
        runtime.join("omaportal-host")
    } else {
        format!("/tmp/omaportal-{}", super::service::user()).into()
    }
}

/// What only this system is asked to do. None for everything else.
pub fn bridge(_: &[&str]) -> Option<Result<()>> {
    None
}

pub fn run(_: &[String]) -> Result<()> {
    bail!("Omaportal starts this when another computer opens a window of this one")
}

/// The end of the session, from any thread. The first one cleans up.
pub fn exit(code: i32) -> ! {
    static ENDING: Mutex<()> = Mutex::new(());
    let Ok(_first) = ENDING.try_lock() else {
        loop {
            thread::sleep(Duration::from_secs(1));
        }
    };
    super::release();
    process::exit(code);
}

fn fail(error: &anyhow::Error) -> ! {
    super::send(format!("ERROR {error}\n").as_bytes());
    exit(1)
}

/// Tells the viewer what it gets, and then does what it says.
fn greet(Size(w, h): Size, points: Size, screen: u32, allowed: bool) {
    let Size(across, down) = points;
    let allowed_ = i32::from(allowed);
    super::send(format!("READY {w} {h} {allowed_} {across} {down}\n").as_bytes());
    thread::spawn(move || super::read(screen, allowed));
}

/// Synthetic frames need no desktop.
pub fn pattern(size: Size, rate: i32, _sound: bool) -> Result<()> {
    greet(size, Size(size.0 / 2, size.1 / 2), 0, false);
    video::start(rate, |error| fail(&error));
    pattern::play(size);
    Ok(())
}
pub fn mirror(_bundle: &str, _rate: i32, _allowed: bool, _front: bool) -> Result<()> {
    desktop::check()
}
pub fn window(_id: u32, _pid: i32, _rate: i32, _allowed: bool) -> Result<()> {
    desktop::check()
}
pub fn desktop(_: Desktop) -> Result<()> {
    desktop::check()
}
pub fn notifications() -> Result<()> {
    bail!("Notifications of a Linux computer don't come along yet")
}
pub fn open_notification(_: u32) {}

pub fn run_queries() -> Result<()> {
    desktop::check()?;
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}
pub fn status() -> u32 {
    if desktop::check().is_ok() { 7 } else { 0 }
}
pub fn test_input() -> bool {
    false
}
pub fn query(_kind: &str, _window: u32, _pid: i32) -> Result<Vec<u8>> {
    bail!("not yet")
}

pub fn focused() -> bool {
    true
}
pub fn focus() {}
pub fn admit_blocked() {}
pub fn close() {}
pub fn post(_screen: u32, _kind: u8, _a: i32, _b: i32, _c: i32, _m: i32) -> bool {
    false
}
pub fn text(_screen: u32, _text: &[u8]) -> bool {
    false
}
pub fn caret(_screen: u32, _wait_ms: i32) {}
pub fn menu(_row: u32) {}

pub fn watch_clipboard() {}
pub fn begin_copy() {}
pub fn follow_drag(_down: bool) {}
pub fn export_drag() -> bool {
    false
}
pub fn import(_: &[u8]) -> bool {
    false
}
pub fn offer(_kinds: u32, _change: u32, _heard: u32) {}
pub fn clipboard_arrives() {}
pub fn provide(_change: u32, _: &[u8]) {}

pub fn acknowledge(f: Feedback) {
    video::acknowledge(f);
}
pub fn mute(_: bool) {}
/// There is only H.264.
pub fn picture(_: i32) {}
pub fn resize(_: Size) {}

pub fn opened_by_mirror(_pid: i32) -> bool {
    false
}
pub fn open_here(_link: &str) -> Result<()> {
    bail!("Links stay here")
}
