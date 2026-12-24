// The Links helper offers every link that an app on this Mac opens. A session
// takes those of the app it mirrors, if someone uses that app from Linux.
use super::{output::Output, service};
use crate::protocol::{Command, LONGEST_LINK, web_link, wire::LINK};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn openedByMirror(pid: i32) -> bool;
    fn linksComeHere() -> bool;
}

/// How long an app may take to open what someone clicked.
const RECENT: Duration = Duration::from_secs(20);

pub(super) struct Links {
    path: PathBuf,
    state: Arc<Mutex<State>>,
}
#[derive(Default)]
struct State {
    used: Option<Instant>,
    last: Option<String>,
}

impl Links {
    pub(super) fn start(out: &'static Output) -> Result<Self> {
        let path = service::folder()?.join(format!("link-{}", process::id()));
        let _ = fs::remove_file(&path);
        let ours = |pid| unsafe { openedByMirror(pid) };
        Self::listen(path, ours, move |link| out.record(LINK, link.as_bytes()))
    }

    fn listen(
        path: PathBuf,
        ours: impl Fn(i32) -> bool + Send + 'static,
        send: impl Fn(&str) + Send + 'static,
    ) -> Result<Self> {
        let listener = UnixListener::bind(&path)?;
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        thread::spawn(move || {
            for offer in listener.incoming().flatten() {
                if let Ok(link) = read(&offer, |pid| {
                    let used = shared.lock().unwrap().used;
                    used.is_some_and(|at| at.elapsed() < RECENT) && ours(pid)
                }) {
                    send(&link);
                    shared.lock().unwrap().last = Some(link);
                    let _ = (&offer).write_all(b"1");
                }
            }
        });
        Ok(Self { path, state })
    }

    /// Someone on Linux may click or choose something that opens a link.
    pub(super) fn follow(&self, cmd: &Command) {
        if matches!(
            cmd,
            Command::Key(_, true, ..) | Command::Button(..) | Command::Menu(1..)
        ) {
            self.state.lock().unwrap().used = Some(Instant::now());
        }
    }

    /// It should have stayed on this Mac.
    pub(super) fn bring_back(&self) -> Result<()> {
        let link = self.state.lock().unwrap().last.take();
        run(&["here", &link.context("There was no link")?])
    }
}
impl Drop for Links {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn read(offer: &UnixStream, ours: impl Fn(i32) -> bool) -> Result<String> {
    service::check_peer(offer)?;
    offer.set_read_timeout(Some(Duration::from_millis(500)))?;
    offer.set_write_timeout(Some(Duration::from_millis(500)))?;
    let mut text = String::new();
    BufReader::new(offer)
        .take(LONGEST_LINK as u64 + 16)
        .read_line(&mut text)?;
    let (pid, link) = text
        .strip_suffix('\n')
        .and_then(|text| text.split_once(' '))
        .context("Incomplete offer")?;
    ensure!(web_link(link) && ours(pid.parse()?), "Not ours");
    Ok(link.to_owned())
}

fn helper() -> Result<PathBuf> {
    let app = env::current_exe()?
        .ancestors()
        .nth(2)
        .map(|contents| contents.join("Helpers/Frostlight Links.app"));
    app.filter(|app| app.is_dir())
        .context("Install frostlight.app again to open links on Linux")
}

fn run(args: &[&str]) -> Result<()> {
    start(&helper()?, args)
}

fn start(app: &Path, args: &[&str]) -> Result<()> {
    let status = process::Command::new("/usr/bin/open")
        .arg("-gn")
        .arg(app)
        .arg("--args")
        .args(args)
        .status()?;
    ensure!(status.success(), "Could not start Frostlight Links");
    Ok(())
}

/// Turns the helper into the default browser or back, once someone at this
/// Mac agrees. Without a word, says what it is.
pub(super) fn switch(args: &[&str]) -> Result<()> {
    match args {
        [] => {
            helper()?;
            println!(
                "{}",
                if unsafe { linksComeHere() } {
                    "on"
                } else {
                    "off"
                }
            );
            Ok(())
        }
        ["on" | "off"] => run(args),
        _ => anyhow::bail!("Expected links on or links off"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn takes_links_of_an_app_in_use() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("link-1");
        let (send, sent) = mpsc::channel();
        let links = Links::listen(
            path.clone(),
            |pid| pid == 7,
            move |link| send.send(link.to_owned()).unwrap(),
        )
        .unwrap();
        let offer = |text: &str| {
            let mut socket = UnixStream::connect(&path).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(text.as_bytes()).unwrap();
            let mut answer = String::new();
            let _ = socket.read_to_string(&mut answer);
            answer == "1"
        };
        // Nobody uses it from Linux.
        assert!(!offer("7 https://example.com/\n"));
        assert!(links.bring_back().is_err());
        links.follow(&Command::Move(1, 1, 0));
        assert!(!offer("7 https://example.com/\n"));
        links.follow(&Command::Button(0, false, 1, 0));
        assert!(offer("7 https://example.com/a?b=c#d\n"));
        assert_eq!(sent.recv().unwrap(), "https://example.com/a?b=c#d");
        let long = format!("7 https://example.com/{}\n", "a".repeat(LONGEST_LINK));
        for wrong in [
            "8 https://example.com/\n",
            "7 file:///etc/passwd\n",
            "7 https://example.com/ b\n",
            "x https://example.com/\n",
            "https://example.com/\n",
            "\n",
            &long,
        ] {
            assert!(!offer(wrong), "{wrong}");
        }
        assert!(sent.try_recv().is_err());
        links.state.lock().unwrap().used = Some(Instant::now() - RECENT);
        assert!(!offer("7 https://example.com/\n"));
        drop(links);
        assert!(!path.exists());
    }
}
