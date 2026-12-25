mod incoming;
mod links;
mod output;
mod service;
use incoming::{Action, Incoming};
use links::Links;
use output::{OUTPUT, Output};

use crate::protocol::{Command, Phase, Size, line};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    io::{self, BufReader},
    net::Shutdown,
    os::unix::{
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    process,
    sync::{
        Mutex, OnceLock, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn omaportalSetup();
    fn inputFocused() -> bool;
    fn omaportalPatternAudio();
    fn omaportalMirror(bundle: *const std::ffi::c_char, rate: i32, allowed: bool, front: bool);
    fn omaportalWindow(id: u32, pid: i32, rate: i32, allowed: bool);
    fn focusWindow();
    fn admitBlockedWindow();
    fn closeWindow();
    fn omaportalDesktop(w: i32, h: i32) -> bool;
    fn omaportalPattern(w: i32, h: i32, rate: i32);
    fn omaportalStatus() -> u32;
    fn testInput() -> bool;
    fn omaportalUnlockConsole() -> i32;
    fn omaportalUnlockFinish(session_id: u64) -> i32;
    fn omaportalUnlockProbe(session_id: u64, display_id: u64) -> i32;
    fn omaportalStart(
        main: bool,
        bench: bool,
        w: i32,
        h: i32,
        rate: i32,
        audio: bool,
        allowed: bool,
    );
    fn watchClipboard();
    fn beginCopy();
    fn followDrag(down: bool);
    fn exportDrag() -> bool;
    fn importClipboard(data: *const u8, len: usize) -> bool;
    fn offerClipboard(kinds: u32, change: u32, heard: u32);
    fn clipboardArrives();
    fn provideClipboard(change: u32, data: *const u8, len: usize);
    fn postInput(screen: u32, kind: u8, a: i32, b: i32, c: i32, m: i32) -> bool;
    fn postText(screen: u32, text: *const u8, len: usize) -> bool;
    fn reportCaret(screen: u32, wait_ms: i32);
    fn acknowledgeFrame(ack_us: u64, decode_us: u64, queued_us: u64, bytes: u32);
    fn muteAudio(mute: bool);
    fn selectPicture(codec: i32);
    fn useMenu(number: u32);
    fn omaportalNotifications();
    fn openNotification(number: u32);
    fn requestResize(width: i32, height: i32);
    fn omaportalExit(code: i32) -> !;
}

// LaunchServices must start the signed GUI process to retain the app's TCC identity.
fn launch(args: &[impl AsRef<std::ffi::OsStr>]) -> Result<()> {
    let app = env::current_exe()?
        .ancestors()
        .nth(3)
        .context("missing omaportal bundle")?
        .to_owned();
    ensure!(
        process::Command::new("/usr/bin/open")
            .arg("-gn")
            .arg(app)
            .arg("--args")
            .args(args)
            .status()?
            .success(),
        "could not start Omaportal.app"
    );
    Ok(())
}

fn bridge(args: &[String]) -> Result<()> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["capabilities"] => {
            println!("{}", crate::protocol::wire::CAPS);
            return Ok(());
        }
        ["resident"] => return service::resident(),
        // The next query sees permissions that changed in the meantime.
        ["retire"] => return service::retire(),
        ["links", rest @ ..] => return links::switch(rest),
        ["unlock-console"] => process::exit(unsafe { omaportalUnlockConsole() }),
        ["unlock-finish", sid] => {
            let sid: u64 = sid.parse().context("Invalid session ID")?;
            ensure!(sid > 0, "Invalid session ID");
            process::exit(unsafe { omaportalUnlockFinish(sid) });
        }
        ["unlock-probe", sid, did] => {
            let sid: u64 = sid.parse().context("Invalid session ID")?;
            let did: u64 = did.parse().context("Invalid display ID")?;
            ensure!(sid > 0 && did > 0, "Invalid unlock probe target");
            process::exit(unsafe { omaportalUnlockProbe(sid, did) });
        }
        _ => {}
    }
    if service::handles(args) {
        return service::bridge(args);
    }
    let use_quic = args.first().is_some_and(|a| a == "quic");
    let stream_args = if use_quic { &args[1..] } else { args };
    ensure!(
        matches!(stream_args,[version, access, _, ..] if version == "wire2" && matches!(access.as_str(),"control"|"view")),
        "Update the viewer to use PORTAL2"
    );
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")?;
    service::private_dir(directory.path())?;
    let path = directory.path().join("omaportal");
    let server = UnixListener::bind(&path)?;
    server.set_nonblocking(true)?;
    let mut command = vec![path.as_os_str()];
    command.extend(stream_args.iter().map(std::ffi::OsStr::new));
    launch(&command)?;
    let start = Instant::now();
    let mut socket = loop {
        match server.accept() {
            Ok((s, _)) => {
                service::check_peer(&s)?;
                break s;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                ensure!(
                    start.elapsed() < Duration::from_secs(12),
                    "Omaportal.app startup timed out"
                );
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.into()),
        }
    };
    drop(server);
    drop(directory);
    socket.set_nonblocking(false)?;
    if use_quic {
        match crate::quic::serve(socket)? {
            crate::quic::ServeOutcome::Done => return Ok(()),
            crate::quic::ServeOutcome::Fallback(s) => socket = s,
        }
    }
    let mut input = socket.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut input);
        let _ = input.shutdown(Shutdown::Write);
    });
    // Bypass stdout line buffering for binary frames.
    use std::os::fd::{AsFd, OwnedFd};
    let fd: OwnedFd = io::stdout().as_fd().try_clone_to_owned()?;
    if let Err(e) = io::copy(&mut socket, &mut std::fs::File::from(fd))
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(e.into());
    }
    Ok(())
}

