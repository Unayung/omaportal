//! What is different on macOS.
use crate::settings::{command as omaportal, home};
use anyhow::{Result, bail};
use std::{
    env, fs, io,
    io::Write,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStringExt, fs::PermissionsExt, net::UnixStream},
    },
    path::PathBuf,
    process::{Command, Stdio},
};

pub fn config_home() -> PathBuf {
    home().join("Library/Application Support")
}
pub fn data() -> PathBuf {
    config_home()
}
pub fn cache() -> PathBuf {
    home().join("Library/Caches")
}
pub fn runtime() -> Option<PathBuf> {
    // Tests have one of their own.
    let given = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    given.filter(|path| path.is_absolute()).or_else(|| {
        // TMPDIR would be it, but not every way to start a program sets that.
        let mut path = vec![0; 1024];
        // SAFETY: It writes at most that many bytes.
        let len = unsafe {
            let name = libc::_CS_DARWIN_USER_TEMP_DIR;
            libc::confstr(name, path.as_mut_ptr().cast(), path.len())
        };
        path.truncate(len.checked_sub(1)?);
        // The way there leads through a link.
        fs::canonicalize(std::ffi::OsString::from_vec(path)).ok()
    })
}

/// The user at the other end.
pub fn peer(socket: &UnixStream) -> io::Result<libc::uid_t> {
    let (mut user, mut group) = (0, 0);
    // SAFETY: Both outlive the call.
    match unsafe { libc::getpeereid(socket.as_raw_fd(), &mut user, &mut group) } {
        0 => Ok(user),
        _ => Err(io::Error::last_os_error()),
    }
}

/// A socket that nothing has to wait for, and that no other program inherits.
pub fn socket() -> io::Result<OwnedFd> {
    // SAFETY: Nothing else has the descriptor yet.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = OwnedFd::from_raw_fd(fd);
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            || libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(socket)
    }
}

pub fn start_manager<T>(_: impl Fn() -> Result<T>) -> Result<T> {
    bail!("There is no manager on macOS yet")
}

/// Every Mac has one.
pub fn terminal() -> bool {
    true
}

// Whatever a word contains, zsh takes it as it is.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}
fn script(command: &[String]) -> String {
    let words = command
        .iter()
        .enumerate()
        .map(|(i, word)| match word.as_str() {
            "omaportal" if i == 0 => quoted(&omaportal().to_string_lossy()),
            word => quoted(word),
        });
    let words = words.collect::<Vec<_>>().join(" ");
    // zsh has read all of it by the time it deletes it.
    format!(
        "#!/bin/zsh\n{{\nrm -f -- \"$0\"\nclear\n{words}\necho\nread -rs '?Press Enter to close this window. '\nexit\n}}\n"
    )
}
/// Terminal opens such a file without asking whether it may.
pub fn in_terminal(command: &[String]) -> bool {
    let run = || -> Result<bool> {
        let folder = runtime().unwrap_or_else(env::temp_dir);
        let mut file = tempfile::Builder::new()
            .prefix("omaportal-")
            .suffix(".command")
            .tempfile_in(folder)?;
        file.write_all(script(command).as_bytes())?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
        let (_, path) = file.keep()?;
        let opened = Command::new("/usr/bin/open")
            .arg(path)
            .stdin(Stdio::null())
            .status()?;
        Ok(opened.success())
    };
    run().unwrap_or(false)
}

