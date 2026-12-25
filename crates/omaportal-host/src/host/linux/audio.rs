//! The sound of the app that the viewer sees, or of everything here. PipeWire lets a
//! program listen to each stream of another one, and so does PulseAudio. The tools
//! that come with them do it, one for every stream. Without them, there is no sound.
use super::super::media;
use anyhow::{Context, Result, ensure};
use opusic_sys::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry},
    fs,
    io::{BufRead, BufReader, Read},
    os::unix::process::CommandExt,
    process::{Child, ChildStdout, Command, Stdio},
    ptr::NonNull,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const RATE: i32 = 48_000;
/// What a packet has for each ear, which is 20 ms.
const FRAMES: usize = 960;
type Frame = [f32; 2];

/// A stream that brings nothing for this long has stopped. Others don't wait for it.
const LATE: Duration = Duration::from_millis(60);
/// Packets that may wait, and how many are left when there are more.
const FULL: usize = 4;
const LEFT: usize = 2;
/// After so many silent packets, there is nothing to send until the next sound.
const QUIET: usize = 10;
/// Until the next try after the sound server ended, and when it is still away later.
const AGAIN: Duration = Duration::from_secs(3);
const LONGEST: Duration = Duration::from_secs(60);

/// The app's process, or zero for everything.
static APP: AtomicI32 = AtomicI32::new(0);
static MUTED: AtomicBool = AtomicBool::new(false);
/// Tells the listener that something has changed.
static WAKE: Mutex<Option<Sender<()>>> = Mutex::new(None);
static MIX: Mutex<Option<Mix>> = Mutex::new(None);

fn wake() {
    if let Some(wake) = &*WAKE.lock().unwrap() {
        let _ = wake.send(());
    }
}

pub fn mute(muted: bool) {
    if MUTED.swap(muted, Relaxed) != muted {
        wake();
    }
}

/// Another window took the place of the first, maybe of another app.
pub fn follow(app: i32) {
    if APP.swap(app, Relaxed) != app {
        wake();
    }
}

pub fn start(app: i32) {
    APP.store(app, Relaxed);
    thread::spawn(|| {
        if let Err(error) = listen() {
            eprintln!("The sound stays here: {error}");
        }
    });
}

/// These end with the thread that starts them, and so with this process.
fn tool(name: &str, args: &[&str]) -> Command {
    let mut command = Command::new(name);
    command.args(args).env("LC_ALL", "C");
    command.stdin(Stdio::null()).stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        })
    };
    command
}

fn ask(args: &[&str]) -> Result<Vec<u8>> {
    let answer = tool("pactl", args).output()?;
    ensure!(answer.status.success(), "There is no sound server");
    Ok(answer.stdout)
}

fn listen() -> Result<()> {
    *MIX.lock().unwrap() = Some(Mix::new()?);
    let mut pause = AGAIN;
    loop {
        let (wake, news) = mpsc::channel();
        *WAKE.lock().unwrap() = Some(wake.clone());
        let mut events = tool("pactl", &["subscribe"]);
        let mut events = events.stdout(Stdio::piped()).spawn().context("pactl")?;
        let lines = BufReader::new(events.stdout.take().unwrap()).lines();
        thread::spawn(move || {
            let mut lines = lines.map_while(Result::ok);
            while lines.any(|line| matters(&line)) {
                let _ = wake.send(());
            }
            // It ended, and the next question finds out.
            let _ = wake.send(());
        });
        let mut streams = Streams::default();
        while streams.update().is_ok() && events.try_wait()?.is_none() {
            pause = AGAIN;
            wait(&news);
        }
        drop(streams);
        let _ = events.kill();
        let _ = events.wait();
        thread::sleep(pause);
        pause = (pause * 2).min(LONGEST);
    }
}

/// Most things come with others.
fn wait(news: &Receiver<()>) {
    if news.recv().is_ok() {
        thread::sleep(Duration::from_millis(20));
        while news.try_recv().is_ok() {}
    }
}

