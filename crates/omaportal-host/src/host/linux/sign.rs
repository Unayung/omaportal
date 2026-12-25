//! Tells whoever sits here who else uses this computer, and lets them end that. A
//! helper shows it, one for all windows and screens that are open elsewhere.
use super::{
    super::{output::OUTPUT, release},
    exit, folder,
};
use crate::protocol::wire::ERROR;
use omaportal_session::settings;
use serde_json::{Value, json};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::Duration,
};

/// What the viewer has open.
pub enum Seen {
    App(String),
    Desktop,
    /// One that is only there for the viewer.
    Screen,
}

static NAME: Mutex<Option<mpsc::Sender<String>>> = Mutex::new(None);
/// A viewer says its name first. Without one, its address has to do.
const NAMED: Duration = Duration::from_secs(2);
/// How long the viewer has to hang up after it was told to.
const PARTING: Duration = Duration::from_secs(2);

/// Goes on until the end of this process.
pub fn show(seen: Seen, controls: bool) {
    let (tell, name) = mpsc::channel();
    *NAME.lock().unwrap() = Some(tell);
    thread::spawn(move || {
        let name = name.recv_timeout(NAMED).unwrap_or_default();
        let ssh = env::var("SSH_CONNECTION").unwrap_or_default();
        let line = format!("{}\n", describe(&seen, controls, &name, &ssh));
        // Someone may stop the helper. It comes back, but not forever.
        for _ in 0..3 {
            match keep(&folder().join("sharing"), &line) {
                Some(true) => end(),
                Some(false) => {}
                None => return,
            }
        }
    });
}

/// The viewer says whose it is.
pub fn introduced(name: &str) {
    if let Some(tell) = NAME.lock().unwrap().take() {
        let _ = tell.send(name.to_owned());
    }
}

fn describe(seen: &Seen, controls: bool, name: &str, ssh: &str) -> Value {
    let (what, app) = match seen {
        Seen::App(name) => ("app", name.as_str()),
        Seen::Desktop => ("desktop", ""),
        Seen::Screen => ("screen", ""),
    };
    let address = ssh.split(' ').next().unwrap_or_default();
    json!({"name": name, "address": address, "what": what, "app": app, "control": controls})
}

/// Says that this viewer is here, for as long as the helper runs. True if someone wants
/// it to leave, and None if there is no helper to be had.
fn keep(place: &Path, line: &str) -> Option<bool> {
    let mut socket = reach(place)?;
    let mut said = String::new();
    let heard = socket
        .write_all(line.as_bytes())
        .and_then(|()| BufReader::new(&socket).read_line(&mut said));
    Some(heard.is_ok() && said == "end\n")
}

/// Starts the helper if there is none yet.
fn reach(place: &Path) -> Option<UnixStream> {
    for pause in [0, 100, 400, 1000] {
        // Another one that begins just now is there soon.
        thread::sleep(Duration::from_millis(pause));
        if let Ok(socket) = UnixStream::connect(place) {
            return Some(socket);
        }
        let mut helper = Command::new(settings::program("omaportal-tray"))
            .arg("--sharing")
            .arg(place)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .ok()?;
        // It closes this as soon as it can be reached, or ends.
        let _ = helper.stdout.take()?.read_to_end(&mut vec![]);
        if let Ok(socket) = UnixStream::connect(place) {
            // Nothing else waits for it.
            thread::spawn(move || helper.wait());
            return Some(socket);
        }
        // Without a bus, there is nobody to show anything.
        if !helper.wait().ok()?.success() {
            return None;
        }
    }
    None
}

/// What the viewer hears. It doesn't come back by itself then.
fn end() -> ! {
    release();
    if let Some(out) = OUTPUT.get() {
        out.record(ERROR, b"ended Somebody ended this at the other computer\n");
    }
    // As soon as the viewer hangs up, the reader ends this.
    thread::sleep(PARTING);
    exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn says_who_is_here_until_it_has_to_leave() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("sharing");
        let helper = UnixListener::bind(&place).unwrap();
        let ssh = "192.0.2.5 50000 192.0.2.6 22";
        let seen = Seen::App("Files".into());
        let line = format!("{}\n", describe(&seen, true, "Sam's \"book\"", ssh));
        for (answer, ends) in [("end\n", true), ("", false)] {
            let (place, line) = (place.clone(), line.clone());
            let told = thread::spawn(move || keep(&place, &line));
            let (mut socket, _) = helper.accept().unwrap();
            let mut said = String::new();
            BufReader::new(&socket).read_line(&mut said).unwrap();
            let said: Value = serde_json::from_str(&said).unwrap();
            let expected = json!({"name": "Sam's \"book\"", "address": "192.0.2.5",
                "what": "app", "app": "Files", "control": true});
            assert_eq!(said, expected);
            // It wants this viewer to leave, or it just ends.
            socket.write_all(answer.as_bytes()).unwrap();
            drop(socket);
            assert_eq!(told.join().unwrap(), Some(ends));
        }
        let own = describe(&Seen::Screen, false, "", "");
        let expected =
            json!({"name": "", "address": "", "what": "screen", "app": "", "control": false});
        assert_eq!(own, expected);
    }
}
