//! What is different on macOS.
//!
//! The viewer knows this folder as `system`. The one for Linux has parts with the
//! same names, so nothing else has to ask where it runs.
pub mod canvas;
pub mod clipboard;
pub mod codec;
mod drag;
pub mod screen;
mod scrolls;
pub mod selection;

use super::display::{Display, on_desktop};
use anyhow::Result;
// Brings SDL along.
use omaportal_sdl as _;
use omaportal_session::settings::runtime;
use sdl3_sys::everything::*;
use std::{
    cell::RefCell,
    ffi::{CStr, CString, OsString, c_char, c_void},
    fs::File,
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr::null_mut,
};

unsafe extern "C" {
    fn omaportal_menu();
    fn omaportal_hide();
    fn omaportal_saved(path: *const c_char);
}

/// What SDL calls whatever shows its windows to somebody. Tests and scripts have
/// something else.
pub const DESKTOPS: [&CStr; 1] = [c"cocoa"];
/// What can draw them, the best first.
#[cfg(test)]
pub const RENDERERS: [&CStr; 2] = [c"metal", c"software"];
/// Apps get all shortcuts here, except for the few of macOS itself.
pub const KEEPS_SHORTCUTS: bool = false;

/// What a window needs for as long as it is open.
#[derive(Default)]
pub struct Extras {
    scrolls: RefCell<Option<scrolls::Scrolls>>,
}

/// SDL's window as macOS knows it.
fn cocoa(window: *mut SDL_Window) -> Option<*mut c_void> {
    let name = SDL_PROP_WINDOW_COCOA_WINDOW_POINTER;
    let window =
        unsafe { SDL_GetPointerProperty(SDL_GetWindowProperties(window), name, null_mut()) };
    (!window.is_null()).then_some(window)
}

/// Returns whether SDL can show windows now.
pub fn start() -> bool {
    unsafe {
        // Keys that are held down repeat. The other computer offers accents if it
        // likes to.
        let (hint, off) = (SDL_HINT_MAC_PRESS_AND_HOLD, c"0".as_ptr());
        SDL_SetHintWithPriority(hint, off, SDL_HINT_DEFAULT);
        let started = SDL_Init(SDL_INIT_VIDEO);
        if started && on_desktop() {
            omaportal_menu();
        }
        started
    }
}

/// Whether keys arrive that the input method already used.
pub fn sees_used_keys() -> bool {
    true
}

/// Nobody may look into this process from now on.
pub fn keep_secrets() {
    // SAFETY: Only affects who may do that.
    unsafe { libc::ptrace(libc::PT_DENY_ATTACH, 0, null_mut(), 0) };
}

/// Something that only one process can have at a time. It gives it back when it
/// ends, however that happens.
pub struct Claim(#[allow(dead_code)] File);
pub fn claim(name: &str) -> Option<Claim> {
    let path = runtime()?.join(format!("omaportal.{name}.lock"));
    let file = File::create(path).ok()?;
    file.try_lock().ok()?;
    Some(Claim(file))
}

/// macOS has just one place for them.
pub fn downloads() -> Option<PathBuf> {
    None
}
/// Says that they are there now.
pub fn show_saved(files: &[PathBuf]) {
    for file in files {
        if let Ok(path) = CString::new(file.as_os_str().as_bytes()) {
            unsafe { omaportal_saved(path.as_ptr()) };
        }
    }
}

/// What whoever started this process got to bring its window to the front.
pub fn token() -> String {
    String::new()
}
/// SDL knows how.
pub fn activate(_: *mut SDL_Window, _: String) -> Option<()> {
    None
}

/// What this program does here besides mirrors, if it is asked for that.
pub fn chore(_: &[OsString]) -> Option<Result<()>> {
    None
}

impl Display {
    pub fn keep_awake(&self, on: bool) {
        unsafe {
            if on {
                SDL_DisableScreenSaver()
            } else {
                SDL_EnableScreenSaver()
            }
        };
    }
    /// Whether this desktop lets the viewer hand shortcuts back.
    pub fn shares_shortcuts(&self) -> bool {
        true
    }
    /// The few that every Mac app has. They would only make this window useless on
    /// the other computer.
    pub fn lend_key(&self, key: SDL_Keycode, _: u16, held: i32) -> bool {
        use crate::protocol::COMMAND;
        match (key, held) {
            (SDLK_H, COMMAND) => unsafe { omaportal_hide() },
            (SDLK_M, COMMAND) => unsafe {
                SDL_MinimizeWindow(self.window);
            },
            // macOS has these before any window does.
            (SDLK_TAB | SDLK_SPACE | SDLK_GRAVE, COMMAND) => {}
            _ => return false,
        }
        true
    }
    /// Only for desktops that move windows with a modifier.
    pub fn lend_button(&self, _: u8) -> bool {
        false
    }
    pub fn lend_wheel(&self, _: i32) {}
}

#[test]
fn only_one_can_have_it() {
    let name = format!("test{}", std::process::id());
    let first = claim(&name);
    assert!(first.is_some() && claim(&name).is_none());
    drop(first);
    assert!(claim(&name).is_some());
    let _ = std::fs::remove_file(runtime().unwrap().join(format!("omaportal.{name}.lock")));
}
