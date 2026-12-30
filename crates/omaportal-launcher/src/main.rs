//! The window that opens what is on other computers.
#![cfg_attr(not(test), windows_subsystem = "windows")]
mod computers;
mod field;
mod palette;
mod preferences;
mod remote;
mod rows;
mod ui;

use omaportal_session::{
    connection, hyprland,
    look::Look,
    pins::{Changes, Pins},
    settings,
    system::{go_on_as, speak},
    trouble, versions,
};

use gpui::{prelude::*, *};
use palette::{Palette, State};
use settings::{Machines, System};
use std::{
    cell::Cell,
    env, panic,
    process::Command,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

// An app request may open a window. A host CHOOSE reply can only filter a picker.
#[derive(Debug, PartialEq, Eq)]
enum Start {
    Home,
    Windows,
    Open(String),
    Choose(String),
    Computers,
}

struct LaunchArgs {
    start: Start,
    id: String,
    scoped: bool,
}

const ADD_HELP: &str =
    "Save a trusted SSH destination with omaportal launcher --add-machine HOST [windows].";

impl LaunchArgs {
    fn parse(saved: &Machines, args: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let (selector, rest) = settings::machine_args(args)?;
        let start = match rest.as_slice() {
            [] => Start::Home,
            [a] if a == "--windows" => Start::Windows,
            [a] if a == "--machines" => Start::Computers,
            [mode, b] if mode == "--choose" && settings::valid(b) => Start::Choose(b.clone()),
            [b] if settings::valid(b) => Start::Open(b.clone()),
            _ => anyhow::bail!("Invalid launcher arguments. See omaportal launcher --help."),
        };
        let id = if saved.machines.is_empty() && selector.is_none() {
            String::new()
        } else {
            saved.resolve(selector.as_deref())?.id.clone()
        };
        Ok(Self {
            start,
            id,
            scoped: selector.is_some(),
        })
    }

    fn sdl_args(&self, saved: &Machines) -> anyhow::Result<Vec<String>> {
        let machine = saved
            .by_id(&self.id)
            .ok_or_else(|| anyhow::anyhow!("There is no saved computer yet. {ADD_HELP}"))?;
        let args = match &self.start {
            Start::Computers => anyhow::bail!("The list of computers requires GPUI. {ADD_HELP}"),
            Start::Open(b) => vec!["remote".into(), b.clone()],
            Start::Choose(b) => vec!["pick".into(), "--choose".into(), b.clone()],
            Start::Home | Start::Windows => vec!["pick".into()],
        };
        Ok(machine.launch_args(args))
    }
}

// GPUI panics on some Wayland/Vulkan initialization failures. Only the
// first window creation may fall back. Queue no queries or launches until
// the first draw succeeds, then restore ordinary panic reporting.
fn run_palette(
    saved: Machines,
    args: LaunchArgs,
    #[cfg(target_os = "linux")] calls: Option<single::Calls>,
) -> bool {
    static READY: AtomicBool = AtomicBool::new(false);
    // Whoever wonders why it looks different can read the reason.
    panic::set_hook(Box::new(|reason| eprintln!("GPUI failed: {reason}")));
    let result = panic::catch_unwind(move || {
        let look = Look::load();
        gpui_platform::application().run(move |cx| {
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            ui::stay_out_of_the_dock();
            cx.spawn(async move |cx| {
                let (window, layered) = open(saved, args, look, cx).await;
                READY.store(true, Ordering::Release);
                drop(panic::take_hook());
                window
                    .update(cx, |view, _, cx| view.refresh(cx))
                    .expect("launcher closed");
                cx.update(|cx| cx.activate(true));
                #[cfg(target_os = "linux")]
                if let Some(calls) = calls {
                    while let Ok(call) = calls.recv().await {
                        if layered && single::agree(call) {
                            cx.update(|cx| cx.quit());
                        }
                    }
                }
                #[cfg(not(target_os = "linux"))]
                let _ = layered;
            })
            .detach();
        });
    });
    if !READY.load(Ordering::Acquire) {
        drop(panic::take_hook());
        return false;
    }
    if let Err(panic) = result {
        panic::resume_unwind(panic);
    }
    true
}

/// Opens the launcher above everything where the desktop has layers for that, and
/// otherwise as a window. Also says which of the two it is.
async fn open(
    saved: Machines,
    args: LaunchArgs,
    look: Look,
    cx: &mut AsyncApp,
) -> (WindowHandle<Palette>, bool) {
    // GPUI only builds what is in a window once that is there.
    let parts = Rc::new(Cell::new(Some((saved, args, look.clone()))));
    let content = |layered| {
        let parts = parts.clone();
        move |window: &mut Window, cx: &mut App| {
            let (saved, args, look) = parts.take().expect("the launcher opened twice");
            cx.new(|cx| {
                let view = Palette::new(saved, args, look, layered, window, cx);
                window.focus(&view.focus, cx);
                view
            })
        }
    };
    #[cfg(target_os = "linux")]
    {
        let overlay = cx.update(|cx| cx.open_window(ui::overlay(cx), content(true)));
        match overlay.await {
            Ok(window) => return (window, true),
            Err(error) => eprintln!("The launcher opens as a window: {error}"),
        }
    }
    let window = cx.update(|cx| {
        let size = ui::size(&look, cx);
        let floating = Some((size.width.into(), size.height.into()));
        hyprland::float("omaportal-palette", ui::CLASS, floating);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(ui::middle(size, cx))),
            app_id: Some("omaportal-launcher".into()),
            titlebar: None,
            is_resizable: false,
            kind: ui::KIND,
            window_background: ui::backdrop(&look),
            ..Default::default()
        };
        cx.open_window(options, content(false))
    });
    let window = window.await.expect("GPUI could not open a window");
    (window, false)
}

