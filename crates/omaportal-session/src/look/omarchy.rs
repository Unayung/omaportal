//! Omarchy's theme, the font, the text size and Hyprland's corners, also when
//! they change. Other desktops have none of that.
use super::{Look, Values, values};
use crate::{hyprland, settings};
use std::{
    fs,
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub fn load() -> Look {
    let read = |path: PathBuf| fs::read_to_string(path).ok();
    let colors = read(theme().join("colors.toml"));
    let mut tokens = Values::new();
    // What the user sets counts for every theme.
    for file in [theme().join("shell.toml"), overrides().join("shell.toml")] {
        values(&read(file).unwrap_or_default(), &mut tokens);
    }
    let mut look = Look::new(colors.as_deref(), &tokens);
    look.font = family(match colors {
        Some(_) => "monospace",
        None => "Adwaita Sans,sans-serif",
    });
    if let Some(rounding) = hyprland::option("decoration:rounding") {
        look.radius = rounding["int"].as_f64().unwrap_or_default() as f32;
    }
    if let Some(animations) = hyprland::option("animations:enabled") {
        look.motion = animations["bool"] != false && animations["int"] != 0;
    }
    look
}

fn theme() -> PathBuf {
    state().join("theme")
}

fn state() -> PathBuf {
    settings::home().join(".local/state/omarchy/current")
}

fn overrides() -> PathBuf {
    settings::home().join(".config/omarchy")
}

/// GPUI knows fonts only by their own names.
fn family(pattern: &str) -> String {
    let answer = Command::new("fc-match")
        .args(["-f", "%{family[0]}", pattern])
        .output();
    let name = answer
        .ok()
        .and_then(|answer| String::from_utf8(answer.stdout).ok());
    let name = name.unwrap_or_default().trim().to_owned();
    if name.is_empty() {
        pattern.into()
    } else {
        name
    }
}

pub fn follow(mut tell: impl FnMut(Look) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        // Nothing that happens while it loads gets lost.
        let mut watch = Watch::new(Look::default());
        watch.current = load();
        while tell(watch.current.clone()) && watch.changed().is_some() {}
    });
}

/// Tells when something else than before should be shown.
struct Watch {
    folders: Option<fs::File>,
    hyprland: Option<UnixStream>,
    heard: Vec<u8>,
    current: Look,
    load: fn() -> Look,
}

impl Watch {
    fn new(current: Look) -> Self {
        let fonts = settings::home().join(".config/fontconfig");
        Self {
            folders: watch(&[state(), overrides(), fonts]),
            hyprland: hyprland::events(),
            heard: vec![],
            current,
            load,
        }
    }

    /// Waits, usually for hours. None means that nothing here ever changes.
    fn changed(&mut self) -> Option<Look> {
        loop {
            self.wait()?;
            let look = (self.load)();
            if look != self.current {
                self.current = look.clone();
                return Some(look);
            }
        }
    }

    /// Changing the theme takes several steps. Returns after the last one.
    fn wait(&mut self) -> Option<()> {
        const QUIET: Duration = Duration::from_millis(60);
        let mut until: Option<Instant> = None;
        loop {
            if self.folders.is_none() && self.hyprland.is_none() {
                return None;
            }
            let fd = |fd: Option<i32>| libc::pollfd {
                fd: fd.unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            };
            let mut fds = [
                fd(self.folders.as_ref().map(AsRawFd::as_raw_fd)),
                fd(self.hyprland.as_ref().map(AsRawFd::as_raw_fd)),
            ];
            let patience = until.map_or(-1, |until| {
                let left = until.saturating_duration_since(Instant::now());
                left.as_micros().div_ceil(1000) as i32
            });
            // SAFETY: The array outlives the call, and its length is right.
            match unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, patience) } {
                0 => return Some(()),
                1.. => {}
                _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                    continue;
                }
                _ => return None,
            }
            let mut news = [0; 4096];
            if fds[0].revents != 0 {
                match self.folders.as_mut().map(|folders| folders.read(&mut news)) {
                    Some(Ok(1..)) => until = Some(Instant::now() + QUIET),
                    _ => self.folders = None,
                }
            }
            if fds[1].revents != 0 {
                match self.hyprland.as_mut().map(|socket| socket.read(&mut news)) {
                    Some(Ok(count @ 1..)) => self.heard.extend(&news[..count]),
                    _ => self.hyprland = None,
                }
                while let Some(end) = self.heard.iter().position(|c| *c == b'\n') {
                    let line: Vec<u8> = self.heard.drain(..=end).collect();
                    if line.starts_with(b"configreloaded>>") {
                        until = Some(Instant::now() + QUIET);
                    }
                }
            }
        }
    }
}

/// Reports whatever appears in these folders, also when it replaces something.
fn watch(folders: &[PathBuf]) -> Option<fs::File> {
    // SAFETY: Creates a descriptor that nothing else owns yet.
    let notify = unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        (fd >= 0).then(|| fs::File::from_raw_fd(fd))?
    };
    let news = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_DELETE;
    let mut any = false;
    for folder in folders {
        let path = Path::new(folder).as_os_str().as_bytes();
        let Ok(path) = std::ffi::CString::new(path) else {
            continue;
        };
        // SAFETY: Both the descriptor and the string are valid during the call.
        any |= unsafe { libc::inotify_add_watch(notify.as_raw_fd(), path.as_ptr(), news) } >= 0;
    }
    any.then_some(notify)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn notices_a_new_theme_once() -> anyhow::Result<()> {
        use std::{sync::atomic::*, thread};
        static LOADED: AtomicU32 = AtomicU32::new(0);
        fn load() -> Look {
            LOADED.fetch_add(1, Ordering::SeqCst);
            Look {
                radius: 3.,
                ..Look::default()
            }
        }
        let root = tempfile::tempdir()?;
        let (mut hyprland, events) = UnixStream::pair()?;
        let mut watching = Watch {
            folders: watch(&[root.path().join("missing"), root.path().into()]),
            hyprland: Some(events),
            heard: vec![],
            current: Look::default(),
            load,
        };
        let next = root.path().join("next");
        fs::create_dir(&next)?;
        fs::write(next.join("colors.toml"), "")?;
        fs::rename(&next, root.path().join("theme"))?;
        fs::write(root.path().join("theme.name"), "other")?;
        assert_eq!(watching.changed().map(|l| l.radius), Some(3.));
        assert_eq!(LOADED.load(Ordering::SeqCst), 1);

        // Hyprland talks about everything. Nothing else matters here.
        watching.current.radius = 0.;
        let talk = thread::spawn(move || {
            for part in ["activewindow>>a,b\nconfigre", "loaded>>\nworkspace>>2\n"] {
                hyprland.write_all(part.as_bytes()).unwrap();
                thread::sleep(Duration::from_millis(5));
            }
        });
        assert_eq!(watching.changed().map(|l| l.radius), Some(3.));
        assert_eq!(LOADED.load(Ordering::SeqCst), 2);
        talk.join().unwrap();
        watching.folders = None;
        assert!(watching.changed().is_none());
        Ok(())
    }
}