type Text = *const libc::c_void;
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        allocator: *const libc::c_void,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Text;
    fn CFRelease(object: *const libc::c_void);
    fn CFUserNotificationDisplayAlert(
        timeout: f64,
        flags: libc::c_ulong,
        icon: *const libc::c_void,
        sound: *const libc::c_void,
        localization: *const libc::c_void,
        header: Text,
        message: Text,
        main: Text,
        other: Text,
        third: Text,
        response: *mut libc::c_ulong,
    ) -> i32;
    fn CFUserNotificationDisplayNotice(
        timeout: f64,
        flags: libc::c_ulong,
        icon: *const libc::c_void,
        sound: *const libc::c_void,
        localization: *const libc::c_void,
        header: Text,
        message: Text,
        main: Text,
    ) -> i32;
}
/// Text as macOS keeps it.
pub struct Words(pub Text);
impl Words {
    pub fn new(text: &str) -> Self {
        const UTF8: u32 = 0x0800_0100;
        let (bytes, len) = (text.as_ptr(), text.len() as isize);
        // SAFETY: It copies them.
        Self(unsafe { CFStringCreateWithBytes(std::ptr::null(), bytes, len, UTF8, 0) })
    }
}
impl Drop for Words {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

const NOTE: libc::c_ulong = 1;
/// Tests don't bother whoever runs them.
fn quiet() -> bool {
    cfg!(test) || env::var_os("OMAPORTAL_QUIET").is_some()
}

/// The message stays when this process ends.
pub fn tell(title: &str, text: &str) -> bool {
    if quiet() {
        return false;
    }
    let (title, text) = (Words::new(title), Words::new(text));
    let none = std::ptr::null();
    // SAFETY: It copies everything.
    let shown = unsafe {
        CFUserNotificationDisplayNotice(0., NOTE, none, none, none, title.0, text.0, none)
    };
    shown == 0
}

/// Asks above all windows, and waits. None if nobody can answer.
fn ask(title: &str, body: &str, button: &str) -> Option<bool> {
    if quiet() {
        return None;
    }
    let (title, body) = (Words::new(title), Words::new(body));
    let (main, later) = (Words::new(button), Words::new("Not Now"));
    let mut answer = 0;
    // SAFETY: Everything outlives the call, and nothing else is needed.
    let shown = unsafe {
        let none = std::ptr::null();
        CFUserNotificationDisplayAlert(
            0.,
            NOTE,
            none,
            none,
            none,
            title.0,
            body.0,
            main.0,
            later.0,
            none,
            &mut answer,
        )
    };
    (shown == 0).then_some(answer & 3 == 0)
}

pub fn offer(title: &str, body: &str, button: &str, command: &[String]) -> bool {
    let [title, body, button] = [title, body, button].map(str::to_owned);
    let command = command.to_vec();
    std::thread::spawn(move || {
        if ask(&title, &body, &button) == Some(true) {
            in_terminal(&command);
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockets_have_room_for_their_names() {
        let runtime = runtime().unwrap();
        assert!(runtime.is_dir() && runtime.canonicalize().unwrap() == runtime);
        // ssh makes a longer one first.
        assert!(
            runtime
                .join("omaportal/mXXXXXX/s.XXXXXXXXXXXXXXXX")
                .as_os_str()
                .len()
                < 104
        );
    }

    #[test]
    fn knows_who_is_at_the_other_end() -> Result<()> {
        let (a, _b) = UnixStream::pair()?;
        assert_eq!(peer(&a)?, unsafe { libc::geteuid() });
        let flags = unsafe { libc::fcntl(socket()?.as_raw_fd(), libc::F_GETFL) };
        assert!(flags & libc::O_NONBLOCK != 0);
        Ok(())
    }

    #[test]
    fn words_reach_a_command_as_they_are() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("a b.command");
        let words = [
            "/usr/bin/printf",
            "<%s>",
            "a'b",
            "$(id)",
            "`id`",
            "c d",
            "*",
            "",
        ];
        fs::write(
            &file,
            script(&words.map(String::from)).replace("clear\n", ""),
        )?;
        let said = Command::new("zsh")
            .arg(&file)
            .stdin(Stdio::null())
            .output()?;
        let said = String::from_utf8(said.stdout)?;
        assert!(said.starts_with("<a'b><$(id)><`id`><c d><*><>\n"), "{said}");
        assert!(!file.exists());
        Ok(())
    }
}
