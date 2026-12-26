//! What is different on Windows.
//!
//! The viewer knows this folder as `system`. The others have parts with the same names,
//! so nothing else has to ask where it runs.
pub mod canvas;
pub mod clipboard;
pub mod codec;
mod drag;
mod keys;
pub mod screen;
#[path = "../mac/selection.rs"]
pub mod selection;

use super::{display::Display, options::Options, scroll::Scroll};
use anyhow::Result;
// Brings SDL along.
use omaportal_sdl as _;
use omaportal_session::{
    pins::Pins,
    settings::runtime,
    system::{self, Undaunted, WAITS},
};
use sdl3_sys::everything::*;
use std::{
    env,
    ffi::{CStr, OsStr, OsString},
    fs::File,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, exit},
    sync::OnceLock,
    thread,
};
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetKernelObjectSecurity,
        },
        System::Threading::{GetCurrentProcess, PROCESS_BASIC_INFORMATION},
        UI::{
            Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput},
            Shell::SetCurrentProcessExplicitAppUserModelID,
            WindowsAndMessaging::{
                ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId,
            },
        },
    },
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation},
    core::{HSTRING, w},
};

pub use keys::{NAMES, for_a_mac};

/// What SDL calls whatever shows its windows to somebody. Tests and scripts have
/// something else.
pub const DESKTOPS: [&CStr; 1] = [c"windows"];
/// What can draw them, the best first.
#[cfg(test)]
pub const RENDERERS: [&CStr; 2] = [c"direct3d11", c"software"];
/// Windows only keeps those with its own key.
pub const KEEPS_SHORTCUTS: bool = false;

/// What a window needs for as long as it is open.
#[derive(Default)]
pub struct Extras;

/// Returns whether SDL can show windows now.
pub fn start() -> bool {
    unsafe { SDL_Init(SDL_INIT_VIDEO) }
}

/// Whether keys arrive that the input method already used.
pub fn sees_used_keys() -> bool {
    false
}

/// Nobody may look into this process from now on. Others can only wait for it or end it.
pub fn keep_secrets() {
    let rules = w!("D:P(A;;GA;;;SY)(A;;0x101001;;;OW)");
    let mut parsed = PSECURITY_DESCRIPTOR::default();
    // SAFETY: Only affects who may do that.
    unsafe {
        let version = SDDL_REVISION_1;
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(rules, version, &mut parsed, None)
            .is_ok()
        {
            let _ = SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, parsed);
            LocalFree(Some(HLOCAL(parsed.0)));
        }
    }
}

/// Something that only one process can have at a time. It gives it back when it ends,
/// however that happens.
pub struct Claim(#[allow(dead_code)] File);
pub fn claim(name: &str) -> Option<Claim> {
    let path = runtime()?.join(format!("omaportal.{name}.lock"));
    let file = File::create(path).ok()?;
    file.try_lock().ok()?;
    Some(Claim(file))
}

/// Where this desktop puts downloads.
pub fn downloads() -> Option<PathBuf> {
    system::downloads()
}
/// Says that they are there now.
pub fn show_saved(files: &[PathBuf]) {
    let Some((first, others)) = files.split_first() else {
        return;
    };
    let name = |name: Option<&OsStr>| name.unwrap_or_default().to_string_lossy().into_owned();
    let mut title = name(first.file_name());
    if !others.is_empty() {
        title += &format!(" and {} more", others.len());
    }
    let folder = name(first.parent().and_then(|folder| folder.file_name()));
    thread::spawn(move || system::tell(&title, &format!("Saved to {folder}")));
}

/// What whoever started this process got to bring its window to the front. It can only pass
/// that on.
pub fn token() -> String {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    String::new()
}
/// SDL knows how.
pub fn activate(_: *mut SDL_Window, _: String) -> Option<()> {
    None
}

/// The next window opens in front of all others. Windows only lets a program do that if it
/// had the last input, and by now that may have been the one which started it.
pub fn take_the_front() {
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    // SAFETY: The pointer moves by zero pixels.
    unsafe { SendInput(&[nothing], size_of::<INPUT>() as i32) };
}

/// Whether the window in front belongs to what started this process.
fn follows_the_front() -> bool {
    let (mut own, mut front) = (PROCESS_BASIC_INFORMATION::default(), 0);
    // SAFETY: Both fill in what they get.
    unsafe {
        let len = size_of_val(&own) as u32;
        let info = (&raw mut own).cast();
        let known = NtQueryInformationProcess(
            GetCurrentProcess(),
            ProcessBasicInformation,
            info,
            len,
            &mut 0,
        );
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front));
        known.is_ok() && own.InheritedFromUniqueProcessId == front as usize
    }
}

