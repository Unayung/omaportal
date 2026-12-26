//! What is different on Linux.
use crate::settings::home;
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "unix.rs"]
mod unix;
pub use unix::*;

/// Since this computer was started, with the time that it was suspended.
pub fn boottime() -> Duration {
    clock(libc::CLOCK_BOOTTIME)
}
/// The same without it.
pub fn awake() -> Duration {
    clock(libc::CLOCK_MONOTONIC)
}

/// The prefix of the installation that this program belongs to: ~/.local, or
/// /usr for a package. None for a build that runs where it was made.
fn installation() -> Option<PathBuf> {
    prefix(&env::current_exe().ok()?)
}
fn prefix(exe: &Path) -> Option<PathBuf> {
    let programs = exe.parent()?;
    let prefix = programs.parent()?.parent()?;
    programs
        .ends_with("lib/omaportal")
        .then(|| prefix.to_owned())
}
pub fn command() -> PathBuf {
    installation()
        .unwrap_or_else(|| home().join(".local"))
        .join("bin/omaportal")
}
pub fn programs() -> PathBuf {
    home().join(".local/lib/omaportal")
}
pub fn resources() -> PathBuf {
    let own = installation().map(|prefix| prefix.join("lib/omaportal"));
    own.unwrap_or_else(programs)
}
/// Only for a desktop whose windows can be opened elsewhere.
pub fn sharing() -> Option<Command> {
    let here = env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && crate::settings::program("omaportal-host").is_file()
        && terminal();
    here.then(|| terminal_with(&["omaportal".into(), "share".into()]))
}

fn xdg_home(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}
pub fn config_home() -> PathBuf {
    xdg_home("XDG_CONFIG_HOME", ".config")
}
pub fn data() -> PathBuf {
    xdg_home("XDG_DATA_HOME", ".local/share")
}
pub fn cache() -> PathBuf {
    xdg_home("XDG_CACHE_HOME", ".cache")
}
pub fn runtime() -> Option<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    runtime.filter(|path| path.is_absolute())
}

/// What its user calls this computer. Most only have the name that others in the
/// network know.
pub fn computer() -> String {
    let given = std::fs::read_to_string("/etc/machine-info").unwrap_or_default();
    let network = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    called(&given, &network)
}
fn called(given: &str, network: &str) -> String {
    let given = given
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_HOSTNAME="))
        .map(|name| name.trim_matches(['"', '\'']))
        .filter(|name| !name.is_empty());
    let short = network.trim().split('.').next();
    given.or(short).unwrap_or_default().to_owned()
}

/// The user at the other end.
pub fn peer(socket: &UnixStream) -> io::Result<libc::uid_t> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = size_of_val(&cred) as libc::socklen_t;
    // SAFETY: the kernel writes at most len bytes to the supplied ucred.
    let rc = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    if rc == 0 && len as usize == size_of_val(&cred) {
        Ok(cred.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A socket that nothing has to wait for, and that no other program inherits.
pub fn socket() -> io::Result<OwnedFd> {
    let kind = libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;
    let fd = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Nothing else has it yet.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Asks for the manager, and tries to reach it until it is there.
const SERVICE: &str = "omaportal-manager.service";

pub fn starts_at_login() -> bool {
    // Where systemd keeps what `systemctl enable` decided.
    config_home()
        .join("systemd/user/graphical-session.target.wants")
        .join(SERVICE)
        .symlink_metadata()
        .is_ok()
}
pub fn start_at_login(on: bool) -> Result<()> {
    let verb = if on { "enable" } else { "disable" };
    let done = Command::new("systemctl")
        .args(["--user", "--quiet", verb, SERVICE])
        .status()
        .context("Starting at login needs systemd")?;
    ensure!(done.success(), "Could not {verb} {SERVICE}");
    Ok(())
}

pub fn end_with_us(command: &mut Command) {
    let parent = std::process::id();
    // SAFETY: only async-signal-safe syscalls after fork.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                || libc::getppid() != parent as i32
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub fn start_manager<T>(reach: impl Fn() -> Result<T>) -> Result<T> {
    ensure!(installation().is_some(), "Manager is not installed");
    let start = Instant::now();
    let mut ctl = Command::new("systemctl")
        .args(["--user", "start", "--no-block", SERVICE])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut done = false;
    while start.elapsed() < Duration::from_millis(500) {
        if !done && let Ok(Some(exit)) = ctl.try_wait() {
            ensure!(exit.success(), "Cannot start manager");
            done = true;
        }
        if done && let Ok(reached) = reach() {
            return Ok(reached);
        }
        thread::sleep(Duration::from_millis(10));
    }
    if !done {
        let _ = ctl.kill();
        let _ = ctl.wait();
    }
    bail!("Manager startup timed out")
}

pub fn tell(title: &str, text: &str) -> bool {
    Command::new("timeout")
        .args(["-k", "1", "2", "notify-send", "--", title, text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

const TERMINAL: &str = "xdg-terminal-exec";

pub fn terminal() -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(TERMINAL).is_file()))
}

// Keeps the terminal open until the user has read the outcome.
const RUN: &str =
    r#"PATH="$HOME/.local/bin:$PATH"; "$@"; echo; read -rp "Press Enter to close this window. " _"#;

// Waits for the answer in a process of its own. Without buttons, it only tells.
const OFFER: &str = r#"run=$1 title=$2 body=$3 button=$4; shift 4
if answer=$(notify-send --app-name=Omaportal --action="run=$button" --wait -- "$title" "$body" 2>/dev/null); then
    [[ $answer != run ]] || exec "$TERMINAL_EXEC" bash -c "$run" bash "$@"
else
    notify-send --app-name=Omaportal -- "$title" "$body Run: $*"
fi"#;

fn detached(program: &str, args: &[&str], command: &[String]) -> Command {
    let mut detached = Command::new(program);
    detached
        .args(args)
        .args(command)
        .env("TERMINAL_EXEC", TERMINAL);
    detached
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detached
}

fn terminal_with(command: &[String]) -> Command {
    detached(TERMINAL, &["bash", "-c", RUN, "bash"], command)
}
pub fn in_terminal(command: &[String]) -> bool {
    terminal_with(command).spawn().is_ok()
}

pub fn offer(title: &str, body: &str, button: &str, command: &[String]) -> bool {
    let args = ["-c", OFFER, "bash", RUN, title, body, button];
    detached("bash", &args, command).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_has_a_name() {
        assert_eq!(called("", "desk.example.org\n"), "desk");
        let given = "ICON_NAME=computer\nPRETTY_HOSTNAME=\"Sam's desk\"\n";
        assert_eq!(called(given, "desk\n"), "Sam's desk");
        assert_eq!(called("PRETTY_HOSTNAME=\n", "desk\n"), "desk");
        assert!(!computer().is_empty());
    }

    #[test]
    fn programs_know_their_installation() {
        for (exe, expected) in [
            (
                "/data/sam/.local/lib/omaportal/omaportal",
                Some("/data/sam/.local"),
            ),
            ("/usr/lib/omaportal/omaportal-launcher", Some("/usr")),
            // Replaced by an update while it runs.
            ("/usr/lib/omaportal/omaportal (deleted)", Some("/usr")),
            ("/src/omaportal/target/release/omaportal", None),
            ("/omaportal", None),
        ] {
            assert_eq!(
                prefix(Path::new(exe)).as_deref(),
                expected.map(Path::new),
                "{exe}"
            );
        }
    }
}
