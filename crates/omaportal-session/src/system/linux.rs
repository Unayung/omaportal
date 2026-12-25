//! What is different on Linux.
use crate::settings::{home, installation};
use anyhow::{Result, bail, ensure};
use std::{
    env, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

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
pub fn start_manager<T>(reach: impl Fn() -> Result<T>) -> Result<T> {
    ensure!(installation().is_some(), "Manager is not installed");
    let start = Instant::now();
    let mut ctl = Command::new("systemctl")
        .args(["--user", "start", "--no-block", "omaportal-manager.service"])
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

fn detached(program: &str, args: &[&str], command: &[String]) -> bool {
    Command::new(program)
        .args(args)
        .args(command)
        .env("TERMINAL_EXEC", TERMINAL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn in_terminal(command: &[String]) -> bool {
    detached(TERMINAL, &["bash", "-c", RUN, "bash"], command)
}

pub fn offer(title: &str, body: &str, button: &str, command: &[String]) -> bool {
    let args = ["-c", OFFER, "bash", RUN, title, body, button];
    detached("bash", &args, command)
}