static ICON: OnceLock<Vec<u8>> = OnceLock::new();
/// The window comes to the front, and gets the icon of its app.
pub fn arrive(window: *mut SDL_Window, first: bool) {
    if first || follows_the_front() {
        take_the_front();
        unsafe { SDL_RaiseWindow(window) };
    }
    let Some(png) = ICON.get().filter(|png| !png.is_empty()) else {
        return;
    };
    // SAFETY: SDL copies the picture.
    unsafe {
        let file = SDL_IOFromConstMem(png.as_ptr().cast(), png.len());
        let icon = SDL_LoadPNG_IO(file, true);
        if !icon.is_null() {
            SDL_SetWindowIcon(window, icon);
            SDL_DestroySurface(icon);
        }
    }
}

pub fn arguments() -> Vec<OsString> {
    // Until it is known which app a window is for.
    belong_to(system::APP);
    env::args_os().skip(1).collect()
}

/// Names the app that the taskbar shows the windows of this program as.
fn belong_to(app: &str) {
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app)) };
}

/// All windows of an app have the same button.
pub fn introduce(o: &Options, _: Vec<String>) {
    match o.target.identity(&o.machine) {
        Ok(app) if !o.bench => belong_to(&app),
        Ok(_) => {}
        Err(error) => return eprintln!("This window has no app of its own: {error:#}"),
    }
    if let Some(app) = o.target.bundle() {
        let _ = ICON.set(Pins::here().icon(&o.machine, app));
    }
}

/// What this program does here besides mirrors, if it is asked for that.
pub fn chore(args: &[OsString]) -> Option<Result<()>> {
    let (first, rest) = args.split_first()?;
    if first == "--in-the-start-menu" {
        // The installer can't say which windows a shortcut stands for.
        return Some(Pins::here().add_omaportal());
    }
    (first == WAITS).then(|| stay_open(rest))
}
/// Its console was opened for this request. Nobody could read the last words if it went
/// with them.
fn stay_open(request: &[OsString]) -> Result<()> {
    // What it was started with belongs to whoever opened it.
    let console = |name: &str| File::options().read(true).write(true).open(name);
    let status = {
        let _ours_is_the_end = Undaunted::start();
        let mut command = Command::new(env::current_exe()?);
        command.args(request).stdin(console("CONIN$")?);
        command.stdout(console("CONOUT$")?).stderr(console("CONOUT$")?);
        command.status()?
    };
    writeln!(console("CONOUT$")?, "\nPress Enter to close this window.")?;
    BufReader::new(console("CONIN$")?).read_line(&mut String::new())?;
    exit(status.code().unwrap_or(1))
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
        false
    }
    pub fn lend_key(&self, _: SDL_Keycode, _: u16, _: i32) -> bool {
        false
    }
    pub fn lend_button(&self, _: u8) -> bool {
        false
    }
    pub fn lend_wheel(&self, _: i32) {}

    pub fn listen_for_scrolls(&self) {}
    /// SDL knows all about them.
    pub fn scrolls(&self) -> Option<Vec<Scroll>> {
        None
    }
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