/// Whether this line is about what can be heard, and not only about how loud it is.
fn matters(event: &str) -> bool {
    match event.split_once(" on ") {
        Some((_, of)) if of.starts_with("server") => true,
        Some((what, of)) => of.starts_with("sink") && !what.contains("change"),
        None => false,
    }
}

/// Each that is being listened to, by what `parec` calls it.
#[derive(Default)]
struct Streams(BTreeMap<String, Child>);

impl Streams {
    fn update(&mut self) -> Result<()> {
        let wanted = if MUTED.load(Relaxed) {
            BTreeSet::new()
        } else {
            wanted()?
        };
        self.0.retain(|name, child| {
            // It may have ended by itself, and starts again below.
            let stays = wanted.contains(name) && matches!(child.try_wait(), Ok(None));
            if !stays {
                end(name, child);
            }
            stays
        });
        for name in wanted {
            let Entry::Vacant(place) = self.0.entry(name) else {
                continue;
            };
            let name = place.key().clone();
            let format = [
                "--raw",
                "--format=float32le",
                "--rate=48000",
                "--channels=2",
            ];
            let mut listener = tool("parec", &format);
            listener.args(["--latency-msec=10", "--client-name=Omaportal", &name]);
            let mut child = listener.stdout(Stdio::piped()).spawn().context("parec")?;
            let pcm = child.stdout.take().unwrap();
            thread::spawn(move || hear(&name, pcm));
            place.insert(child);
        }
        Ok(())
    }
}
impl Drop for Streams {
    fn drop(&mut self) {
        for (name, child) in &mut self.0 {
            end(name, child);
        }
    }
}

fn end(name: &str, child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
    if let Some(mix) = &mut *MIX.lock().unwrap() {
        mix.streams.remove(name);
    }
}

fn wanted() -> Result<BTreeSet<String>> {
    let app = APP.load(Relaxed);
    if app == 0 {
        let speaker = String::from_utf8(ask(&["get-default-sink"])?)?;
        return Ok([format!("--device={}.monitor", speaker.trim())].into());
    }
    let list = |of| {
        Ok::<Value, anyhow::Error>(serde_json::from_slice(&ask(&["-f", "json", "list", of])?)?)
    };
    let (streams, programs) = (list("sink-inputs")?, list("clients")?);
    Ok(own(&streams, &programs, |process| belongs(process, app)))
}

/// The streams of these processes.
fn own(streams: &Value, programs: &Value, ours: impl Fn(i32) -> bool) -> BTreeSet<String> {
    let each = |list: &Value| list.as_array().cloned().unwrap_or_default();
    // The numbers of things are numbers, and those of others are text.
    let same =
        |a: &Value, b: &Value| a.to_string().trim_matches('"') == b.to_string().trim_matches('"');
    let process = |of: &Value| {
        let process = of["properties"]["application.process.id"].as_str();
        process.and_then(|process| process.parse::<i32>().ok())
    };
    let programs = each(programs);
    let of = |stream: &Value| {
        let program = || {
            programs
                .iter()
                .find(|p| same(&p["index"], &stream["client"]))
        };
        process(stream).or_else(|| process(program()?))
    };
    each(streams)
        .iter()
        .filter(|stream| of(stream).is_some_and(&ours))
        .map(|stream| format!("--monitor-stream={}", stream["index"]))
        .collect()
}

/// Whether the app has started this process, or systemd has started both as one app.
/// Browsers leave the sound to a helper, and a terminal to whatever runs inside.
fn belongs(process: i32, app: i32) -> bool {
    let parent = |process: i32| {
        // The name of a program can have any sign in it, even a parenthesis.
        let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        stat.rsplit_once(") ")?.1.split(' ').nth(1)?.parse().ok()
    };
    let mut above = std::iter::successors(Some(process), |process| parent(*process));
    if above.by_ref().take(64).any(|process| process == app) {
        return true;
    }
    let unit = |process: i32| {
        let group = fs::read_to_string(format!("/proc/{process}/cgroup")).ok()?;
        let unit = group.trim_end().rsplit('/').next()?.to_owned();
        unit.starts_with("app-").then_some(unit)
    };
    unit(process).is_some_and(|own| unit(app) == Some(own))
}