/// The launcher covers everything, so that there is only one. The same shortcut
/// closes it again.
#[cfg(target_os = "linux")]
mod single {
    use std::{
        fs,
        io::{Read, Write},
        os::unix::{
            fs::DirBuilderExt,
            net::{UnixListener, UnixStream},
        },
        path::Path,
        thread,
        time::Duration,
    };

    pub type Calls = async_channel::Receiver<UnixStream>;

    /// It may still be starting itself.
    const PATIENCE: Duration = Duration::from_secs(2);

    /// Asks the launcher that is open to close. Says whether it does.
    pub fn close(path: &Path) -> bool {
        let Ok(mut line) = UnixStream::connect(path) else {
            return false;
        };
        let _ = line.set_read_timeout(Some(PATIENCE));
        let agreed = line.read_exact(&mut [0]).is_ok();
        // Then it hangs up as it ends.
        agreed && line.read(&mut [0]).is_ok()
    }

    /// Hears from launchers that are started later.
    pub fn listen(path: &Path) -> Option<Calls> {
        let folder = path.parent()?;
        let _ = fs::DirBuilder::new().mode(0o700).create(folder);
        // Left behind by an earlier one.
        let _ = fs::remove_file(path);
        let listener = UnixListener::bind(path).ok()?;
        let (tell, calls) = async_channel::unbounded();
        thread::spawn(move || {
            for call in listener.incoming().flatten() {
                if tell.send_blocking(call).is_err() {
                    break;
                }
            }
        });
        Some(calls)
    }

    /// Keeps the line until this program ends, for the other one to notice.
    pub fn agree(mut call: UnixStream) -> bool {
        let told = call.write_all(b"y").is_ok();
        std::mem::forget(call);
        told
    }
}

/// The graphics of Try Omarchy draw nothing of GPUI's, without any error. The launcher
/// would cover the screen unseen, and keep every key. Mesa can draw it on the processor.
/// Whatever the launcher starts still gets the graphics chip.
#[cfg(target_os = "linux")]
mod drawing {
    use std::{env, ffi::OsStr, path::Path, process::Command, sync::OnceLock};

    const SOFTWARE: &str = "LIBGL_ALWAYS_SOFTWARE";
    static OURS: OnceLock<()> = OnceLock::new();

    /// Vulkan doesn't read this, so a virtual machine that has it goes on using that.
    fn needs_software(guest: &Path, chosen: Option<&OsStr>) -> bool {
        chosen.is_none() && guest.is_dir()
    }

    /// Only before there are other threads.
    pub fn prepare() {
        let guest = Path::new("/usr/lib/try-omarchy");
        if needs_software(guest, env::var_os(SOFTWARE).as_deref()) {
            // SAFETY: main() calls this first, while nothing else can read the environment.
            unsafe { env::set_var(SOFTWARE, "1") };
            let _ = OURS.set(());
        }
    }

    /// What the user has chosen stays.
    pub fn only_here(command: &mut Command) -> &mut Command {
        match OURS.get() {
            Some(()) => command.env_remove(SOFTWARE),
            None => command,
        }
    }

    #[test]
    fn only_try_omarchy_needs_software_unless_somebody_chose() -> anyhow::Result<()> {
        let guest = tempfile::tempdir()?;
        assert!(needs_software(guest.path(), None));
        for chosen in ["0", "1", ""] {
            assert!(!needs_software(guest.path(), Some(OsStr::new(chosen))));
        }
        assert!(!needs_software(&guest.path().join("missing"), None));
        Ok(())
    }

    #[test]
    fn what_it_starts_gets_the_graphics_chip() {
        let removed =
            |command: &Command| command.get_envs().any(|e| e == (SOFTWARE.as_ref(), None));
        let mut command = Command::new("omaportal");
        assert!(!removed(only_here(&mut command)));
        OURS.set(()).unwrap();
        assert!(removed(only_here(&mut command)));
    }
}
#[cfg(not(target_os = "linux"))]
mod drawing {
    pub fn prepare() {}
    pub fn only_here(command: &mut std::process::Command) -> &mut std::process::Command {
        command
    }
}

