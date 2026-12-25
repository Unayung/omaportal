//! Sends the newest picture whenever the viewer can take one. Older ones that it
//! had no time for are never sent, so whatever happens shows as soon as it can.
use super::{
    super::{media, output::Feedback},
    encoder::Encoder,
    picture::{Picture, Screen},
    rate::{self, Blur, CREDITS, Rate},
};
use anyhow::{Result, bail};
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    thread,
    time::{Duration, Instant},
};

pub type Pixels = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A picture that the compositor just made.
pub struct Shot {
    pub pixels: Pixels,
    pub stride: usize,
    pub width: usize,
    pub height: usize,
    pub time_us: u64,
    /// The mapping of the pointer that it was taken with.
    pub geometry: u64,
}

struct State {
    next: Option<Shot>,
    credits: usize,
    rate: Rate,
}
struct Video {
    state: Mutex<State>,
    changed: Condvar,
    ceiling: i32,
}
static VIDEO: OnceLock<Video> = OnceLock::new();

/// A viewer that takes this long for an answer won't give one.
const PATIENCE: Duration = Duration::from_secs(5);
/// Two pictures within this time are a motion.
const MOTION_US: u64 = 50_000;
/// What moved comes again in better quality once it rests.
const AGAIN: Duration = Duration::from_millis(50);
const REPEATS: u32 = 10;

/// What a picture without anything new may take.
fn tiny(width: usize, height: usize) -> usize {
    512 + width * height / 1024
}

/// Begins to send what arrives in `show`. Once it can't go on, `over` hears why.
pub fn start(mbps: i32, over: impl FnOnce(anyhow::Error) + Send + 'static) {
    let video = VIDEO.get_or_init(|| Video {
        state: Mutex::new(State {
            next: None,
            credits: CREDITS,
            rate: Rate::new(mbps),
        }),
        changed: Condvar::new(),
        ceiling: mbps,
    });
    thread::spawn(move || {
        let Err(error) = Sender::new(video).run(&mut |bytes, time_us, geometry| {
            media(bytes, time_us, geometry, false);
        });
        over(error);
    });
}

/// Replaces the picture that is still waiting.
pub fn show(shot: Shot) {
    if let Some(video) = VIDEO.get() {
        video.state().next = Some(shot);
        video.changed.notify_all();
    }
}

pub fn acknowledge(f: Feedback) {
    if let Some(video) = VIDEO.get() {
        let mut state = video.state();
        // The viewer may only confirm what it got.
        if state.credits < CREDITS {
            state.credits += 1;
            let now = seconds();
            state.rate.observe(now, f);
            video.changed.notify_all();
        }
    }
}

fn seconds() -> f64 {
    static BEGIN: OnceLock<Instant> = OnceLock::new();
    // Zero stands for never.
    1. + BEGIN.get_or_init(Instant::now).elapsed().as_secs_f64()
}

impl Video {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

struct Sender<'a> {
    video: &'a Video,
    encoder: Option<Encoder>,
    picture: Picture,
    blur: Blur,
    /// The last picture as it was, to send it again.
    kept: Option<Shot>,
    repeats: u32,
    /// How many of the last pictures in a row were tiny.
    tiny: u32,
    sent: f64,
    time_us: u64,
}
enum Next {
    New(Shot, Rate),
    Again(Rate),
}
impl<'a> Sender<'a> {
    fn new(video: &'a Video) -> Self {
        Self {
            video,
            encoder: None,
            picture: Picture::default(),
            blur: Blur::default(),
            kept: None,
            repeats: 0,
            tiny: 0,
            sent: 0.,
            time_us: 0,
        }
    }

    fn run(&mut self, send: &mut impl FnMut(&[u8], u64, u64)) -> Result<std::convert::Infallible> {
        loop {
            match self.next()? {
                Next::New(shot, rate) => self.show(shot, rate, send)?,
                Next::Again(rate) => self.repeat(rate, send)?,
            }
        }
    }

    /// Waits until there is something to send and somebody to take it.
    fn next(&self) -> Result<Next> {
        let mut state = self.video.state();
        let mut hopeless = None;
        loop {
            let now = seconds();
            let free = state.credits == CREDITS;
            let mut patience = None;
            if state.credits == 0 {
                let until = *hopeless.get_or_insert(Instant::now() + PATIENCE);
                let Some(left) = until.checked_duration_since(Instant::now()) else {
                    bail!("The viewer doesn't answer");
                };
                patience = Some(left);
            } else if state.next.is_some() {
                let delay = rate::delay(state.rate.fps, self.sent, now);
                if delay <= 0. {
                    state.credits -= 1;
                    return Ok(Next::New(state.next.take().unwrap(), state.rate));
                }
                patience = Some(Duration::from_secs_f64(delay));
            } else if self.repeats > 0 && free {
                // This never gets in the way of anything new.
                let delay = self.sent + AGAIN.as_secs_f64() - now;
                if delay <= 0. {
                    state.credits -= 1;
                    return Ok(Next::Again(state.rate));
                }
                patience = Some(Duration::from_secs_f64(delay));
            }
            let changed = &self.video.changed;
            state = match patience {
                Some(patience) => changed.wait_timeout(state, patience).unwrap().0,
                None => changed.wait(state).unwrap(),
            };
        }
    }