/// Passes on what one stream says.
fn hear(name: &str, mut pcm: ChildStdout) {
    let mut bytes = [0; 1 << 13];
    let mut filled = 0;
    while let Ok(count @ 1..) = pcm.read(&mut bytes[filled..]) {
        filled += count;
        let (frames, rest) = bytes[..filled].as_chunks::<8>();
        let frames = frames.iter().map(|frame| {
            let ear = |i: usize| f32::from_le_bytes(frame[i..i + 4].try_into().unwrap());
            [ear(0), ear(4)]
        });
        let rest = rest.len();
        if let Some(mix) = &mut *MIX.lock().unwrap() {
            mix.push(name, frames, Instant::now());
        }
        bytes.copy_within(filled - rest..filled, 0);
        filled = rest;
    }
}

struct Stream {
    waiting: VecDeque<Frame>,
    heard: Instant,
}

/// All streams together.
struct Mix {
    streams: BTreeMap<String, Stream>,
    encoder: Encoder,
    silent: usize,
}
impl Mix {
    fn new() -> Result<Self> {
        Ok(Self {
            streams: BTreeMap::new(),
            encoder: Encoder::new()?,
            silent: 0,
        })
    }

    fn push(&mut self, name: &str, frames: impl Iterator<Item = Frame>, now: Instant) {
        let new = || Stream {
            waiting: VecDeque::new(),
            heard: now,
        };
        let stream = self.streams.entry(name.to_owned()).or_insert_with(new);
        stream.waiting.extend(frames);
        stream.heard = now;
        if stream.waiting.len() > FULL * FRAMES {
            stream.waiting.drain(..stream.waiting.len() - LEFT * FRAMES);
        }
        while let Some(frames) = self.next(now) {
            let silent = frames.iter().all(|frame| *frame == [0.; 2]);
            self.silent = if silent { self.silent + 1 } else { 0 };
            if self.silent <= QUIET {
                let packet = self.encoder.encode(&frames);
                media(&packet, time(), 0, true);
            }
        }
    }

    /// The next packet, once everyone who isn't silent has a part in it.
    fn next(&mut self, now: Instant) -> Option<[Frame; FRAMES]> {
        let ready = |stream: &Stream| stream.waiting.len() >= FRAMES;
        let comes = |stream: &Stream| now.duration_since(stream.heard) < LATE;
        let mut all = self.streams.values();
        if !all.clone().any(ready) || all.any(|stream| !ready(stream) && comes(stream)) {
            return None;
        }
        let mut mixed = [[0.; 2]; FRAMES];
        for stream in self.streams.values_mut() {
            let count = stream.waiting.len().min(FRAMES);
            for (sum, frame) in mixed.iter_mut().zip(stream.waiting.drain(..count)) {
                *sum = [sum[0] + frame[0], sum[1] + frame[1]];
            }
        }
        Some(mixed)
    }
}

/// When a packet that is full now began, on the clock of the pictures.
fn time() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    (now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000).saturating_sub(20_000)
}