const GPUI_NEEDS: &str = if cfg!(target_os = "macos") {
    "It needs a Mac with Metal, and somebody who is logged in. OMAPORTAL_LAUNCHER=sdl does without it."
} else if cfg!(windows) {
    "It needs Direct3D 11, and somebody who is logged in. OMAPORTAL_LAUNCHER=sdl does without it."
} else {
    "Check WAYLAND_DISPLAY and the graphics driver or set OMAPORTAL_LAUNCHER=sdl."
};

/// Whether GPUI can open a window, too. It needs a display with a name. SDL also
/// finds the default one of a session that only sets XDG_SESSION_TYPE.
fn has_display() -> anyhow::Result<bool> {
    if cfg!(not(target_os = "linux")) {
        return Ok(true);
    }
    let named = env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty());
    anyhow::ensure!(
        named || env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland"),
        "Run omaportal launcher in a Wayland session. {ADD_HELP}"
    );
    Ok(named)
}

fn main() -> anyhow::Result<()> {
    drawing::prepare();
    speak();
    settings::move_in();
    let mut args = env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("--help" | "-h") => {
            println!("omaportal launcher [--machine HOST] [--windows | --machines | BUNDLE | --choose BUNDLE]
{ADD_HELP}
OMAPORTAL_LAUNCHER=auto|gpui|sdl selects this window or the simple SDL window picker.");
            return Ok(());
        }
        Some("--pin-desktop") => {
            let (selector, rest) = settings::machine_args(args.skip(1))?;
            anyhow::ensure!(rest.is_empty(), "Expected --pin-desktop [--machine HOST]");
            let saved = Machines::load()?;
            let m = saved.resolve(selector.as_deref())?;
            return Pins::here().pin_desktop(m);
        }
        Some("--add-machine") => {
            let system = |word: Option<String>| match word.as_deref() {
                None => Some(System::Unix),
                Some("windows") => Some(System::Windows),
                Some(_) => None,
            };
            let (host, system) = (args.nth(1), system(args.next()));
            let (Some(host), Some(system), None) = (host, system, args.next()) else {
                anyhow::bail!("{ADD_HELP}");
            };
            return computers::add_machine(host, system);
        }
        Some(what @ ("--remove-machine" | "--default-machine")) => {
            let change = match what {
                "--remove-machine" => computers::remove_machine,
                _ => computers::make_default,
            };
            let (Some(host), None) = (args.nth(1), args.next()) else {
                anyhow::bail!("Expected the name of a saved computer");
            };
            return change(&host);
        }
        _ => {}
    }

    let backend = env::var_os("OMAPORTAL_LAUNCHER").unwrap_or_default();
    anyhow::ensure!(
        matches!(backend.to_str(), Some("" | "auto" | "gpui" | "sdl")),
        "Expected OMAPORTAL_LAUNCHER=auto, gpui or sdl"
    );
    let saved = Machines::load()?;
    let request = LaunchArgs::parse(&saved, args)?;
    if let Err(error) = Pins::here().sync(&saved, Changes::default()) {
        eprintln!("Cannot update pinned apps: {error}");
    }
    let named = has_display()?;
    let fallback = request.sdl_args(&saved);
    if backend != "sdl" && named {
        #[cfg(target_os = "linux")]
        let calls = {
            let path = settings::runtime().map(|dir| dir.join("omaportal/launcher"));
            // Whoever asks for something else gets that instead.
            let plain = request.start == Start::Home && !request.scoped;
            if path.as_deref().is_some_and(single::close) && plain {
                return Ok(());
            }
            path.as_deref().and_then(single::listen)
        };
        #[cfg(target_os = "linux")]
        let opened = run_palette(saved, request, calls);
        #[cfg(not(target_os = "linux"))]
        let opened = run_palette(saved, request);
        if opened {
            return Ok(());
        }
    }
    anyhow::ensure!(backend != "gpui", "GPUI could not start. {GPUI_NEEDS}");
    let args = fallback?;
    if backend != "sdl" {
        eprintln!("GPUI unavailable. Switching to SDL.");
    }
    let mut viewer = Command::new(settings::program("omaportal"));
    if !named {
        viewer.env_remove("WAYLAND_DISPLAY");
    }
    drawing::only_here(viewer.args(args));
    let error = go_on_as(viewer);
    anyhow::bail!("Could not start the Omaportal viewer: {error}")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::single;

    #[test]
    fn a_second_launch_closes_the_first_one_only_if_that_agrees() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("omaportal/launcher");
        assert!(!single::close(&path));
        let calls = single::listen(&path).unwrap();
        // A window may be behind others. It stays, and a second one opens.
        let refuses = calls.clone();
        std::thread::spawn(move || drop(refuses.recv_blocking()));
        assert!(!single::close(&path));
        std::thread::spawn(move || {
            use std::io::Write;
            calls.recv_blocking().unwrap().write_all(b"y").unwrap();
        });
        assert!(single::close(&path));
        Ok(())
    }
}
