//! What is different on Linux, and on Wayland above all.
//!
//! The viewer knows this folder as `system`. Another one has parts with the same
//! names, so nothing else has to ask where it runs.
mod awake;
pub mod canvas;
pub mod clipboard;
pub mod codec;
mod desktop;
mod drag;
mod fonts;
mod front;
pub mod screen;
pub mod selection;
mod touchpad;

use super::options::Options;
use anyhow::Result;
use omaportal_session::hyprland;
use sdl3_sys::everything::*;
use std::{
    cell::RefCell,
    env,
    ffi::{CStr, CString, OsString},
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    },
    path::PathBuf,
    process::{Command, Stdio},
    ptr::null_mut,
    thread,
};
use wayland_client::{
    Connection, Proxy,
    backend::{Backend, ObjectId},
    protocol::wl_surface::WlSurface,
};

pub use front::{activate, arrive, take_the_front, token};

/// What SDL calls whatever shows its windows to somebody. Tests and scripts have
/// something else.
pub const DESKTOPS: [&CStr; 2] = [c"wayland", c"x11"];
/// What can draw them, the best first.
#[cfg(test)]
pub const RENDERERS: [&CStr; 3] = [c"opengl", c"opengles2", c"software"];

/// The desktop acts on every shortcut it knows, and a window only gets those that
/// it asks for.
pub const KEEPS_SHORTCUTS: bool = true;

/// What people call the keys of ⌃, ⌥, ⇧ and ⌘ here.
pub const NAMES: [&str; 4] = ["Ctrl+", "Alt+", "Shift+", "Super+"];
/// What a key and those held with it are for this app of a Mac.
pub fn for_a_mac(_: &str, key: SDL_Keycode, held: i32) -> (SDL_Keycode, i32) {
    (key, held)
}

/// What a window needs for as long as it is open.
#[derive(Default)]
pub struct Extras {
    // Looked up on first use. None if the compositor has no virtual keyboard.
    desktop: RefCell<Option<Option<desktop::Desktop>>>,
    awake: RefCell<Option<awake::Awake>>,
    drags: RefCell<Option<drag::Drags>>,
    touchpad: RefCell<Option<touchpad::Touchpad>>,
}

fn on_wayland() -> bool {
    let driver = unsafe { SDL_GetCurrentVideoDriver() };
    !driver.is_null() && unsafe { CStr::from_ptr(driver) } == c"wayland"
}
/// SDL's connection to the compositor, and this window there. SDL owns both,
/// and they outlive whoever asks.
fn wayland(window: *mut SDL_Window) -> Option<(Connection, WlSurface)> {
    let pointer =
        |name| unsafe { SDL_GetPointerProperty(SDL_GetWindowProperties(window), name, null_mut()) };
    let display = pointer(SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER);
    let surface = pointer(SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER);
    if display.is_null() || surface.is_null() {
        return None;
    }
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
    let surface = WlSurface::from_id(&connection, id).ok()?;
    Some((connection, surface))
}

/// Returns whether SDL can show windows now.
pub fn start() -> bool {
    // Some SDL builds prefer Xwayland even when a Wayland socket is
    // advertised. Respect user driver lists and offscreen test hints.
    if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|value| !value.is_empty()))
        && env::var_os("SDL_VIDEODRIVER").is_none()
    {
        unsafe {
            SDL_SetHintWithPriority(
                SDL_HINT_VIDEO_DRIVER,
                c"wayland,x11".as_ptr(),
                SDL_HINT_DEFAULT,
            )
        };
    }
    unsafe { SDL_Init(SDL_INIT_VIDEO) }
}

/// Whether keys arrive that the input method already used.
pub fn sees_used_keys() -> bool {
    !on_wayland()
}

/// Nobody may look into this process from now on.
pub fn keep_secrets() {
    // SAFETY: Only affects who may do that.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
}

/// Something that only one process can have at a time. It gives it back when it
/// ends, however that happens.
pub struct Claim(#[allow(dead_code)] UnixDatagram);
pub fn claim(name: &str) -> Option<Claim> {
    let address = SocketAddr::from_abstract_name(format!("omaportal.{name}")).ok()?;
    UnixDatagram::bind_addr(&address).ok().map(Claim)
}

/// Where this desktop puts downloads, if it says so.
pub fn downloads() -> Option<PathBuf> {
    let named = Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8(named.stdout).ok()?;
    Some(path.trim_end_matches('\n').into())
}
/// Says that they are there now. The notification may outlive this window.
pub fn show_saved(files: &[PathBuf]) {
    let helper = env::current_exe().map(|exe| exe.with_file_name("omaportal-saved"));
    match helper.and_then(|helper| {
        Command::new(helper)
            .args(files)
            .stdin(Stdio::null())
            .spawn()
    }) {
        Ok(mut child) => {
            thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("Saved {files:?}, but could not say so: {e}"),
    }
}

pub fn arguments() -> Vec<OsString> {
    env::args_os().skip(1).collect()
}

/// Names the app that the desktop shows its windows as.
pub fn introduce(o: &Options, _: Vec<String>) {
    if o.floating {
        hyprland::float("omaportal-floating", "^omaportal-floating$", None);
        return name_app("omaportal-floating");
    }
    // Rules for the app's window aren't meant for others that it opens.
    let app = o.target.identity(&o.machine).ok().filter(|_| !o.companion);
    let id = app.unwrap_or_else(|| {
        let window = o.target.window().map_or(0, |window| window.id);
        format!("omaportal-window-{}-{window}", o.machine.id)
    });
    // It can't take the shape of a tile.
    if o.machine.is_phone() {
        hyprland::float("omaportal-iphone", &format!("^{id}$"), None);
    }
    name_app(&id);
}
fn name_app(id: &str) {
    if let Ok(id) = CString::new(id) {
        unsafe { SDL_SetHint(SDL_HINT_APP_ID, id.as_ptr()) };
    }
}

/// What this program does here besides mirrors, if it is asked for that.
pub fn chore(args: &[OsString]) -> Option<Result<()>> {
    let (first, rest) = args.split_first()?;
    (first == selection::KEEPER).then(|| selection::keep(rest))
}
