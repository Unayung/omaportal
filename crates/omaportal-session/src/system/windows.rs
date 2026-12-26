//! What is different on Windows.
use crate::pins::{Com, marked};
use anyhow::{Result, bail};
use omaportal_proto::local::Stream;
use std::{
    borrow::Cow,
    env, fs,
    io::{self, BufReader, pipe, stdout},
    net::Shutdown,
    os::windows::{io::AsHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, exit},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use tempfile::TempDir;
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::{
        System::{
            Console::{
                ATTACH_PARENT_PROCESS, AttachConsole, CTRL_C_EVENT, GetConsoleWindow,
                SetConsoleCtrlHandler,
            },
            Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
            SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW},
            Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW},
            WindowsProgramming::{QueryInterruptTimePrecise, QueryUnbiasedInterruptTimePrecise},
        },
        UI::Shell::{
            FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DEFAULT,
            SHGetKnownFolderPath,
        },
    },
    core::{BOOL, GUID, HSTRING, PWSTR, w},
};

/// How Windows tells this app from others.
pub const APP: &str = "io.github.unayung.omaportal";

/// Windows counts tenths of a microsecond.
fn clock(time: u64) -> Duration {
    Duration::from_nanos(100 * time)
}
/// Since this computer was started, with the time that it was suspended.
pub fn boottime() -> Duration {
    clock(unsafe { QueryInterruptTimePrecise() })
}
/// The same without it.
pub fn awake() -> Duration {
    clock(unsafe { QueryUnbiasedInterruptTimePrecise() })
}

/// A folder that has another place on some computers.
pub(crate) fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: The path belongs to us, and goes when it was copied.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let copy = path.to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(path.0.cast()));
        copy.ok().map(PathBuf::from)
    }
}

/// All of an installation is in one folder.
pub fn programs() -> PathBuf {
    let own = env::current_exe().ok();
    let own = own.and_then(|exe| exe.parent().map(Path::to_owned));
    own.unwrap_or_else(|| cache().join("Programs/Omaportal"))
}
/// The one that opens no console.
pub fn command() -> PathBuf {
    let viewer = programs().join("omaportal-viewer.exe");
    if viewer.is_file() {
        return viewer;
    }
    programs().join("omaportal.exe")
}
pub fn resources() -> PathBuf {
    programs()
}
/// Opens a console that says how others get to the windows of this one.
pub fn sharing() -> Option<Command> {
    let there = programs().join("omaportal-host.exe").is_file();
    there.then(|| terminal_with(&["share".into()]))
}

pub fn config_home() -> PathBuf {
    known_folder(&FOLDERID_RoamingAppData).unwrap_or_else(env::temp_dir)
}
pub fn data() -> PathBuf {
    config_home()
}
/// This one stays on this computer.
pub fn cache() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData).unwrap_or_else(env::temp_dir)
}
pub fn downloads() -> Option<PathBuf> {
    known_folder(&FOLDERID_Downloads)
}
pub fn runtime() -> Option<PathBuf> {
    // Tests have one of their own.
    let given = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let given = given.filter(|path| path.is_absolute());
    Some(given.unwrap_or_else(env::temp_dir))
}

pub fn computer() -> String {
    let (mut name, mut len) = ([0; 256], 256);
    // SAFETY: It writes at most that much.
    let known = unsafe {
        let name = Some(PWSTR(name.as_mut_ptr()));
        GetComputerNameExW(ComputerNamePhysicalDnsHostname, name, &mut len)
    };
    match known {
        Ok(()) => String::from_utf16_lossy(&name[..len as usize]),
        Err(_) => env::var("COMPUTERNAME").unwrap_or_default(),
    }
}

/// Opens a file that somebody picked. A link isn't one.
pub fn open_itself(path: &Path) -> io::Result<fs::File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("Only regular files can be transferred"));
    }
    fs::File::open(path)
}

/// Opens a file, and makes it if it isn't there. Only this user can look into the folders
/// that it is in.
pub fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut file = fs::File::options();
    file.read(true).write(true).create(true).truncate(false);
    file.open(path)
}
/// Makes a folder. Only this user can look into those that it is in.
pub fn private_folder(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}
/// One that ends with what it is for.
pub fn private_tempdir(name: &str, within: &Path) -> io::Result<TempDir> {
    tempfile::Builder::new().prefix(name).tempdir_in(within)
}
/// What locks a folder. Nobody can do that with the folder itself.
pub fn lock_of(folder: &Path) -> io::Result<fs::File> {
    private_file(&folder.join("lock"))
}
/// What installs the version in this folder.
pub fn installer(folder: &Path) -> Command {
    let mut run = Command::new("powershell.exe");
    run.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
    run.arg(folder.join("install.ps1"));
    run
}
pub fn writable(folder: &Path) -> bool {
    tempfile::tempfile_in(folder).is_ok()
}

