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

use super::{
    display::{Display, on_desktop},
    options::Options,
};
use crate::connection::{LaunchIntent, LaunchTarget};
use anyhow::Result;
// Brings SDL along.
use omaportal_sdl as _;
use omaportal_session::{
    pins,
    settings::{machine_args, runtime},
};
use sdl3_sys::everything::*;
use std::{
    cell::RefCell,
    env,
    ffi::{CStr, CString, OsString, c_char, c_void},
    fs::File,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
};

unsafe extern "C" {
    fn omaportal_menu();
    fn omaportal_hide();
    fn omaportal_front(window: *mut c_void, first: bool);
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

/// What people call the keys of ⌃, ⌥, ⇧ and ⌘ here.
pub const NAMES: [&str; 4] = ["Ctrl+", "Alt+", "Shift+", "Super+"];
/// What a key and those held with it are for this app of a Mac.
pub fn for_a_mac(_: &str, key: SDL_Keycode, held: i32) -> (SDL_Keycode, i32) {
    (key, held)
}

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
/// It opens there anyway.
pub fn take_the_front() {}
/// macOS only does this by itself for apps that show a window right away.
pub fn arrive(window: *mut SDL_Window, first: bool) {
    if let Some(window) = cocoa(window) {
        unsafe { omaportal_front(window, first) };
    }
}

const PROGRAM: &str = "Contents/MacOS/omaportal-viewer";

/// Goes on as another program. Only returns if that doesn't work.
fn become_program(program: &Path, args: Vec<OsString>) {
    let error = Command::new(program).args(args).exec();
    eprintln!("Cannot run {}: {error}", program.display());
}

/// What this program was started with. A pin only has it in the app around it.
pub fn arguments() -> Vec<OsString> {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    if args.is_empty()
        && let Some(request) = pins::own_request()
    {
        args = request.into_iter().map(OsString::from).collect();
    }
    if let Some(program) = pins::renewed() {
        become_program(&program, args.clone());
    }
    args
}

/// Windows belong to the app that has their program. So this goes on as one with
/// the right name and icon, if it isn't in there already.
pub fn introduce(o: &Options, args: Vec<String>) {
    if o.bench || o.companion || o.floating {
        // The Dock has the main window already.
        unsafe { SDL_SetHint(SDL_HINT_MAC_BACKGROUND_APP, c"1".as_ptr()) };
        return;
    }
    let app = match o.target.identity(&o.machine) {
        Ok(app) if !app.is_empty() => PathBuf::from(app),
        Ok(_) => return,
        Err(error) => return eprintln!("This window has no app of its own: {error:#}"),
    };
    let real = |path: PathBuf| path.canonicalize().ok();
    let program = app.join(PROGRAM);
    if env::current_exe().ok().and_then(real) == real(program.clone()) {
        return;
    }
    let args = again(args, o);
    become_program(&program, args.into_iter().map(OsString::from).collect());
}

/// The same request for a program that starts over. Nobody has to choose a window
/// twice.
fn again(args: Vec<String>, o: &Options) -> Vec<String> {
    let known = |arg: &String| arg == "--bundle";
    let Some(window) = o.target.window().filter(|_| !args.iter().any(known)) else {
        return args;
    };
    let target = LaunchTarget::Window {
        id: window.id,
        pid: window.pid,
        bundle: &window.bundle,
        app: &window.app,
        title: &window.title,
    };
    let rest = machine_args(args.into_iter()).map_or(vec![], |(_, rest)| rest);
    let mut rest = rest.into_iter().skip(1).peekable();
    // What the request itself was about.
    if rest.next_if(|arg| arg == "--choose").is_some() || rest.peek().is_some_and(|arg| !arg.starts_with('-')) {
        rest.next();
    }
    let mut args = LaunchIntent { target }.args(&o.machine);
    args.extend(rest);
    args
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
fn starts_over_with_the_window_that_was_chosen() {
    let args = |text: &str| text.split(' ').map(String::from).collect::<Vec<_>>();
    let mut o = Options::default();
    o.machine.id = "0123456789abcdef".into();
    assert_eq!(again(args("remote org.App"), &o), ["remote", "org.App"]);
    o.target = super::options::Target::Window(super::apps::Window {
        id: 55,
        pid: 12,
        app: "App".into(),
        title: "A page".into(),
        bundle: "org.App".into(),
        icon: vec![],
    });
    let chosen = [
        &["window", "55", "--owner", "12", "--bundle", "org.App", "--app", "App"][..],
        &["--title", "A page", "--machine", "id:0123456789abcdef"],
    ]
    .concat();
    for request in ["pick", "pick --choose org.App", "app App", "window 55"] {
        assert_eq!(again(args(request), &o), chosen, "{request}");
        let request = format!("--machine studio {request} --mute");
        assert_eq!(again(args(&request), &o), [&chosen[..], &["--mute"]].concat());
    }
    let known = args("window 55 --owner 12 --bundle org.App");
    assert_eq!(again(known.clone(), &o), known);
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