struct Encoder(NonNull<OpusEncoder>);
// It has no ties to a thread, and only one at a time can use it.
unsafe impl Send for Encoder {}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}
impl Encoder {
    fn new() -> Result<Self> {
        let mut error = OPUS_OK;
        let kind = OPUS_APPLICATION_RESTRICTED_LOWDELAY;
        let encoder = unsafe { opus_encoder_create(RATE, 2, kind, &mut error) };
        let encoder = NonNull::new(encoder).filter(|_| error == OPUS_OK);
        let encoder = Self(encoder.context("There is no encoder for sound")?);
        for (what, value) in [
            (OPUS_SET_BITRATE_REQUEST, 192_000),
            (OPUS_SET_COMPLEXITY_REQUEST, 9),
        ] {
            let set = unsafe { opus_encoder_ctl(encoder.0.as_ptr(), what, value) };
            ensure!(set == OPUS_OK, "The encoder for sound refuses its settings");
        }
        Ok(encoder)
    }
    /// Empty if something went wrong.
    fn encode(&mut self, frames: &[Frame; FRAMES]) -> Vec<u8> {
        let mut packet = vec![0; 1275];
        let samples = frames.as_flattened().as_ptr();
        let room = packet.len() as i32;
        let size = unsafe {
            opus_encode_float(
                self.0.as_ptr(),
                samples,
                FRAMES as i32,
                packet.as_mut_ptr(),
                room,
            )
        };
        packet.truncate(size.max(0) as usize);
        packet
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_that_matter() {
        assert!(matters("Event 'new' on sink-input #345"));
        assert!(matters("Event 'remove' on sink #3"));
        assert!(matters("Event 'change' on server #0"));
        assert!(!matters("Event 'change' on sink-input #345"));
        assert!(!matters("Event 'new' on client #9"));
        assert!(!matters("Event 'new' on source-output #9"));
    }

    #[test]
    fn streams_of_an_app() {
        let process = |id: &str| json!({"application.process.id": id});
        let streams = json!([
            {"index": 51, "client": "50", "properties": {}},
            {"index": 52, "client": "49", "properties": process("7")},
            {"index": 53, "client": "48", "properties": process("8")},
            {"index": 54, "client": "47", "properties": {}},
        ]);
        let programs = json!([
            {"index": 50, "properties": process("7")},
            {"index": 47, "properties": {}},
        ]);
        let own = own(&streams, &programs, |process| process == 7);
        assert_eq!(
            own,
            ["--monitor-stream=51", "--monitor-stream=52"]
                .map(String::from)
                .into()
        );
    }

    #[test]
    fn helpers_belong_to_their_app() {
        let app = std::process::id() as i32;
        let mut helper = tool("sleep", &["9"]).spawn().unwrap();
        assert!(belongs(helper.id() as i32, app) && belongs(app, app));
        assert!(!belongs(app, helper.id() as i32));
        helper.kill().unwrap();
        helper.wait().unwrap();
    }

    fn mix() -> Mix {
        Mix::new().unwrap()
    }
    fn add(mix: &mut Mix, name: &str, value: f32, frames: usize, heard: Instant) {
        let new = || Stream {
            waiting: VecDeque::new(),
            heard,
        };
        let stream = mix.streams.entry(name.into()).or_insert_with(new);
        stream.waiting.extend(vec![[value, -value]; frames]);
        stream.heard = heard;
    }

    #[test]
    fn streams_come_together() {
        let (mut mix, now) = (mix(), Instant::now());
        assert!(mix.next(now).is_none());
        add(&mut mix, "a", 0.5, FRAMES, now);
        add(&mut mix, "b", 0.25, 100, now);
        // The rest of the second one is on its way.
        assert!(mix.next(now).is_none());
        add(&mut mix, "b", 0.25, FRAMES, now);
        assert_eq!(mix.next(now).unwrap(), [[0.75, -0.75]; FRAMES]);
        assert_eq!(mix.streams["b"].waiting.len(), 100);
        // It stopped. What it has left still counts.
        let later = now + LATE;
        add(&mut mix, "a", 0.5, FRAMES, later);
        let last = mix.next(later).unwrap();
        assert_eq!((last[99], last[100]), ([0.75, -0.75], [0.5, -0.5]));
        assert!(mix.next(later).is_none());
    }

    #[test]
    fn packets_have_sound_in_them() {
        let mut encoder = Encoder::new().unwrap();
        let wave = |i: usize| (i as f32 / 20.).sin() * 0.5;
        let frames = std::array::from_fn(|i| [wave(i), wave(i)]);
        let packet = encoder.encode(&frames);
        assert!((100..=1275).contains(&packet.len()), "{}", packet.len());
        let silence = encoder.encode(&[[0.; 2]; FRAMES]);
        assert!(!silence.is_empty());
    }
}