pub fn file_name(name: &str) -> Cow<'_, str> {
    let unfit = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let within = |names: &[&str], name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
    // Ports have a number.
    let port = stem.strip_suffix(|c: char| c.is_ascii_digit() || "¹²³".contains(c));
    let taken = within(&["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"], stem)
        || port.is_some_and(|port| within(&["COM", "LPT"], port));
    if !taken && !name.contains(unfit) && !name.ends_with(['.', ' ']) {
        return name.into();
    }
    let mut fit = name.replace(unfit, "_");
    while fit.ends_with(['.', ' ']) {
        fit.pop();
    }
    if taken || fit.is_empty() {
        fit.insert(0, '_');
    }
    fit.into()
}

/// This ssh always does, and the one of Windows 10 doesn't know the word.
pub const STAYS: &[&str] = &[];

/// Whether several of them can go through the connection of one.
pub const SHARES: bool = false;

/// For a program that says everything through its pipes. Without a console, it would open
/// one.
pub fn unseen(command: &mut Command) {
    // SAFETY: It only looks.
    if unsafe { GetConsoleWindow() }.is_invalid() {
        command.creation_flags(CREATE_NO_WINDOW.0);
    }
}

/// Gives a program one end of a line, as both its input and its output. Programs only
/// take pipes for that here.
pub fn attach(command: &mut Command, end: Stream) -> io::Result<()> {
    const ROOM: usize = 1 << 16;
    let ((input, mut to), (from, output)) = (pipe()?, pipe()?);
    command.stdin(input).stdout(output);
    let mut back = end.try_clone()?;
    thread::spawn(move || {
        let mut end = BufReader::with_capacity(ROOM, end);
        if io::copy(&mut end, &mut to).is_err() {
            // The program is gone. Its last words only arrive if somebody still listens.
            let _ = io::copy(&mut end, &mut io::sink());
        }
    });
    thread::spawn(move || {
        let _ = io::copy(&mut BufReader::with_capacity(ROOM, from), &mut back);
        back.shutdown(Shutdown::Write)
    });
    Ok(())
}
/// The other direction of a program's own input.
pub fn back() -> io::Result<fs::File> {
    let output = stdout().as_handle().try_clone_to_owned();
    output.map(fs::File::from)
}

/// A program with a window has no console. This finds the one that it was started from.
pub fn speak() {
    // SAFETY: Without one, everything stays as it is.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Goes on as another program, which nothing can do here. So this one waits for it. Only
/// returns if it doesn't start.
pub fn go_on_as(mut command: Command) -> io::Error {
    match command.status() {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(error) => error,
    }
}

static STOPPED: AtomicBool = AtomicBool::new(false);
extern "system" fn stop(event: u32) -> BOOL {
    let ours = event == CTRL_C_EVENT;
    STOPPED.fetch_or(ours, Ordering::Relaxed);
    ours.into()
}
/// Ctrl+C doesn't end this program for as long as this exists.
pub struct Undaunted(());
impl Undaunted {
    pub fn start() -> Self {
        STOPPED.store(false, Ordering::Relaxed);
        // SAFETY: The handler only sets a flag.
        let _ = unsafe { SetConsoleCtrlHandler(Some(stop), true) };
        Self(())
    }
    pub fn stopped(&self) -> bool {
        STOPPED.load(Ordering::Relaxed)
    }
}
impl Drop for Undaunted {
    fn drop(&mut self) {
        // SAFETY: As it was.
        let _ = unsafe { SetConsoleCtrlHandler(Some(stop), false) };
    }
}

/// They all listen to their standard input, which ends when this program does.
pub fn end_with_us(_: &mut Command) {}

pub fn start_manager<T>(_: impl Fn() -> Result<T>) -> Result<T> {
    bail!("There is no manager on Windows yet")
}
pub fn starts_at_login() -> bool {
    false
}
pub fn start_at_login(_: bool) -> Result<()> {
    bail!("There is no manager on Windows yet")
}

/// Every Windows has one.
pub fn terminal() -> bool {
    true
}
/// What a program does in a window that would close when it ends.
pub const WAITS: &str = "--in-a-terminal";
pub fn in_terminal(command: &[String]) -> bool {
    command
        .split_first()
        .is_some_and(|(_, args)| terminal_with(args).spawn().is_ok())
}
fn terminal_with(args: &[String]) -> Command {
    let mut terminal = Command::new(programs().join("omaportal.exe"));
    terminal
        .arg(WAITS)
        .args(args)
        .creation_flags(CREATE_NEW_CONSOLE.0);
    terminal
}

/// Tests don't bother whoever runs them.
fn quiet() -> bool {
    cfg!(test) || env::var_os("OMAPORTAL_QUIET").is_some()
}

/// What notifications say about where they come from.
fn register() -> windows::core::Result<()> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{APP}"));
    let icon = programs().join("omaportal.png");
    for (name, value) in [
        (w!("DisplayName"), "Omaportal"),
        (w!("IconUri"), &icon.to_string_lossy()),
    ] {
        let value = HSTRING::from(value);
        let bytes = 2 * (value.len() as u32 + 1);
        // SAFETY: A text ends with a zero, which counts.
        unsafe {
            let value = Some(value.as_ptr().cast());
            RegSetKeyValueW(HKEY_CURRENT_USER, &key, name, REG_SZ.0, value, bytes).ok()?;
        }
    }
    Ok(())
}

