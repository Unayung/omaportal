//! Whoever clicks a notification wants its app, not another window of it.
//!
//! Every viewer listens on a socket of its own. `remote APP --raise` asks all
//! of them, and only opens the app if none has it already.
use super::{
    display::on_desktop,
    options::{Options, Target},
    system,
};
use crate::connection::client;
use crate::local;
use crate::protocol::WHOLE_PHONE;
use crate::settings::Machine;
use anyhow::{Context, Result};
use sdl3_sys::everything::*;
use std::{
    ffi::c_void,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process, ptr, thread,
    time::Duration,
};
/// A viewer that hangs must not keep the app from opening.
const PATIENCE: Duration = Duration::from_millis(300);

/// What a viewer shows: an app, or the desktop with everything on it.
fn subject(m: &Machine, bundle: Option<&str>) -> String {
    format!("{} {}", m.id, bundle.unwrap_or("-"))
}

pub struct Listener(PathBuf);
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn listen(o: &Options) -> Option<Listener> {
    // Second windows come and go with the first one.
    if o.companion || o.floating || !on_desktop() {
        return None;
    }
    let shown = match &o.target {
        _ if o.machine.is_phone() => Some(WHOLE_PHONE),
        Target::Desktop if o.uses_main_display() => None,
        Target::Desktop => return None,
        target => Some(target.bundle()?),
    };
    let listener = || {
        let dir = client::directory()?;
        client::setup_dir(&dir)?;
        Listener::open(
            dir.join(format!("w{}", process::id())),
            subject(&o.machine, shown),
        )
    };
    listener()
        .inspect_err(|e| eprintln!("Notifications will open another window: {e:#}"))
        .ok()
}

impl Listener {
    fn open(path: PathBuf, subject: String) -> Result<Self> {
        // Left behind by an earlier process with this number.
        let _ = fs::remove_file(&path);
        let listener = local::Listener::bind(&path)?;
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                if let Ok(Some(token)) = answer(socket, &subject) {
                    come_to_front(token);
                }
            }
        });
        Ok(Self(path))
    }
}

/// The caller's activation token if it asks for this window.
fn answer(mut socket: local::Stream, subject: &str) -> Result<Option<String>> {
    client::check_peer(&socket)?;
    socket.set_read_timeout(Some(PATIENCE))?;
    socket.set_write_timeout(Some(PATIENCE))?;
    let mut line = String::new();
    BufReader::new(socket.try_clone()?.take(4096)).read_line(&mut line)?;
    let (wanted, token) = line
        .strip_suffix('\n')
        .and_then(|line| line.split_once('\t'))
        .context("Invalid request")?;
    let ours = wanted == subject;
    socket.write_all(if ours { b"+" } else { b"-" })?;
    Ok(ours.then(|| token.to_owned()))
}

/// Whether a viewer had the app already. Then it is in front now.
pub fn raise(m: &Machine, bundle: &str) -> bool {
    client::directory().is_ok_and(|dir| ask_all(&dir, m, bundle, &system::token()))
}

fn ask_all(dir: &Path, m: &Machine, bundle: &str, token: &str) -> bool {
    let mut viewers: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with('w'))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    viewers.sort();
    // The app is also on the desktop, but its own window is better.
    [Some(bundle), None].into_iter().any(|shown| {
        let request = format!("{}\t{token}\n", subject(m, shown));
        let latest = viewers.iter().rev();
        latest
            .into_iter()
            .any(|(_, path)| ask(path, &request).unwrap_or(false))
    })
}

fn ask(path: &Path, request: &str) -> Result<bool> {
    client::socket_file(path)?;
    let mut socket = match local::connect(path) {
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            // Its viewer ended without cleaning up.
            fs::remove_file(path)?;
            return Ok(false);
        }
        other => other?,
    };
    client::check_peer(&socket)?;
    socket.set_read_timeout(Some(PATIENCE))?;
    socket.set_write_timeout(Some(PATIENCE))?;
    socket.write_all(request.as_bytes())?;
    let mut reply = [0];
    socket.read_exact(&mut reply)?;
    Ok(reply == *b"+")
}

/// Works no matter what the window is busy with.
fn come_to_front(token: String) {
    let token = Box::into_raw(Box::new(token));
    if !unsafe { SDL_RunOnMainThread(Some(raise_window), token.cast(), false) } {
        drop(unsafe { Box::from_raw(token) });
    }
}

unsafe extern "C" fn raise_window(token: *mut c_void) {
    let token = *unsafe { Box::from_raw(token.cast::<String>()) };
    let windows = unsafe { SDL_GetWindows(ptr::null_mut()) };
    if windows.is_null() {
        return;
    }
    let window = unsafe { *windows };
    unsafe { SDL_free(windows.cast()) };
    // One that is still about to open comes to the front by itself.
    if window.is_null() {
        return;
    }
    if token.is_empty() || system::activate(window, token).is_none() {
        unsafe { SDL_RaiseWindow(window) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_the_viewers_of_an_app_first_and_then_the_desktop() -> Result<()> {
        let machine = |id: &str| Machine {
            id: id.into(),
            ..Machine::default()
        };
        let (m, other) = (machine("0123456789abcdef"), machine("fedcba9876543210"));
        let dir = tempfile::tempdir()?;
        let asked = |m: &Machine, bundle: &str| ask_all(dir.path(), m, bundle, "token");
        assert!(!asked(&m, "org.example.Mail"));

        let (tx, rx) = std::sync::mpsc::channel();
        let viewer = |name: &str, m: &Machine, shown: Option<&str>| -> Result<local::Listener> {
            let listener = local::Listener::bind(dir.path().join(name))?;
            let (theirs, tx) = (listener.try_clone()?, tx.clone());
            let (name, subject) = (name.to_owned(), subject(m, shown));
            thread::spawn(move || {
                for socket in theirs.incoming().flatten() {
                    if let Ok(Some(token)) = answer(socket, &subject) {
                        let _ = tx.send(format!("{name} {token}"));
                    }
                }
            });
            Ok(listener)
        };
        let raised = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let _mail = viewer("w1", &m, Some("org.example.Mail"))?;
        let _elsewhere = viewer("w2", &other, Some("org.example.Notes"))?;
        assert!(asked(&m, "org.example.Mail"));
        assert_eq!(raised(), "w1 token");
        assert!(!asked(&m, "org.example.Notes"));
        let _desktop = viewer("w3", &m, None)?;
        assert!(asked(&m, "org.example.Notes"));
        assert_eq!(raised(), "w3 token");
        assert!(asked(&m, "org.example.Mail"));
        assert_eq!(raised(), "w1 token");
        assert!(!asked(&other, "org.example.Mail"));

        // One that ended, one that hangs and something else.
        let gone = dir.path().join("w4");
        drop(local::Listener::bind(&gone)?);
        let _hangs = local::Listener::bind(dir.path().join("w5"))?;
        fs::write(dir.path().join("w6"), "")?;
        assert!(asked(&m, "org.example.Mail"));
        assert!(!gone.exists() && dir.path().join("w6").exists());
        assert_eq!(raised(), "w1 token");
        assert!(rx.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn cleans_up() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("w1");
        fs::write(&path, "stale")?;
        let listener = Listener::open(path.clone(), "me -".into())?;
        assert!(!ask(&path, "somebody -\t\n")?);
        assert!(ask(&path, "me -\t\n")?);
        assert!(ask(&path, "me -\n").is_err());
        drop(listener);
        assert!(!path.exists());
        Ok(())
    }
}
