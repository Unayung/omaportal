use crate::clock::Tick;
mod apps;
mod audio;
mod clipboard;
mod controls;
mod display;
// Windows has other lists of files, knows nothing about fingers, and gets only one codec.
#[cfg_attr(windows, allow(dead_code))]
mod downloads;
mod errands;
mod front;
mod geometry;
mod keys;
mod links;
mod menu;
mod metrics;
mod offline;
mod options;
mod opus;
mod outbound;
mod overlay;
mod panel;
mod password;
mod picker;
#[cfg_attr(windows, allow(dead_code))]
mod scroll;
mod shortcuts;
mod stream;
mod style;
#[cfg_attr(target_os = "linux", path = "linux/mod.rs")]
#[cfg_attr(target_os = "macos", path = "mac/mod.rs")]
#[cfg_attr(windows, path = "windows/mod.rs")]
mod system;
mod typing;
#[cfg_attr(windows, allow(dead_code))]
mod video;

use crate::helper::{Said, reap_within};
use crate::local;
use crate::protocol::{Command, Scale, Size, WHOLE_PHONE};
use crate::trouble::{self, Kind, Trouble};
use crate::versions;
use anyhow::{Context, Result, ensure};
use apps::Window;
use controls::Controls;
use display::{Display, Sdl};
use errands::{ARRIVALS, PASTES};
use offline::{Choice, Offline};
use omaportal_session::{recent, system::attach};
use options::{Options, Target};
use overlay::Action;
pub use password::{PROMPT, ask as ask_password};
use std::{
    env,
    ffi::OsString,
    io::{self, BufReader},
    net::Shutdown,
    process::{self, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use stream::{Reported, Sender, Stream};
use system::selection::Selection;
pub use system::{arguments, chore};

/// Opening a window takes long enough by itself. Only a slower Mac needs one
/// that says so.
const EARLY: Duration = Duration::from_millis(500);

/// A program that explains itself on stderr.
struct Helper {
    child: process::Child,
    said: Said,
}
impl Helper {
    fn start(command: &mut process::Command) -> io::Result<Self> {
        let mut child = command.stderr(Stdio::piped()).spawn()?;
        let said = Said::listen(child.stderr.take().unwrap(), true);
        Ok(Self { child, said })
    }
    /// Gives it time to finish, but never hangs the launcher.
    fn end(self) -> (Option<i32>, String) {
        let code = reap_within(self.child, Duration::from_secs(1)).unwrap_or(None);
        (code, self.said.text())
    }
}

/// The ssh process of this attempt. The window can hang up at any time.
#[derive(Default)]
struct Line {
    ssh: Mutex<Option<Helper>>,
    cut: AtomicBool,
}
impl Line {
    fn dial(&self, mut command: process::Command) -> Result<local::Stream> {
        let (socket, child) = local::pair()?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        socket.set_read_timeout(Some(Duration::from_secs(20)))?;
        attach(&mut command, child)?;
        let mut ssh = self.ssh.lock().unwrap();
        ensure!(!self.cut.load(Ordering::Relaxed), "Cancelled");
        // Not an I/O error of the connection, so don't let it look like one.
        *ssh = Some(
            Helper::start(&mut command)
                .map_err(|e| anyhow::anyhow!("Could not start ssh: {e}"))?,
        );
        Ok(socket)
    }
    fn hang_up(&self) {
        let mut ssh = self.ssh.lock().unwrap();
        self.cut.store(true, Ordering::Relaxed);
        if let Some(ssh) = ssh.as_mut() {
            let _ = ssh.child.kill();
        }
    }
    fn end(&self) -> (Option<i32>, String) {
        let ssh = self.ssh.lock().unwrap().take();
        ssh.map_or((None, String::new()), Helper::end)
    }
}

pub fn run(args: Vec<OsString>) -> Result<()> {
    if args == ["--test"] {
        ensure!(keys::verify(), "Logical key mapping failed");
        video::verify()?;
        println!("This computer can show video.");
        return Ok(());
    }
    let args = args.into_iter().map(OsString::into_string);
    let args: Result<Vec<_>, _> = args.collect();
    let args = args.map_err(|arg| anyhow::anyhow!("Unreadable argument: {arg:?}"))?;
    let Some(mut o) = options::parse(args.iter().cloned())? else {
        return Ok(());
    };
    if let Some(bundle) = o.target.bundle()
        && !(o.bench || o.companion || o.floating)
    {
        // Without it, only the launcher has one row less.
        let _ = recent::opened(&o.machine, bundle);
    }
    if o.raise && o.target.bundle().is_some_and(|b| front::raise(&o.machine, b)) {
        return Ok(());
    }
    // The apps of a phone share one screen, so they share one window, too.
    if o.machine.is_phone()
        && let Some(app) = o.target.bundle()
        && front::raise(&o.machine, WHOLE_PHONE)
    {
        return o.machine.ask(&format!("open {app}")).map(drop);
    }
    system::introduce(&o, args);
    let sdl = Sdl::init(o.bench)?;
    if !o.bench && display::on_desktop() {
        style::follow();
    }
    let mut clipboard = Clipboard::default();
    // Nobody can bring a window to the front anymore while the clipboard ends.
    let _listener = front::listen(&o);
    let mut display = None;
    let mut offline = Offline::new(&o);
    let mut choice = Choice::Retry;
    // Nobody who just opened an app has to ask for the unlock again.
    let mut may_unlock = !o.companion && o.unlock_command().is_some();
    let mut seen = false;
    let mut tries = 0;
    let mut noted = None;
    let pictures = |display: &Option<Display>| display.as_ref().map_or(0, |d| d.pictures);
    loop {
        let (started, before) = (Instant::now(), pictures(&display));
        let result = match choice {
            Choice::Close => return Ok(()),
            Choice::Another => {
                process::Command::new(crate::settings::command())
                    .args(["launcher", "--windows", "--machine", &o.machine.selector()])
                    .spawn()?;
                return Ok(());
            }
            Choice::Unlock => {
                may_unlock = false;
                tries = 0;
                noted = None;
                unlock(&mut o, sdl.primary().ok(), &mut display, &mut offline)
            }
            Choice::Reopen | Choice::Retry | Choice::Terminal => {
                if choice == Choice::Reopen
                    && let Some(bundle) = o.target.bundle()
                {
                    o.target = Target::Pinned(bundle.to_owned());
                    let name = trouble::name(&o.machine.host);
                    offline.announce(o.label(), format!("Opening it on {name}…"));
                    noted = None;
                }
                let request = o.request(|| sdl.primary())?;
                session(&request, &mut o, &sdl, &mut display, &mut clipboard, &mut offline)
            }
        };
        // The last picture of an earlier attempt may still be there.
        if pictures(&display) > before {
            seen = true;
            noted = None;
        }
        let error = match result {
            Ok(None) => return Ok(()),
            Ok(Some(next)) => {
                choice = next;
                continue;
            }
            Err(error) => error,
        };
        // A companion comes back with its main window.
        let Some(problem) = error.downcast_ref::<Trouble>().cloned() else {
            return Err(error);
        };
        if o.bench || o.floating {
            return Err(error);
        }
        if started.elapsed().as_secs() > 15 {
            tries = 0;
        }
        // These are valid replies from a reachable computer. A dropped transport is
        // a hint to recheck the manager, never to repeat a launch.
        if tries == 0 && !matches!(problem.kind, Kind::Locked | Kind::Asleep | Kind::Empty) {
            o.machine.connection_lost();
        }
        if problem.kind == Kind::Locked && !seen && may_unlock {
            choice = Choice::Unlock;
            continue;
        }
        if display.is_none() && o.keeps_company() {
            display = Some(early(&o, &sdl)?);
        }
        let Some(d) = display.as_mut() else {
            return Err(error);
        };
        d.keyboard_grab(false);
        d.listen(false);
        // Otherwise, the same card is still up and its buttons keep working.
        if noted.as_ref() != Some(&problem) {
            crate::note_error(&problem.to_string());
            d.title(&o.label(), &problem.title(), true)?;
            offline.explain(&problem, &o);
        }
        // Ignore clicks queued during SSH teardown, before this offer appeared.
        if controls::discard_pending() {
            return Ok(());
        }
        choice = offline.wait(d, problem.delay(tries))?;
        tries += 1;
        noted = Some(problem);
    }
}

/// A window for what is on its way. It adapts once the Mac has answered.
fn early(o: &Options, sdl: &Sdl) -> Result<Display> {
    let size = match o.target {
        Target::Desktop => sdl.primary()?,
        _ if o.machine.is_phone() => Size(1178, 2556),
        _ => Size(2400, 1600),
    };
    let display = Display::new(
        size,
        !o.machine.settings.view_only,
        o.machine.settings.windowed,
        false,
        false,
        geometry::Geometry::for_app(o),
    )?;
    display.title(&o.label(), &o.machine.host, true)?;
    display.arrive(true);
    Ok(display)
}

/// Runs the optional external unlock hook while the window stays responsive.
fn unlock(
    o: &mut Options,
    size: Option<Size>,
    display: &mut Option<Display>,
    offline: &mut Offline,
) -> Result<Option<Choice>> {
    let Some(mut command) = o.unlock_command() else {
        return Ok(Some(Choice::Retry));
    };
    if let Some(Size(w, h)) = size {
        command.env("OMAPORTAL_UNLOCK_SIZE", format!("{w}x{h}"));
    }
    let host = &o.machine.host;
    let failed = |why: &str| Trouble::new(Kind::Unlock, host, why);
    offline.announce(format!("Unlocking {}…", trouble::name(host)), String::new());
    let mut helper = Helper::start(&mut command)
        .map_err(|e| failed(&format!("Could not run unlock command: {e}")))?;
    while helper.child.try_wait()?.is_none() {
        let Some(d) = display.as_mut() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        if offline.poll(d, "")? == Some(Choice::Close) {
            let _ = helper.child.kill();
            helper.end();
            return Ok(Some(Choice::Close));
        }
    }
    match helper.end() {
        (Some(0), _) => Ok(Some(Choice::Retry)),
        // Then the card for a locked Mac says so.
        (Some(code), _) if code == i32::from(trouble::SHARING_OFF) => {
            o.sharing_off = true;
            Ok(Some(Choice::Retry))
        }
        (code, said) => {
            let first = said.lines().find(|line| !line.trim().is_empty());
            let why = first.map_or_else(
                || code.map_or("It was stopped".into(), |c| format!("It failed with code {c}")),
                |line| line.strip_prefix("Error: ").unwrap_or(line).to_owned(),
            );
            Err(failed(&why).into())
        }
    }
}

fn connect_stream(request: &str, o: &Options, reconnect: bool, line: &Line) -> Result<local::Stream> {
    let access = if o.machine.settings.view_only {
        "view"
    } else {
        "control"
    };
    let ssh = |request: String| line.dial(o.machine.stream_ssh(&request, reconnect)?);
    let ssh_direct = || ssh(format!("wire2 {access} {request}"));
    if !o.quic() || !o.machine.try_udp() {
        return ssh_direct();
    }
    let Ok(caller) = crate::quic::Caller::new() else {
        return ssh_direct();
    };
    let caller = caller.knowing(o.machine.places());
    let ssh_sock = ssh(format!("{} wire2 {access} {request}", caller.prefix()?))?;
    match crate::quic::connect(caller, ssh_sock)? {
        crate::quic::ConnectOutcome::Quic(s) => {
            o.machine.note_udp(true);
            Ok(s)
        }
        crate::quic::ConnectOutcome::Silence(s) => {
            o.machine.note_udp(false);
            Ok(s)
        }
        crate::quic::ConnectOutcome::Fallback(s) => Ok(s),
        crate::quic::ConnectOutcome::NonQuic(line, ssh_sock) if line.starts_with("FAIL2 ") => {
            let (viewer_sock, mut writer) = local::pair()?;
            let _ = std::io::Write::write_all(&mut writer, line.as_bytes());
            drop(writer);
            let _ = ssh_sock.shutdown(Shutdown::Both);
            Ok(viewer_sock)
        }
        crate::quic::ConnectOutcome::NonQuic(_, ssh_sock) => {
            let _ = ssh_sock.shutdown(Shutdown::Both);
            line.end();
            eprintln!("The other computer does not support QUIC, falling back to SSH");
            ssh_direct()
        }
    }
}

/// What the Mac offers once it has answered.
struct Mirror {
    socket: local::Stream,
    reader: BufReader<local::Stream>,
    window: Option<Window>,
    size: Size,
    allowed: bool,
}
enum Answer {
    Mirror(Mirror),
    /// The app has several windows.
    Choose,
}

// Runs beside the window, which stays responsive.
fn call(request: &str, o: &Options, reconnect: bool, line: &Line) -> Result<Answer> {
    let socket = connect_stream(request, o, reconnect, line)?;
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut window = None;
    if let Target::Pinned(bundle) = &o.target {
        stream::check_pinned(&mut reader)?;
        window = apps::resolve(&o.machine, bundle, &mut reader)?;
        if window.is_none() {
            return Ok(Answer::Choose);
        }
    }
    let (size, allowed) = stream::greeting(&mut reader, o.machine.settings.view_only)?;
    crate::connection::client::limit_reads(&socket, None)?;
    Ok(Answer::Mirror(Mirror {
        socket,
        reader,
        window,
        size,
        allowed,
    }))
}

fn answer(
    request: &str,
    o: &Options,
    sdl: &Sdl,
    display: &mut Option<Display>,
    offline: &mut Offline,
    line: &Line,
) -> Result<std::result::Result<Answer, Choice>> {
    let (began, before) = (Instant::now(), Tick::now());
    let again = display.is_some();
    thread::scope(|scope| {
        let call = scope.spawn(|| call(request, o, again, line));
        let mut wait = || -> Result<Option<Choice>> {
            while !call.is_finished() {
                let Some(d) = display.as_mut() else {
                    if began.elapsed() >= EARLY && o.keeps_company() {
                        *display = Some(early(o, sdl)?);
                    } else {
                        thread::sleep(Duration::from_millis(5));
                    }
                    continue;
                };
                let note = offline.note(Some(Duration::ZERO));
                if let Some(choice) = offline.poll(d, &note)?
                    && choice != Choice::Retry
                {
                    return Ok(Some(choice));
                }
                let late = again && began.elapsed() >= Duration::from_secs(10);
                if late || Tick::now().resumed_since(before) {
                    return Err(io::Error::from(io::ErrorKind::TimedOut).into());
                }
            }
            Ok(None)
        };
        let waited = wait();
        if !matches!(waited, Ok(None)) {
            line.hang_up();
        }
        let answer = call.join().unwrap();
        match waited? {
            Some(choice) => Ok(Err(choice)),
            None => answer.map(Ok),
        }
    })
}

/// The transport only knows that it broke. Usually, ssh knows why.
fn explain(error: anyhow::Error, (code, said): (Option<i32>, String), host: &str) -> Trouble {
    if let Some(Reported { code, detail }) = error.downcast_ref() {
        return Trouble::told(host, code, detail);
    }
    if let Some(known) = error.downcast_ref::<Trouble>() {
        return known.clone();
    }
    if let Some(cause) = error.downcast_ref::<io::Error>() {
        use io::ErrorKind::*;
        let kind = match cause.kind() {
            TimedOut | WouldBlock => Kind::Silent,
            _ => Kind::Dropped,
        };
        return Trouble::ssh(host, code, &said)
            .unwrap_or_else(|| Trouble::new(kind, host, &cause.to_string()));
    }
    Trouble::new(Kind::Failed, host, &format!("{error:#}"))
}

// What was copied in a mirror outlives it.
#[derive(Default)]
struct Clipboard(Option<Arc<Selection>>);
impl Drop for Clipboard {
    fn drop(&mut self) {
        // The window is gone, but not what is here already.
        ARRIVALS.finish();
        if let Some(selection) = &self.0 {
            selection.hand_over();
        }
        PASTES.finish();
    }
}

fn session(
    request: &str,
    o: &mut Options,
    sdl: &Sdl,
    display: &mut Option<Display>,
    clipboard: &mut Clipboard,
    offline: &mut Offline,
) -> Result<Option<Choice>> {
    let synthetic = request.starts_with("pattern ")
        && env::var("OMAPORTAL_PATTERN_AUDIO").as_deref() == Ok("1")
        && env::var("SDL_AUDIO_DRIVER").as_deref() == Ok("dummy");
    let line = Line::default();
    let result = answer(request, o, sdl, display, offline, &line).and_then(|answer| match answer {
        Ok(Answer::Mirror(mirror)) => {
            let socket = mirror.socket.try_clone()?;
            let result = view(mirror, o, display, clipboard, synthetic);
            let _ = socket.shutdown(Shutdown::Both);
            // Saying goodbye takes a moment that nobody has to see.
            if result.is_ok() {
                *display = None;
            }
            result.map(|()| None)
        }
        Ok(Answer::Choose) => {
            let bundle = o.target.bundle().context("No app to choose from")?;
            process::Command::new(crate::settings::command())
                .args(o.launcher_args(bundle))
                .spawn()?;
            Ok(None)
        }
        Err(choice) => Ok(Some(choice)),
    });
    let ended = line.end();
    result.map_err(|error| explain(error, ended, &o.machine.host).into())
}
fn view(
    mirror: Mirror,
    o: &mut Options,
    slot: &mut Option<Display>,
    clipboard: &mut Clipboard,
    synthetic: bool,
) -> Result<()> {
    let started = Tick::now();
    let Mirror {
        socket,
        reader,
        window,
        size,
        allowed,
    } = mirror;
    // Reconnect to this exact window without launching the app again.
    if let Some(window) = window {
        o.target = Target::Window(window);
    }
    let settings = &o.machine.settings;
    let allowed = allowed && !settings.view_only;
    if !allowed && !o.bench && !settings.view_only {
        eprintln!("View only. Enable Accessibility for omaportal.")
    }
    let transfers = o.transfers(allowed);
    if transfers && clipboard.0.is_none() {
        clipboard.0 = Selection::open(&o.machine.id);
    }
    outbound::introduce(&socket)?;
    let tx = Sender::start(&socket, transfers, clipboard.0.clone())?;
    let stream = Stream::new(system::codec::wanted(settings.sharp));
    let mut frames = Frames::default();
    // The first picture is on its way. Have it ready by the time there is a
    // window to show it.
    let mut show = || {
        let settings = &o.machine.settings;
        let display = match slot {
            Some(d) => d,
            None => {
                let display = slot.insert(Display::new(
                    size,
                    allowed,
                    settings.windowed,
                    o.bench,
                    o.floating,
                    geometry::Geometry::for_app(o),
                )?);
                if !o.bench {
                    display.arrive(!o.companion && !o.floating);
                }
                display
            }
        };
        display.expect(size)?;
        let window = o.target.window();
        display.title(&o.label(), &o.machine.host, allowed)?;
        if let Some(target) = window {
            display.icon(&target.icon);
        }

        let audio = if o.bench && !synthetic {
            None
        } else {
            audio::Audio::open(
                &o.machine.id,
                settings.muted && !synthetic,
                window.map(|t| t.pid),
            )
            .inspect_err(|e| eprintln!("Audio unavailable: {e}"))
            .ok()
        };
        let audio_available = audio.is_some();
        let muted = settings.muted || !audio_available;
        if muted && !o.bench {
            tx.send(Command::Mute(true))?;
        }
        stream.play(audio);
        let mut controls = Controls::new(allowed, o, muted);
        let result = render(
            display,
            &mut controls,
            o,
            &stream,
            &tx,
            &mut frames,
            started,
        );
        display.keep_awake(false);
        // A missing playback device is temporary. Retry the user’s chosen state on reconnect.
        if !o.bench && audio_available {
            o.machine.settings.muted = controls.bar.muted;
        }
        o.used = std::mem::take(&mut controls.menu.used);
        if o.bench {
            eprintln!("Cursor updates: {}", display.changes);
        }
        result
    };
    let (result, stats) = thread::scope(|scope| {
        let worker = scope.spawn(|| stream.run(reader, &tx));
        let result = show();
        local::hang_up(&socket, || worker.is_finished());
        (result, worker.join().unwrap())
    });
    if let Some(start) = frames.start {
        let elapsed = start.elapsed().as_secs_f64();
        eprintln!(
            "{:.1} decoded fps, {:.1} presented fps, {:.1} Mbps",
            stats.decoded as f64 / elapsed,
            frames.count as f64 / elapsed,
            stats.bytes as f64 * 8e-6 / elapsed
        );
    }
    if o.bench {
        eprintln!(
            "wire={} presented={} {}",
            crate::protocol::wire::CAPS,
            frames.count,
            stream.telemetry(&tx)
        );
    }
    result
}

#[derive(Default)]
struct Frames {
    count: u64,
    start: Option<Instant>,
}

// Wayland can leave the window at its creation size until the first buffer
// is committed. Never resize a Mac app to that provisional geometry.
struct Resize {
    /// What the other side knows. A window gets its first size even if it has that already,
    /// because only then nothing else changes it over there.
    requested: Option<(Size, Scale)>,
    waiting_for_frame: bool,
    pending: Option<Instant>,
}

impl Resize {
    fn new(size: Size, window: bool, now: Instant) -> Self {
        Self {
            requested: (!window).then_some((size, Scale::TWO)),
            waiting_for_frame: window,
            pending: (!window).then_some(now),
        }
    }

    fn poll(
        &mut self,
        now: Instant,
        presented: bool,
        changed: bool,
        window: impl FnOnce() -> (Size, Scale),
    ) -> Option<(Size, Scale)> {
        if self.waiting_for_frame {
            if !presented {
                return None;
            }
            self.waiting_for_frame = false;
            self.pending = Some(now);
        } else if changed {
            self.pending = Some(now);
        }
        if now.duration_since(self.pending?) < Duration::from_millis(180) {
            return None;
        }
        self.pending = None;
        let (pixels, scale) = window();
        let size = pixels.fit()?;
        // As many points as in any other window of this size, whatever the picture has.
        let wanted = (size, scale.resized(pixels.0, size.0));
        if self.requested.replace(wanted) == Some(wanted) {
            return None;
        }
        Some(wanted)
    }
}

fn render(
    d: &mut Display,
    c: &mut Controls,
    o: &mut Options,
    stream: &Stream,
    tx: &Sender,
    frames: &mut Frames,
    mut tick: Tick,
) -> Result<()> {
    let mut metrics = metrics::Metrics::new(&o.machine.id);
    let connected = Instant::now();
    let mut last = connected;
    let follows = o.follows() && (!c.bar.app || c.allowed);
    let mut resize = (follows || d.geometry.is_some())
        .then(|| Resize::new(d.size, o.target.window().is_some(), connected));
    let mut spawned: Vec<process::Child> = Vec::new();
    if c.allowed && tx.transfers() {
        d.allow_drags();
    }
    if c.allowed && !o.bench {
        d.listen_for_scrolls();
    }
    loop {
        spawned.retain_mut(|child| child.try_wait().ok().flatten().is_none());
        // It ends here, also while the picture moves.
        let dragging = d.follow_drags();
        let timeout = if last.elapsed().as_millis() < 150 || dragging || c.scrolling() {
            8
        } else {
            100
        };
        let event = controls::wait_event(timeout);
        // On Linux Instant excludes suspended time. Discard pre-suspend
        // channels even when the SSH master hasn't yet noticed the roam.
        let next = Tick::now();
        if !o.bench && next.resumed_since(tick) {
            return Err(io::Error::new(io::ErrorKind::ConnectionReset, "Laptop resumed").into());
        }
        tick = next;
        let update = stream.take();
        if update.closed {
            return Ok(());
        }
        if let Some(e) = update.error {
            return Err(e.context("Stream ended unexpectedly"));
        }
        // No clicks, keys or transfers until a new frame has replaced the
        // reconnect UI. Check for suspend before dispatching the waking event.
        let mut change = if frames.start.is_none() {
            if event.is_some_and(controls::closes) {
                return Ok(());
            }
            controls::Change::default()
        } else {
            c.dispatch(d, tx, event)?
        };
        match change.action {
            Some(Action::Disconnect) => {
                if o.floating && c.allowed {
                    let _ = tx.send(Command::Close);
                    thread::sleep(Duration::from_millis(40));
                }
                return Ok(());
            }
            Some(Action::Mute) => {
                if let Some(muted) = stream.toggle_audio() {
                    c.bar.muted = muted;
                    tx.send(Command::Mute(muted))?;
                }
            }
            _ => {}
        }
        for child in update.children {
            match o.companion_command(&child).and_then(|mut cmd| {
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .map_err(Into::into)
            }) {
                Ok(proc) => spawned.push(proc),
                Err(e) => eprintln!("Could not open companion window {}: {e}", child.id),
            }
        }
        let now = Instant::now();
        change.repaint |= style::changed();
        if let Some(blocked) = update.blocked {
            change.repaint |= c.set_blocked(blocked);
        }
        if let Some(on) = update.awake {
            d.keep_awake(on);
        }
        // It keeps that name if the connection breaks.
        if let Some(title) = update.title
            && let Target::Window(window) = &mut o.target
        {
            window.title = title;
            d.title(&window.label(), &o.machine.host, c.allowed)?;
        }
        if let Some(host) = update.host
            && o.keeps_company()
        {
            versions::tell(&o.machine, &host);
        }
        if let Some(caret) = update.caret {
            change.repaint |= c.set_caret(d, caret);
        }
        if let Some(files) = update.files {
            c.drag_files(d, tx, files)?;
        }
        for link in update.links {
            change.repaint |= c.open_link(tx, &link)?;
        }
        for part in update.menu {
            change.repaint |= c.menu.add(part);
        }
        d.update_cursor(update.cursor, c.local_cursor, o.machine.settings.cursor);
        let new_frame = update.frame.is_some();
        if let Some(frame) = update.frame {
            d.upload(frame)?;
            frames.start.get_or_insert(now);
            frames.count += 1;
            last = now;
            change.repaint = true;
        }
        if change.repaint && frames.count > 0 {
            d.present((!o.bench).then(|| c.overlays()))?;
            if new_frame {
                if frames.count == 1 && controls::discard_pending() {
                    return Ok(());
                }
                if frames.count == 1 && !o.bench {
                    eprintln!(
                        "First frame presented after {} ms of viewer setup",
                        connected.elapsed().as_millis()
                    );
                }
                tx.presented(update.geometry);
            }
        }
        if let Some(resize) = &mut resize
            && let Some((size, scale)) =
                resize.poll(Instant::now(), frames.count > 0, change.resized, || {
                    d.remember_size();
                    (d.pixels(), d.scale())
                })
            && follows
        {
            tx.send(Command::Resize(size, scale))?;
        }
        if let Some(m) = &mut metrics {
            m.sample(frames.count, stream.bytes(), || stream.telemetry(tx));
        }
        match frames.start {
            // It has answered, so that isn't what is wrong.
            None if connected.elapsed().as_secs() > 12 => {
                return Err(Trouble::new(Kind::Blank, &o.machine.host, "").into());
            }
            Some(t) if o.bench && t.elapsed().as_secs() >= 10 => {
                ensure!(
                    frames.count as f64 / t.elapsed().as_secs_f64() >= 30.,
                    "Below 30 fps"
                );
                return Ok(());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_why_there_is_no_mirror() {
        let kind = |wire: &str, code, said: &str| {
            let error = stream::greeting(&mut wire.as_bytes(), false).unwrap_err();
            explain(error, (code, said.into()), "m5").kind
        };
        for (wire, expected) in [
            ("", Kind::Dropped),
            ("PORTAL2 32", Kind::Dropped),
            ("PORTAL2 32\n", Kind::Failed),
            (&"X".repeat(512), Kind::Failed),
            ("FAIL2 asleep macOS could not start display capture.\n", Kind::Asleep),
            ("FAIL2 locked Wake and unlock the Mac\n", Kind::Locked),
            ("FAIL2 asleep Wake and unlock the Mac\n", Kind::Asleep),
            ("FAIL2 failed User stopped capture.\n", Kind::Other),
            ("FAIL2 failed Mac display is asleep\n", Kind::Other),
            ("FAIL2 failed Window no longer available.\n", Kind::Closed),
            ("zsh: welcome\n", Kind::Other),
        ] {
            assert_eq!(kind(wire, Some(255), ""), expected, "{wire}");
        }
        let odd = stream::greeting(&mut "FAIL2 failed A\0B\n".as_bytes(), false).unwrap_err();
        assert_eq!(explain(odd, (None, String::new()), "m5").hint(), "A B");
        // ssh knows more than that the line went dead, but not more than the Mac.
        let ssh = "ssh: connect to host m5 port 22: No route to host";
        assert_eq!(kind("", Some(255), ssh), Kind::Silent);
        assert_eq!(kind("FAIL2 locked now\n", Some(255), ssh), Kind::Locked);
        let late = io::Error::from(io::ErrorKind::TimedOut).into();
        assert_eq!(explain(late, (None, String::new()), "m5").kind, Kind::Silent);
        // What is known already stays, whatever ssh says as it hangs up.
        let blank = Trouble::new(Kind::Blank, "m5", "");
        assert_eq!(explain(blank.clone().into(), (Some(255), ssh.into()), "m5"), blank);
        let local = anyhow::anyhow!("Could not start ssh: not found");
        let local = explain(local, (None, String::new()), "m5");
        assert_eq!(local.hint(), "Could not start ssh: not found");
    }

    #[test]
    fn a_helper_is_heard_and_can_be_cut_off() -> Result<()> {
        use omaportal_session::system::shell;
        let mut helper = Helper::start(&mut shell(
            "echo one >&2; echo two >&2; exit 7",
            r#"[Console]::Error.Write("one`ntwo`n"); exit 7"#,
        ))?;
        // Some shells take a while to start.
        helper.child.wait()?;
        assert_eq!(helper.end(), (Some(7), "one\ntwo\n".into()));
        let line = Line::default();
        let mut socket = line.dial(shell(
            "printf hi; exec sleep 30",
            "[Console]::Out.Write('hi'); Start-Sleep 30",
        ))?;
        let mut greeting = [0; 2];
        io::Read::read_exact(&mut socket, &mut greeting)?;
        line.hang_up();
        assert_eq!(io::Read::read(&mut socket, &mut greeting)?, 0);
        assert_eq!(line.end().1, "");
        // Nothing dials again after that, such as a fallback on its way.
        assert!(line.dial(shell("true", "")).is_err());
        Ok(())
    }

    #[test]
    fn mirror_waits_for_first_present_and_configure() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let original = Size(2850, 1778);
        let mut resize = Resize::new(original, true, start);
        let provisional = || panic!("sampled before the tiled size settled");
        assert_eq!(resize.poll(at(300), false, true, provisional), None);
        assert_eq!(resize.poll(at(520), false, false, provisional), None);
        assert_eq!(resize.poll(at(550), true, false, provisional), None);
        assert_eq!(resize.poll(at(630), true, true, provisional), None);
        assert_eq!(resize.poll(at(750), true, false, provisional), None);
        // It has that size already, but doesn't know that it has to stay.
        let odd = || (Size(2851, 1779), Scale::TWO);
        assert_eq!(
            resize.poll(at(810), true, false, odd),
            Some((original, Scale::TWO))
        );

        // A later drag still follows the final size exactly once.
        assert_eq!(resize.poll(at(900), true, true, provisional), None);
        assert_eq!(resize.poll(at(1020), true, true, provisional), None);
        assert_eq!(
            resize.poll(at(1200), true, false, || (Size(1601, 901), Scale::TWO)),
            Some((Size(1600, 900), Scale::TWO))
        );
        assert_eq!(resize.poll(at(1500), true, false, provisional), None);

        // The same pixels are more points on another screen.
        assert_eq!(resize.poll(at(1600), true, true, provisional), None);
        assert_eq!(
            resize.poll(at(1800), true, false, || (Size(1601, 901), Scale(150))),
            Some((Size(1600, 900), Scale(150)))
        );
        // Neither the largest nor the smallest pictures change how many there are.
        for (pixels, wanted) in [
            (Size(5120, 2880), (Size(4096, 2304), Scale(192))),
            (Size(480, 300), (Size(640, 400), Scale(320))),
        ] {
            resize.pending = Some(start);
            let poll = resize.poll(at(2000), true, false, || (pixels, Scale::TWO));
            assert_eq!(poll, Some(wanted));
        }
    }

    #[test]
    fn mirror_without_configure_and_virtual_display_still_resize() {
        let start = Instant::now();
        let later = start + Duration::from_millis(180);
        let mut mirror = Resize::new(Size(1416, 1778), true, start);
        let window = || (Size(2850, 1778), Scale::TWO);
        assert_eq!(mirror.poll(start, true, false, window), None);
        assert_eq!(mirror.poll(later, true, false, window), Some(window()));
        let mut desktop = Resize::new(Size(1280, 800), false, start);
        assert_eq!(desktop.poll(later, false, false, window), Some(window()));
    }
}