/// Buttons only work for as long as COM goes on where the notification was made. So that is
/// a thread that leaves this to the one which `Com` keeps.
fn notify(title: &str, text: &str, button: Option<(&str, Vec<String>)>) -> bool {
    Com::keep();
    let shown = thread::scope(|scope| scope.spawn(|| show(title, text, button)).join());
    shown.is_ok_and(|shown| shown.is_ok())
}
fn show(title: &str, text: &str, button: Option<(&str, Vec<String>)>) -> windows::core::Result<()> {
    register()?;
    let action = button.as_ref().map(|(label, _)| {
        let label = marked(label);
        format!(r#"<actions><action content="{label}" arguments="run"/></actions>"#)
    });
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{}</toast>"#,
        marked(title),
        marked(text),
        action.unwrap_or_default(),
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    if let Some((_, command)) = button {
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            in_terminal(&command);
            Ok(())
        }))?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?.Show(&toast)?;
    // Its button only works for as long as somebody has it.
    std::mem::forget(toast);
    Ok(())
}

/// The message stays when this process ends.
pub fn tell(title: &str, text: &str) -> bool {
    !quiet() && notify(title, text, None)
}

pub fn offer(title: &str, body: &str, button: &str, command: &[String]) -> bool {
    !quiet() && notify(title, body, Some((button, command.to_vec())))
}

/// Runs the second script, for tests. The other one says the same to every other system.
pub fn shell(_: &str, script: &str) -> Command {
    let mut command = Command::new("powershell");
    command.args(["-NoProfile", "-Command", script]);
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn this_computer_has_a_name_and_its_folders() {
        assert!(!computer().is_empty());
        for folder in [config_home(), cache(), runtime().unwrap()] {
            assert!(folder.is_dir(), "{folder:?}");
        }
        assert_ne!(config_home(), cache());
    }

    #[test]
    fn clocks_go_on() {
        let before = (boottime(), awake());
        thread::sleep(Duration::from_millis(60));
        let passed = (boottime() - before.0, awake() - before.1);
        for time in [passed.0, passed.1] {
            assert!((50..5000).contains(&time.as_millis()), "{time:?}");
        }
        let awake = awake();
        assert!(boottime() >= awake);
    }

    #[test]
    fn a_program_has_an_end_of_a_line() -> Result<()> {
        let (mut here, there) = omaportal_proto::local::pair()?;
        // It says every line that has an a in it.
        let mut command = Command::new("findstr");
        attach(command.arg("a"), there)?;
        let mut child = command.spawn()?;
        // Otherwise, this one would still have the other end.
        drop(command);
        here.write_all(b"one\r\nany\r\n")?;
        here.shutdown(Shutdown::Write)?;
        let mut said = String::new();
        here.read_to_string(&mut said)?;
        assert_eq!(said, "any\r\n");
        assert!(child.wait()?.success());
        Ok(())
    }

    #[test]
    fn last_words_arrive_although_nobody_takes_ours() -> Result<()> {
        let (mut here, there) = omaportal_proto::local::pair()?;
        let mut command = Command::new("cmd");
        attach(command.args(["/c", "echo last words"]), there)?;
        let mut child = command.spawn()?;
        drop(command);
        assert!(child.wait()?.success());
        for _ in 0..20 {
            here.write_all(b"Is somebody there?")?;
            thread::sleep(Duration::from_millis(5));
        }
        here.shutdown(Shutdown::Write)?;
        let mut said = String::new();
        here.read_to_string(&mut said)?;
        assert_eq!(said, "last words\r\n");
        Ok(())
    }

    #[test]
    fn files_of_other_systems_get_a_name() {
        for (name, here) in [
            ("a b#界.txt", "a b#界.txt"),
            ("why? \"because\".txt", "why_ _because_.txt"),
            ("the end...", "the end"),
            ("nul", "_nul"),
            ("COM1.txt", "_COM1.txt"),
            ("lpt².txt", "_lpt².txt"),
            ("conin$", "_conin$"),
            ("company.txt", "company.txt"),
            ("co界", "co界"),
            ("...", "_"),
        ] {
            assert_eq!(file_name(name), here);
        }
    }
}