// Streaming workers only. Reconnecting must not wait on a blocked video
// writer. Read shutdown wakes omaportalRead for its normal held-input reset.
static WIRE: OnceLock<UnixStream> = OnceLock::new();

#[unsafe(no_mangle)]
extern "C" fn omaportalReconnect() {
    if let Some(socket) = WIRE.get() {
        let _ = socket.shutdown(Shutdown::Read);
    }
}

fn send(data: &[u8]) {
    OUTPUT.get().unwrap().send(data);
}

unsafe fn raw_bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

// The native caller owns its bytes only until this callback returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalSend(ptr: *const u8, len: usize) {
    let bytes = unsafe { raw_bytes(ptr, len) };
    if !bytes.is_empty() {
        send(bytes);
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalRecord(kind: u32, ptr: *const u8, len: usize) {
    OUTPUT
        .get()
        .unwrap()
        .record(kind.to_be_bytes(), unsafe { raw_bytes(ptr, len) });
}
#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalMedia(
    ptr: *const u8,
    len: usize,
    time_us: u64,
    geometry: u64,
    audio: bool,
) {
    use crate::protocol::wire::*;
    let bytes = unsafe { raw_bytes(ptr, len) };
    if !bytes.is_empty() {
        OUTPUT.get().unwrap().enqueue(
            Header {
                kind: if audio { AUDIO } else { VIDEO },
                time_us,
                geometry,
                ..Default::default()
            },
            bytes,
        );
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn omaportalClipboard(ptr: *const u8, len: usize, change: u32, drag: bool) {
    use crate::protocol::wire::*;
    let bytes = unsafe { raw_bytes(ptr, len) };
    if !bytes.is_empty() {
        OUTPUT.get().unwrap().transfer(
            Header {
                kind: if drag { DRAG } else { CLIP },
                time_us: change.into(),
                ..Default::default()
            },
            bytes,
        );
    }
}

// Window sessions may reject a press when focus changes. Only release
// keys and buttons that were actually delivered to that window.
#[derive(Default)]
struct Input {
    window: bool,
    held: std::collections::BTreeSet<i32>,
    buttons: [bool; 3],
    // Fingers are on a touchpad.
    scrolling: bool,
}

/// The input of this session, for the reader and for whoever ends it. Without
/// an Input, nothing gets to the Mac anymore.
struct Hands {
    post: Box<dyn Fn(u8, i32, i32, i32, i32) -> bool + Send + Sync>,
    input: Mutex<Option<Input>>,
    // What the reader still has to do must not hold up the end.
    over: AtomicBool,
}
static HANDS: OnceLock<Hands> = OnceLock::new();
impl Hands {
    fn apply(&self, cmd: Command) {
        if !self.over.load(Ordering::Acquire)
            && let Some(input) = &mut *self.input.lock().unwrap()
        {
            input.apply(cmd, &self.post);
        }
    }
    /// Lets go of everything, for good. An app that hangs may keep the reader.
    fn release(&self, patience: Duration) {
        self.over.store(true, Ordering::Release);
        let until = Instant::now() + patience;
        loop {
            match self.input.try_lock() {
                Ok(mut input) => {
                    if let Some(mut input) = input.take() {
                        input.apply(Command::Reset, &self.post);
                        // What still coasts would only stop without a word.
                        input.apply(Command::Wheel(0, 0, Phase::Rests, 0), &self.post);
                    }
                    return;
                }
                Err(TryLockError::WouldBlock) if Instant::now() < until => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn omaportalRelease() {
    if let Some(hands) = HANDS.get() {
        hands.release(Duration::from_millis(500));
    }
}
impl Input {
    fn apply(&mut self, cmd: Command, mut emit: impl FnMut(u8, i32, i32, i32, i32) -> bool) {
        use Command::*;
        match cmd {
            Reset => {
                for key in std::mem::take(&mut self.held) {
                    emit(b'K', key, 0, 0, 0);
                }
                for (i, down) in self.buttons.iter_mut().enumerate() {
                    if std::mem::take(down) {
                        emit(b'B', i as i32, 0, 1, 0);
                    }
                }
                if std::mem::take(&mut self.scrolling) {
                    emit(b'W', 0, 0, Phase::Ended as i32, 0);
                }
            }
            Key(key, down, repeat, mods) => {
                if self.window && !down && !self.held.contains(&key) {
                    return;
                }
                if emit(b'K', key, down.into(), repeat.into(), mods) {
                    if down {
                        self.held.insert(key);
                    } else {
                        self.held.remove(&key);
                    }
                }
            }
            Button(button, down, clicks, mods) => {
                let pressed = &mut self.buttons[button as usize];
                if self.window && !down && !*pressed {
                    return;
                }
                if emit(b'B', button, down.into(), clicks, mods) {
                    *pressed = down;
                }
            }
            Wheel(up, left, phase, mods) => {
                let posted = emit(b'W', up, left, phase as i32, mods);
                match phase {
                    Phase::Began | Phase::Moved => self.scrolling |= posted,
                    Phase::Ended => self.scrolling = false,
                    Phase::Wheel | Phase::Rests => {}
                }
            }
            Move(x, y, m) => {
                emit(b'M', x, y, 0, m);
            }
            _ => {}
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn omaportalRead(screen: u32, allowed: bool) {
    let mut reader = BufReader::new(WIRE.get().unwrap());
    let out = OUTPUT.get().unwrap();
    let allowed = allowed && !out.view;
    let hands = HANDS.get_or_init(|| Hands {
        post: Box::new(move |kind, a, b, c, m| unsafe { postInput(screen, kind, a, b, c, m) }),
        input: Mutex::new(allowed.then(|| Input {
            window: screen == 0,
            ..Input::default()
        })),
        over: AtomicBool::new(false),
    });
    let mut clipboard = false;
    let mut buf = String::new();
    let mut incoming = Incoming::default();
    let mut links: Option<Links> = None;
    while line(&mut reader, &mut buf).is_ok() {
        let action = match incoming.parse(out, &buf, &mut reader, clipboard) {
            Ok(action) => action,
            Err(_) => break,
        };
        if let Some(links) = &links
            && let Action::Command(cmd) = &action
        {
            links.follow(cmd);
        }
        match action {
            Action::Continue => continue,
            Action::Paste(data) => {
                if allowed
                    && unsafe {
                        inputFocused()
                            && importClipboard(data.as_ptr(), data.len())
                            && inputFocused()
                    }
                {
                    for down in [true, false] {
                        hands.apply(Command::Key(9, down, false, crate::protocol::COMMAND));
                    }
                } else {
                    out.record(crate::protocol::wire::NAK, &[]);
                }
            }
            Action::Give(change, data) => unsafe {
                provideClipboard(change, data.as_ptr(), data.len())
            },
            Action::Command(cmd) => match cmd {
                Command::Clipboard if allowed => {
                    clipboard = true;
                    unsafe { watchClipboard() };
                }
                Command::Offer(kinds, change, heard) if clipboard && allowed => unsafe {
                    offerClipboard(kinds as u32, change, heard)
                },
                Command::DragOut if clipboard && allowed => {
                    if unsafe { exportDrag() } {
                        // The drag goes on over there. Here, the files might
                        // fall into a folder at the edge of the window.
                        for down in [true, false] {
                            hands.apply(Command::Key(53, down, false, 0));
                        }
                    }
                }
                // Menus and buttons copy when the mouse is released.
                Command::Key(_, true, ..) | Command::Button(..) if clipboard && allowed => {
                    unsafe { beginCopy() };
                    if let Command::Button(0, down, ..) = cmd {
                        unsafe { followDrag(down) };
                    }
                    hands.apply(cmd);
                }
                Command::Reset if clipboard && allowed => {
                    unsafe { followDrag(false) };
                    hands.apply(cmd);
                }
                Command::Text(text) if allowed => unsafe {
                    let text = text.bytes();
                    postText(screen, text.as_ptr(), text.len());
                    reportCaret(screen, 40);
                },
                Command::Caret if allowed => unsafe { reportCaret(screen, 0) },
                Command::Focus if allowed => unsafe { focusWindow() },
                Command::Group if allowed => unsafe { admitBlockedWindow() },
                Command::Close if allowed => unsafe { closeWindow() },
                Command::Mute(b) => unsafe { muteAudio(b) },
                Command::Picture(codec) => unsafe { selectPicture(codec) },
                // On a desktop, the Mac's own browser is in reach.
                Command::Link(1) if allowed && screen == 0 && links.is_none() => {
                    links = Links::start(out)
                        .inspect_err(|e| eprintln!("Links stay on this Mac: {e}"))
                        .ok();
                }
                Command::Link(2) if allowed => {
                    if let Some(Err(e)) = links.as_ref().map(Links::bring_back) {
                        eprintln!("Could not open a link here: {e}");
                    }
                }
                Command::Menu(row) if allowed => unsafe {
                    // Most commands go to the window with the focus, and some copy.
                    if !inputFocused() {
                        focusWindow();
                    }
                    if row > 0 && clipboard {
                        beginCopy();
                    }
                    useMenu(row as u32);
                },
                Command::Resize(Size(w, h)) if !out.view => unsafe { requestResize(w, h) },
                _ if allowed => hands.apply(cmd),
                _ => {}
            },
        }
    }
    drop(links);
    unsafe { omaportalExit(0) }
}

/// The viewer writes a line more often than this. Otherwise, a connection that
/// broke unnoticed would leave a process behind.
const SILENCE: Duration = Duration::from_secs(100);

/// Passes on the notifications of this Mac until the viewer hangs up.
fn notifications(allowed: bool) -> Result<()> {
    let socket = WIRE.get().unwrap();
    socket.set_read_timeout(Some(SILENCE))?;
    thread::spawn(move || {
        let mut reader = BufReader::new(socket);
        let mut buf = String::new();
        while line(&mut reader, &mut buf).is_ok() {
            if let Some(Ok(number)) = buf.strip_prefix("OPEN ").map(str::parse)
                && allowed
            {
                unsafe { openNotification(number) };
            }
        }
        unsafe { omaportalExit(0) }
    });
    unsafe { omaportalNotifications() };
    Ok(())
}

fn window_ids(id: &str, pid: &str) -> Result<(u32, i32)> {
    let ids = (id.parse()?, pid.parse()?);
    ensure!(ids.0 > 0 && ids.1 > 0, "Invalid window target");
    Ok(ids)
}

fn bitrate(raw: &str) -> Result<i32> {
    let rate = raw.parse()?;
    ensure!((1..=100).contains(&rate), "Invalid bitrate");
    Ok(rate)
}

fn dimensions(w: &str, h: &str, error: &str) -> Result<Size> {
    let size = Size(w.parse()?, h.parse()?);
    ensure!(size.valid(), "{error}");
    Ok(size)
}

fn parse_desktop_options(mode: &str, extras: &[&str]) -> Result<(bool, bool)> {
    ensure!(
        matches!(mode, "main" | "bench" | "virtual"),
        "Unknown display mode"
    );
    match extras {
        ["cursor2"] => Ok((false, false)),
        ["cursor2", sound @ ("audio" | "muted")] => Ok((true, *sound == "muted")),
        _ => bail!("Invalid stream options"),
    }
}

fn session(args: &[String]) -> Result<()> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    // Synthetic frames never need capture or input permission preflight.
    if let ["pattern", w, h, rate] = args.as_slice() {
        let Size(w, h) = dimensions(w, h, "Unsupported dimensions or bitrate")?;
        let rate = bitrate(rate)?;
        if env::var("OMAPORTAL_PATTERN_AUDIO").as_deref() == Ok("1") {
            unsafe { omaportalPatternAudio() };
        }
        unsafe { omaportalPattern(w, h, rate) };
        return Ok(());
    }
    let status = unsafe { omaportalStatus() };
    let out = OUTPUT.get().unwrap();
    let allowed = status & 2 != 0 && !out.view;
    match args.as_slice() {
        ["notifications"] => {
            ensure!(status & 4 != 0, "Enable Accessibility for omaportal");
            return notifications(!out.view);
        }
        _ if status & 1 == 0 => bail!("Enable Screen Recording for omaportal"),
        ["mirror", bid, rate, which @ ..] if matches!(which, [] | ["front"]) => {
            let bundle = std::ffi::CString::new(*bid)?;
            let front = !which.is_empty();
            unsafe { omaportalMirror(bundle.as_ptr(), bitrate(rate)?, allowed, front) };
        }
        ["window", id, pid, rate] => {
            let (id, pid) = window_ids(id, pid)?;
            unsafe { omaportalWindow(id, pid, bitrate(rate)?, allowed) };
        }
        [mode, w, h, rate, extras @ ..] => {
            let size = dimensions(w, h, "Unsupported dimensions or bitrate")?;
            return desktop(mode, size, bitrate(rate)?, extras, allowed);
        }
        _ => bail!("Expected mode width height Mbps"),
    }
    Ok(())
}

fn desktop(mode: &str, Size(w, h): Size, rate: i32, extras: &[&str], allowed: bool) -> Result<()> {
    let (audio, muted) = parse_desktop_options(mode, extras)?;
    unsafe {
        muteAudio(muted);
        omaportalStart(
            mode == "main",
            mode == "bench",
            w,
            h,
            rate,
            audio,
            allowed,
        )
    }
    Ok(())
}
pub fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [command] if command == "--share" => share(),
        // Somebody opened the app.
        [] => other_half("omaportal-launcher", &[]).unwrap_or_else(share),
        [command] if command == "--queries" => service::run(),
        [command, w, h] if command == "--desktop" => {
            let Size(w, h) = dimensions(w, h, "Invalid desktop size")?;
            ensure!(
                unsafe { omaportalDesktop(w, h) },
                "Could not keep omaportal desktop active"
            );
            Ok(())
        }
        [command, rest @ ..] if command == "--bridge" => bridge(rest),
        [path, version, access, rest @ ..] if version == "wire2" => {
            let socket = UnixStream::connect(path)?;
            service::check_peer(&socket)?;
            WIRE.set(socket).unwrap();
            ensure!(matches!(access.as_str(), "control" | "view"));
            let view = access == "view";
            Output::start(view)?;
            session(rest).inspect_err(|e| send(format!("ERROR {e}\n").as_bytes()))
        }
        _ => other_half("omaportal-viewer", &args)
            .unwrap_or_else(|| bail!("Expected a PORTAL2 worker request")),
    }
}

/// What others need to open windows of this Mac.
fn share() -> Result<()> {
    unsafe { omaportalSetup() };
    // A running process may still see the previous macOS privacy grant.
    let _ = service::retire();
    Ok(())
}

/// Goes on as a program that opens windows of other computers. None if this
/// is a build without them.
fn other_half(name: &str, args: &[String]) -> Option<Result<()>> {
    let program = env::current_exe().ok()?.with_file_name(name);
    program.is_file().then(|| {
        let error = process::Command::new(&program).args(args).exec();
        Err(error).with_context(|| format!("Could not start {}", program.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// The viewer's end of the connection that all tests share.
    fn peer() -> &'static UnixStream {
        static PEER: OnceLock<UnixStream> = OnceLock::new();
        PEER.get_or_init(|| {
            let (stream, peer) = UnixStream::pair().unwrap();
            for end in [&stream, &peer] {
                end.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            }
            WIRE.set(stream).unwrap();
            peer
        })
    }

    #[test]
    fn notifications_pass_as_they_are() {
        let mut peer = peer();
        let greeting = "NOTIFICATIONS 1\n";
        // More than a socket takes at once.
        let line = format!("{{\"text\":\"{}\"}}\n", "x".repeat(1 << 20));
        let expected = format!("{greeting}{line}");
        let mut got = vec![0; expected.len()];
        thread::scope(|scope| {
            scope.spawn(|| {
                let out = Output::new(true);
                out.send(greeting.as_bytes());
                out.send(line.as_bytes());
            });
            peer.read_exact(&mut got).unwrap();
        });
        assert!(got == expected.as_bytes());
    }

    #[test]
    fn reconnect_wakes_reader() {
        peer();
        let reader = thread::spawn(|| {
            let mut socket = WIRE.get().unwrap();
            socket.read(&mut [0]).unwrap()
        });

        omaportalReconnect();
        assert_eq!(reader.join().unwrap(), 0);
    }

    #[test]
    fn capture_arguments() {
        assert_eq!(window_ids("17", "34").unwrap(), (17, 34));
        for (id, pid) in [("0", "1"), ("1", "-1"), ("1", "0"), ("4294967296", "1")] {
            assert!(window_ids(id, pid).is_err());
        }
        for (raw, valid) in [("0", false), ("1", true), ("100", true), ("101", false)] {
            assert_eq!(bitrate(raw).is_ok(), valid);
        }
    }

    #[test]
    fn validated_dimensions() {
        assert_eq!(dimensions("640", "400", "invalid").unwrap(), Size(640, 400));
        for (w, h) in [
            ("639", "400"),
            ("640", "401"),
            ("4098", "400"),
            ("x", "400"),
        ] {
            assert!(dimensions(w, h, "invalid").is_err());
        }
    }

    #[test]
    fn rejected_presses_have_no_releases() {
        let mut input = Input {
            window: true,
            ..Input::default()
        };
        for down in [true, false] {
            for cmd in [
                Command::Key(17, down, false, 0),
                Command::Button(1, down, 1, 0),
            ] {
                input.apply(cmd, |_, _, state, _, _| {
                    assert_eq!(state, 1);
                    false
                });
            }
        }
        input.apply(Command::Reset, |_, _, _, _, _| {
            panic!("nothing was pressed")
        });
    }
    #[test]
    fn desktop_option_parsing() {
        assert_eq!(
            parse_desktop_options("main", &["cursor2", "audio"]).unwrap(),
            (true, false)
        );
        assert_eq!(
            parse_desktop_options("virtual", &["cursor2", "muted"]).unwrap(),
            (true, true)
        );
        assert_eq!(
            parse_desktop_options("bench", &["cursor2"]).unwrap(),
            (false, false)
        );
        for (mode, extras) in [
            ("main", &["cursor"][..]),
            ("main", &["cursor2", "audio", "extra"][..]),
            ("other", &["cursor2"][..]),
        ] {
            assert!(parse_desktop_options(mode, extras).is_err());
        }
    }

    #[test]
    fn release_once() {
        let mut input = Input::default();
        let mut events = Vec::new();
        for cmd in [
            Command::Key(55, true, false, 8),
            Command::Button(0, true, 1, 0),
            Command::Reset,
            Command::Reset,
        ] {
            input.apply(cmd, |kind, k, d, _, _| {
                events.push((kind, k, d));
                true
            });
        }
        assert_eq!(
            events,
            [(b'K', 55, 1), (b'B', 0, 1), (b'K', 55, 0), (b'B', 0, 0)]
        );
    }

    #[test]
    fn whoever_ends_it_lets_go() {
        let events = std::sync::Arc::<Mutex<Vec<_>>>::default();
        let log = events.clone();
        let hands = Hands {
            post: Box::new(move |kind, a, b, c, _| {
                log.lock().unwrap().push((kind, a, b, c));
                true
            }),
            input: Mutex::new(Some(Input::default())),
            over: AtomicBool::new(false),
        };
        let press = Command::Key(55, true, false, 0);
        hands.apply(press);
        // An app that hangs keeps the reader, but not for long.
        let reader = hands.input.lock().unwrap();
        hands.release(Duration::from_millis(20));
        drop(reader);
        assert_eq!(events.lock().unwrap().len(), 1);
        for _ in 0..2 {
            hands.release(Duration::ZERO);
            hands.apply(press);
        }
        assert_eq!(
            events.lock().unwrap()[1..],
            [(b'K', 55, 0, 0), (b'W', 0, 0, Phase::Rests as i32)]
        );
    }

    #[test]
    fn what_waits_does_not_hold_up_the_end() {
        let released = std::sync::Arc::new(AtomicBool::new(false));
        let last = released.clone();
        let hands = Hands {
            post: Box::new(move |_, _, down, _, _| {
                last.store(down == 0, Ordering::Relaxed);
                // Every key takes its time in an app that hangs.
                thread::sleep(Duration::from_millis(20));
                true
            }),
            input: Mutex::new(Some(Input::default())),
            over: AtomicBool::new(false),
        };
        let (began, begins) = std::sync::mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..50 {
                    hands.apply(Command::Key(55, true, false, 0));
                    let _ = began.send(());
                }
            });
            begins.recv().unwrap();
            hands.release(Duration::from_millis(200));
            assert!(released.load(Ordering::Relaxed));
        });
        assert!(released.load(Ordering::Relaxed));
    }

    #[test]
    fn gestures_end_with_their_viewer() {
        let scroll = |phase| Command::Wheel(3, 0, phase, 0);
        for (accepted, phases, ends) in [
            (true, &[Phase::Began, Phase::Moved][..], true),
            (true, &[Phase::Began, Phase::Ended][..], false),
            (true, &[Phase::Wheel][..], false),
            (false, &[Phase::Began, Phase::Moved][..], false),
        ] {
            let mut input = Input::default();
            for phase in phases {
                input.apply(scroll(*phase), |_, _, _, _, _| accepted);
            }
            let mut events = vec![];
            for _ in 0..2 {
                input.apply(Command::Reset, |kind, up, left, phase, _| {
                    events.push((kind, up, left, phase));
                    true
                });
            }
            let end = (b'W', 0, 0, Phase::Ended as i32);
            assert_eq!(events, vec![end; ends.into()], "{phases:?}");
        }
    }
}
