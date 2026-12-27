//! What is different on Linux. A desktop only shows windows to its own programs,
//! and only Hyprland lets them do everything that this needs.
pub mod apps;
mod audio;
pub mod board;
pub mod capture;
pub mod desktop;
mod hands;
mod keys;
mod mirror;
mod screens;
mod sign;
mod stage;
mod whole;
pub mod windows;

use super::{
    clipboard,
    output::Feedback,
    pictures::{pattern, pointer, rate, video},
};
use crate::protocol::{LINUX, Scale, Size};
use anyhow::{Result, bail};
use omaportal_session::hyprland;
use std::{
    path::PathBuf,
    process,
    sync::{Mutex, atomic::Ordering},
    thread,
    time::Duration,
};

pub use super::catalog::{answer as query, quit};
pub use desktop::{BLIND, launch};
pub use mirror::{mirror, window};
pub use whole::show as desktop;

pub const ABILITIES: &str = LINUX;
pub const NAME: &str = "linux";

pub fn folder() -> PathBuf {
    let runtime = desktop::runtime();
    if runtime.is_dir() {
        runtime.join("omaportal-host")
    } else {
        format!("/tmp/omaportal-{}", super::near::user()).into()
    }
}

/// What only this system is asked to do. None for everything else.
pub fn bridge(_: &[&str]) -> Option<Result<()>> {
    None
}

pub fn run(args: &[String]) -> Result<()> {
    match args {
        [command, stage] if command == "--after" => stage::after(stage),
        _ => bail!("Omaportal starts this when another computer opens a window of this one"),
    }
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
    clipboard::leave();
    capture::close();
    mirror::end();
    whole::end();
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
pub fn notifications() -> Result<()> {
    bail!("Notifications of a Linux computer don't come along yet")
}
pub fn open_notification(_: u32) {}

/// Another process answers until this desktop ends. Whoever logs in next gets a new
/// one, and that may be soon if there is nobody.
pub fn run_queries() -> Result<()> {
    let _ = desktop::check().and_then(|()| stage::clean());
    match hyprland::events() {
        Some(events) => windows::events(events).for_each(drop),
        None => thread::sleep(Duration::from_secs(2)),
    }
    Ok(())
}
pub fn status() -> u32 {
    if desktop::check().is_ok() { 7 } else { 0 }
}
pub fn test_input() -> bool {
    false
}

pub fn admit_blocked() {}
pub fn close() {}
pub fn post(_screen: u32, kind: u8, a: i32, b: i32, c: i32, m: i32) -> bool {
    whole::post(kind, a, b, c, m).unwrap_or_else(|| mirror::post(kind, a, b, c, m))
}
pub fn text(_screen: u32, text: &[u8]) -> bool {
    let write = |text| whole::text(text).unwrap_or_else(|| mirror::text(text));
    str::from_utf8(text).is_ok_and(write)
}
pub fn caret(_screen: u32, _wait_ms: i32) {}
pub fn menu(_row: u32) {}
/// Whether keys get to what the viewer sees. They do if that can have the focus.
pub fn focused() -> bool {
    whole::focus().is_some() || mirror::focus()
}
pub fn focus() {
    focused();
}
pub fn resize(size: Size, scale: Scale) {
    whole::resize(size, scale).unwrap_or_else(|| mirror::resize(size, scale));
}

/// The viewer says what it runs on and whose it is.
pub fn introduced(system: &str, name: &str) {
    keys::MAC.store(system == "macos", Ordering::Relaxed);
    sign::introduced(name);
}

/// The key that pastes, and what is held with it.
pub fn paste() -> (i32, i32) {
    (mirror::PASTE, mirror::paste())
}
pub fn watch_clipboard() {
    clipboard::watch();
}
pub fn begin_copy() {
    clipboard::pressed();
}
pub fn follow_drag(_down: bool) {}
pub fn export_drag() -> bool {
    false
}
pub fn import(packet: &[u8]) -> bool {
    clipboard::import(packet)
}
pub fn offer(kinds: u32, change: u32, heard: u32) {
    clipboard::offer(kinds, change, heard);
}
pub fn clipboard_arrives() {
    clipboard::arrives();
}
pub fn provide(change: u32, packet: &[u8]) {
    clipboard::provide(change, packet);
}

pub fn acknowledge(f: Feedback) {
    video::acknowledge(f);
}
pub fn mute(muted: bool) {
    audio::mute(muted);
}
/// There is only H.264.
pub fn picture(_: i32) {}

pub fn opened_by_mirror(_pid: i32) -> bool {
    false
}
pub fn open_here(_link: &str) -> Result<()> {
    bail!("Links stay here")
}
