//! What Linux and macOS have in common.
use omaportal_proto::local::Stream;
use std::{
    borrow::Cow,
    ffi::CString,
    fs,
    io::{self, stdin},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
            process::CommandExt,
        },
    },
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tempfile::TempDir;

pub(super) fn clock(clock: libc::clockid_t) -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(unsafe { libc::clock_gettime(clock, &mut t) }, 0);
    Duration::new(t.tv_sec as _, t.tv_nsec as _)
}

/// Opens a file that somebody picked. A link isn't one, and a pipe would never end.
pub fn open_itself(path: &Path) -> io::Result<fs::File> {
    fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// Opens a file that only this user can read and write, and makes it if it isn't there.
pub fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut file = fs::File::options();
    file.read(true).write(true).create(true).truncate(false);
    file.mode(0o600).open(path)
}
/// Makes a folder that only this user can look into.
pub fn private_folder(path: &Path) -> io::Result<()> {
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true).mode(0o700).create(path)
}
/// One that ends with what it is for.
pub fn private_tempdir(name: &str, within: &Path) -> io::Result<TempDir> {
    let folder = tempfile::Builder::new().prefix(name).tempdir_in(within)?;
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700))?;
    Ok(folder)
}
/// What locks a folder.
pub fn lock_of(folder: &Path) -> io::Result<fs::File> {
    fs::File::open(folder)
}
/// What installs the version in this folder.
pub fn installer(folder: &Path) -> Command {
    let mut run = Command::new("/bin/sh");
    // What it says is one story.
    run.args(["-c", r#"exec "$0" >&2"#]);
    run.arg(folder.join("install-linux"));
    run
}
pub fn writable(folder: &Path) -> bool {
    let path = CString::new(folder.as_os_str().as_bytes());
    // SAFETY: The path is a string that outlives the call.
    path.is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

pub fn file_name(name: &str) -> Cow<'_, str> {
    name.into()
}

/// What ssh has to be told so that it stays until its connection ends.
pub const STAYS: &[&str] = &["-oForkAfterAuthentication=no"];

/// Whether several of them can go through the connection of one.
pub const SHARES: bool = true;

/// For a program that says everything through its pipes.
pub fn unseen(_: &mut Command) {}

/// Gives a program one end of a line, as both its input and its output.
pub fn attach(command: &mut Command, end: Stream) -> io::Result<()> {
    command
        .stdin(Stdio::from(OwnedFd::from(end.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(end)));
    Ok(())
}
/// The other direction of a program's own input, if that is such a line.
pub fn back() -> io::Result<fs::File> {
    stdin().as_fd().try_clone_to_owned().map(fs::File::from)
}

/// Whatever this program prints arrives already.
pub fn speak() {}

/// Goes on as another program. Only returns if that doesn't work.
pub fn go_on_as(mut command: Command) -> io::Error {
    command.exec()
}

static STOPPED: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: libc::c_int) {
    STOPPED.store(true, Ordering::Relaxed);
}
/// Ctrl+C doesn't end this program for as long as this exists.
pub struct Undaunted(libc::sighandler_t);
impl Undaunted {
    pub fn start() -> Self {
        STOPPED.store(false, Ordering::Relaxed);
        let handler: extern "C" fn(libc::c_int) = stop;
        // SAFETY: The handler only sets a flag.
        Self(unsafe { libc::signal(libc::SIGINT, handler as libc::sighandler_t) })
    }
    pub fn stopped(&self) -> bool {
        STOPPED.load(Ordering::Relaxed)
    }
}
impl Drop for Undaunted {
    fn drop(&mut self) {
        // SAFETY: As it was.
        unsafe { libc::signal(libc::SIGINT, self.0) };
    }
}

/// Runs the first script, for tests. The other one says the same to Windows.
pub fn shell(script: &str, _: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}