    fn show(
        &mut self,
        shot: Shot,
        rate: Rate,
        send: &mut impl FnMut(&[u8], u64, u64),
    ) -> Result<()> {
        let moving = shot.time_us.saturating_sub(self.time_us) < MOTION_US;
        let blur = self.blur.level(rate.level, moving, self.video.ceiling);
        // The first picture of a motion is good enough if nothing follows. Another
        // one makes it perfect.
        self.repeats = REPEATS;
        self.tiny = 0;
        self.take(&shot, blur);
        let sent = self.send(shot.time_us, shot.geometry, rate, send);
        self.kept = Some(shot);
        sent
    }

    fn repeat(&mut self, rate: Rate, send: &mut impl FnMut(&[u8], u64, u64)) -> Result<()> {
        let Some(shot) = self.kept.take() else {
            return Ok(());
        };
        // It may have been blurred.
        if self.repeats == REPEATS {
            self.take(&shot, 0);
        }
        self.repeats -= 1;
        let time_us = self.time_us + AGAIN.as_micros() as u64;
        self.send(time_us, shot.geometry, rate, send)?;
        if self.repeats > 0 && self.tiny < 2 {
            self.kept = Some(shot);
        } else {
            self.repeats = 0;
        }
        Ok(())
    }

    fn take(&mut self, shot: &Shot, blur: u32) {
        let screen = Screen {
            pixels: (*shot.pixels).as_ref(),
            stride: shot.stride,
            width: shot.width,
            height: shot.height,
        };
        self.picture.take(screen, blur);
    }

    fn send(
        &mut self,
        time_us: u64,
        geometry: u64,
        rate: Rate,
        send: &mut impl FnMut(&[u8], u64, u64),
    ) -> Result<()> {
        let (w, h) = (self.picture.width, self.picture.height);
        let encoder = match &mut self.encoder {
            Some(encoder) if (encoder.width, encoder.height) == (w, h) => encoder,
            other => other.insert(Encoder::new(w, h, rate.mbps)?),
        };
        encoder.aim(rate.mbps);
        // It may have been taken just before the last one came again.
        self.time_us = time_us.max(self.time_us + 1);
        self.sent = seconds();
        let bytes = encoder.encode(&self.picture, self.time_us)?;
        self.blur.burst = self.blur.burst.max(bytes.len());
        self.tiny = if bytes.len() < tiny(w, h) {
            self.tiny + 1
        } else {
            0
        };
        send(&bytes, self.time_us, geometry);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video() -> Video {
        Video {
            state: Mutex::new(State {
                next: None,
                credits: CREDITS,
                rate: Rate::new(8),
            }),
            changed: Condvar::new(),
            ceiling: 8,
        }
    }
    fn shot(time_us: u64, width: usize, height: usize) -> Shot {
        let pixels: Vec<u8> = (0..4 * width * height)
            .map(|i| ((i as u64 * (i as u64 / 977 + time_us)) >> 3) as u8)
            .collect();
        Shot {
            pixels: Arc::new(pixels),
            stride: 4 * width,
            width,
            height,
            time_us,
            geometry: 7,
        }
    }

    #[test]
    fn a_picture_comes_again_until_it_is_clear() {
        let video = video();
        let mut sender = Sender::new(&video);
        let mut sent = vec![];
        let mut send =
            |bytes: &[u8], time_us, geometry| sent.push((bytes.len(), time_us, geometry));
        sender
            .show(shot(1_000_000, 640, 400), Rate::new(8), &mut send)
            .unwrap();
        let mut times = 0;
        while sender.repeats > 0 {
            sender.repeat(Rate::new(8), &mut send).unwrap();
            times += 1;
        }
        assert!((1..=REPEATS).contains(&times));
        assert!(sender.kept.is_none());
        // Time only goes on, even for one that was taken before the last repeat.
        sender
            .show(shot(1_000_001, 640, 400), Rate::new(8), &mut send)
            .unwrap();
        // Another size needs another encoder.
        sender
            .show(shot(1_020_000, 660, 400), Rate::new(8), &mut send)
            .unwrap();
        assert_eq!(sender.encoder.as_ref().unwrap().width, 660);
        assert!(sent.is_sorted_by(|a, b| a.1 < b.1));
        assert!(
            sent.iter()
                .all(|(len, _, geometry)| *len > 0 && *geometry == 7)
        );
    }

    #[test]
    fn waits_for_the_viewer() {
        let video = video();
        let sender = Sender::new(&video);
        for i in 1..=CREDITS as u64 {
            video.state().next = Some(shot(i, 2, 2));
            assert!(matches!(sender.next(), Ok(Next::New(shot, _)) if shot.time_us == i));
        }
        // Only the newest of these gets its turn, once the viewer has shown one.
        thread::scope(|scope| {
            let waiting = scope.spawn(move || sender.next());
            for i in 10..13 {
                video.state().next = Some(shot(i, 2, 2));
                video.changed.notify_all();
                thread::sleep(Duration::from_millis(5));
            }
            assert!(!waiting.is_finished());
            video.state().credits += 1;
            video.changed.notify_all();
            let next = waiting.join().unwrap();
            assert!(matches!(next, Ok(Next::New(shot, _)) if shot.time_us == 12));
        });
    }
}
