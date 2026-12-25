//! How many pictures the connection and the viewer can take, and how large they
//! may be. mac/Rate.h does the same for a Mac, and docs/adaptive.md explains it.
use super::super::output::Feedback;
use crate::protocol::{LIMIT, Size};

/// Pictures on their way to the viewer.
pub const CREDITS: usize = 4;

/// H.264 ends at level 5.2, with this many blocks of 16 by 16 pixels.
const MAX_BLOCKS: i32 = 36864;

/// The largest size with these proportions that H.264 can take.
pub fn fit(w: i32, h: i32) -> (i32, i32) {
    let blocks = |w: i32, h: i32| ((w + 15) / 16) * ((h + 15) / 16);
    if blocks(w, h) <= MAX_BLOCKS {
        return (w, h);
    }
    let scale = (f64::from(MAX_BLOCKS) / f64::from(blocks(w, h))).sqrt();
    let part = |x: i32| (f64::from((x + 15) / 16 * 16) * scale) as i32 / 16 * 16;
    (part(w), part(h))
}

/// What the viewer gets of a picture in this size. Some screens have more than H.264
/// or a decoder can take.
pub fn possible(w: i32, h: i32) -> Size {
    let even = Size(w & !1, h & !1);
    let size = if w.max(h) > LIMIT {
        Size(w, h).fit().unwrap_or(even)
    } else {
        even
    };
    let (w, h) = fit(size.0, size.1);
    Size(w, h)
}

/// Bytes that hold up everything behind them, on a connection that is as fast as
/// it should be.
fn burst_limit(ceiling: i32) -> f64 {
    (f64::from(ceiling) * 125_000. * 0.08).max(48_000.)
}

/// Pictures lose detail only once one of the same motion was large enough to
/// matter. A blinking cursor stays sharp.
#[derive(Default)]
pub struct Blur {
    on: bool,
    /// The largest picture of this motion.
    pub burst: usize,
}
impl Blur {
    /// How often to halve the picture before it is compressed.
    pub fn level(&mut self, level: u32, moving: bool, ceiling: i32) -> u32 {
        if !moving {
            self.burst = 0;
        }
        self.on =
            level > 0 && moving && (self.on || self.burst as f64 >= burst_limit(ceiling) * 0.5);
        if self.on { level } else { 0 }
    }
}

/// One keyframe, one pause of the decoder or one late answer must not decide
/// about the next half second.
#[derive(Clone, Copy, Default)]
struct Window {
    samples: i32,
    delayed: i32,
    since: f64,
    ack: f64,
    max_ack: f64,
    decode: f64,
    max_decode: f64,
    bytes: f64,
    max_bytes: f64,
}

#[derive(Clone, Copy)]
pub struct Rate {
    ceiling: i32,
    pub mbps: i32,
    pub fps: i32,
    /// How much detail moving pictures lose.
    pub level: u32,
    clear: i32,
    stable: i32,
    severe: i32,
    base_us: f64,
    last: f64,
    window: Window,
}
impl Rate {
    pub fn new(ceiling: i32) -> Self {
        Self {
            ceiling,
            mbps: ceiling,
            fps: 60,
            level: 0,
            clear: 0,
            stable: 0,
            severe: 0,
            base_us: 0.,
            last: 0.,
            window: Window::default(),
        }
    }

    /// The viewer has shown a picture. The time is in seconds.
    pub fn observe(&mut self, now: f64, f: Feedback) {
        let (ack_us, decode_us) = (f.ack_us as f64, f.decode_us as f64);
        let (queued_us, bytes) = (f.queued_us as f64, f64::from(f.bytes));
        let pause = now - self.last;
        if self.window.samples == 0 || pause > 2. {
            if pause > 2. {
                (self.stable, self.clear, self.base_us) = (0, 0, 0.);
            }
            self.window = Window {
                since: now,
                ..Window::default()
            };
        }
        if pause > 0.65 {
            self.severe = 0;
        }
        self.last = now;
        // Only what this side can measure. It contains SSH and the queue of the
        // decoder, too, so it isn't the delay of the network alone.
        let path = ack_us - decode_us;
        if self.base_us == 0. || path < self.base_us {
            self.base_us = path;
        }
        let w = &mut self.window;
        w.delayed += i32::from(queued_us >= 20_000. || path > self.base_us + 20_000.);
        // One large picture can release several answers together. Waiting for half
        // a second of them could let another burst through.
        let limit = burst_limit(self.ceiling);
        if ack_us >= 250_000. && bytes > limit / 2. {
            self.severe += 1;
            if self.severe >= 3 {
                self.level = 2;
                (self.stable, self.severe) = (0, 0);
            }
        } else {
            self.severe = 0;
        }
        w.samples += 1;
        w.ack += ack_us;
        w.decode += decode_us;
        w.bytes += bytes;
        w.max_ack = w.max_ack.max(ack_us);
        w.max_decode = w.max_decode.max(decode_us);
        w.max_bytes = w.max_bytes.max(bytes);
        let elapsed = now - w.since;
        if elapsed >= 0.5 && w.samples >= 4 {
            self.decide(elapsed, limit);
        }
    }

    fn decide(&mut self, elapsed: f64, limit: f64) {
        let w = std::mem::take(&mut self.window);
        let n = f64::from(w.samples - 1);
        let ack = (w.ack - w.max_ack) / n;
        let decode = (w.decode - w.max_decode) / n;
        let bytes = (w.bytes - w.max_bytes) / n;
        // Leave room for the decoder and for the pictures that may be on their
        // way. A long path that is stable costs pictures, but no detail.
        let mut possible = 60f64;
        if decode * possible > 900_000. {
            possible = 900_000. / decode;
        }
        if ack * possible > CREDITS as f64 * 950_000. {
            possible = CREDITS as f64 * 950_000. / ack;
        }
        let target = (possible as i32).max(10);
        if target < self.fps - 2 {
            self.fps = target;
        } else if target > self.fps {
            self.fps += (target - self.fps).min(5);
        }

        // A desktop that rarely changes may spend more on every change.
        let period = (elapsed / n).max(1. / f64::from(self.fps));
        let budget = f64::from(self.mbps) * 125_000. * period;
        let excessive = bytes > budget * 1.25;
        // A connection can be full from the first answer on, and then there is no
        // faster one to compare with.
        let ceiling = f64::from(self.ceiling) * 125_000.;
        let bursts = ack >= 200_000. && bytes > 2. * ceiling / f64::from(self.fps);
        let congested = (w.delayed * 3 >= w.samples || bursts) && bytes > budget * 0.5;
        // Losing detail is for large pictures on a slow path that keep coming, and
        // it takes several good moments to get it back.
        let excess = (ack - self.base_us).max(0.);
        if ack >= 150_000. && bytes > limit && period < 0.65 {
            self.level = (self.level + 1).min(2);
            self.stable = 0;
        } else if self.level > 0
            && excess < 80_000.
            && bytes < limit / 2.
            && !congested
            && !excessive
        {
            self.stable += 1;
            if self.stable >= 6 {
                self.level -= 1;
                self.stable = 0;
            }
        } else {
            self.stable = 0;
        }
        if excessive || congested {
            self.mbps = (self.mbps * 3 / 4).max(self.ceiling.min(2));
            self.clear = 0;
        } else if w.delayed * 5 < w.samples && bytes <= budget * 1.1 {
            self.clear += 1;
            if self.clear >= 2 {
                self.mbps = (self.mbps + 1 + self.ceiling / 12).min(self.ceiling);
                self.clear = 0;
            }
        } else {
            self.clear = 0;
        }
        // Slowly forget the fastest answer, as the way may change.
        self.base_us += elapsed * 2000.;
    }
}

/// How long the next picture has to wait. The first one after a pause never does.
pub fn delay(fps: i32, last: f64, now: f64) -> f64 {
    if fps >= 60 || last <= 0. {
        return 0.;
    }
    (last + 1. / f64::from(fps) - now).max(0.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(r: &mut Rate, count: i32, interval: f64, [ack, decode, queue]: [u64; 3], bytes: u32) {
        for _ in 0..count {
            r.observe(
                r.last + interval,
                Feedback {
                    ack_us: ack,
                    decode_us: decode,
                    queued_us: queue,
                    bytes,
                },
            );
            assert!(r.level <= 2 && (10..=60).contains(&r.fps));
            assert!((r.ceiling.min(2)..=r.ceiling).contains(&r.mbps));
        }
    }
    const FAST: [u64; 3] = [12_000, 4000, 0];

    #[test]
    fn screens_that_are_too_large() {
        for (w, h, expected) in [
            (1511, 982, Size(1510, 982)),
            (3840, 2160, Size(3840, 2160)),
            (5120, 1440, Size(4096, 1152)),
            (5120, 2880, Size(4096, 2304)),
            (2160, 5120, Size(1728, 4096)),
            (300, 200, Size(300, 200)),
        ] {
            assert_eq!(possible(w, h), expected);
        }
    }

    #[test]
    fn sizes_that_h264_can_take() {
        for (w, h, expected) in [
            (3024, 1964, (3024, 1964)),
            (4096, 2160, (4096, 2160)),
            (3410, 2640, (3410, 2640)),
            (3840, 2560, (3760, 2496)),
            (4096, 4096, (3072, 3072)),
        ] {
            assert_eq!(fit(w, h), expected);
        }
    }

    #[test]
    fn detail_goes_only_when_it_has_to() {
        let mut r = Rate::new(8);
        // One keyframe, and small pictures that wait behind it.
        feed(&mut r, 1, 0.8, [800_000, 20_000, 0], 820_000);
        feed(&mut r, 3, 0.01, [800_000, 20_000, 0], 10_000);
        assert_eq!(r.level, 0);
        // All credits can come back together after the connection hung.
        feed(&mut r, 2, 0.01, [800_000, 20_000, 0], 50_000);
        assert_eq!(r.level, 0);
        feed(&mut r, 1, 0.01, [800_000, 20_000, 0], 50_000);
        assert_eq!(r.level, 2);
        feed(&mut r, 1, 3., FAST, 1000);
        feed(&mut r, 31, 0.1, FAST, 1000);
        assert_eq!(r.level, 2);
        feed(&mut r, 10, 0.1, FAST, 1000);
        assert_eq!(r.level, 1);
        feed(&mut r, 50, 0.1, FAST, 1000);
        assert_eq!(r.level, 0);

        let mut r = Rate::new(8);
        for level in [1, 2] {
            feed(&mut r, 4, 0.2, [180_000, 10_000, 0], 120_000);
            assert_eq!(r.level, level);
        }
        let mut r = Rate::new(8);
        feed(&mut r, 10, 0.8, [300_000, 10_000, 0], 120_000);
        assert_eq!(r.level, 0);
        // The other end is far away, and that is no reason to stay blurred.
        let mut r = Rate::new(8);
        feed(&mut r, 4, 0.2, [220_000, 10_000, 0], 120_000);
        assert_eq!(r.level, 1);
        feed(&mut r, 1, 3., [105_000, 5000, 0], 1000);
        feed(&mut r, 50, 0.1, [105_000, 5000, 0], 1000);
        assert_eq!(r.level, 0);
    }

    #[test]
    fn small_motion_stays_sharp() {
        let mut blur = Blur::default();
        for (burst, moving, expected) in [
            (0, false, 0),
            (1200, true, 0),
            (12_000, true, 0),
            (45_000, true, 2),
            (5000, true, 2),
            (45_000, false, 0),
            (1000, true, 0),
        ] {
            blur.burst = burst;
            assert_eq!(blur.level(2, moving, 8), expected, "{burst} {moving}");
        }
        assert_eq!(blur.level(0, true, 8), 0);
    }

    #[test]
    fn follows_the_viewer() {
        let mut r = Rate::new(8);
        for _ in 0..5 {
            feed(&mut r, 59, 1. / 60., [18_000, 4000, 0], 15_000);
            feed(&mut r, 1, 1. / 60., [600_000, 240_000, 70_000], 2_000_000);
        }
        assert_eq!((r.mbps, r.fps), (8, 60));
        // A long way costs pictures, but no detail.
        let mut r = Rate::new(8);
        feed(&mut r, 100, 1. / 38., [100_000, 4000, 0], 12_000);
        assert_eq!((r.mbps, r.fps), (8, 38));
        let mut r = Rate::new(8);
        feed(&mut r, 100, 1. / 30., [45_000, 30_000, 0], 24_000);
        assert_eq!((r.mbps, r.fps), (8, 30));

        let mut r = Rate::new(8);
        feed(&mut r, 32, 1. / 60., FAST, 12_000);
        let mut queued = r;
        feed(&mut queued, 32, 1. / 60., [12_000, 4000, 25_000], 12_000);
        assert_eq!(queued.mbps, 6);
        feed(&mut r, 32, 1. / 60., [44_000, 4000, 0], 12_000);
        assert_eq!((r.mbps, r.fps), (6, 60));
        let mut r = Rate::new(8);
        for (bytes, mbps) in [(24_000, 6), (2000, 6), (2000, 7)] {
            feed(&mut r, 32, 1. / 60., FAST, bytes);
            assert_eq!(r.mbps, mbps);
        }

        let mut r = Rate::new(8);
        feed(&mut r, 20, 0.8, [220_000, 5000, 0], 250_000);
        assert_eq!(r.mbps, 8);
        feed(&mut r, 1, 3., FAST, 1000);
        assert_eq!((r.window.samples, r.base_us), (1, 8000.));
        let mut r = Rate::new(8);
        feed(&mut r, 4, 0.3, [500_000, 90_000, 0], 300_000);
        assert_eq!((r.mbps, r.fps), (6, 10));
        feed(&mut r, 16, 0.3, [500_000, 90_000, 0], 300_000);
        assert_eq!((r.mbps, r.fps), (2, 10));
        feed(&mut r, 720, 1. / 60., FAST, 1000);
        assert_eq!((r.mbps, r.fps), (8, 60));
    }

    #[test]
    fn every_ceiling_comes_back() {
        for ceiling in 1..=100 {
            let mut r = Rate::new(ceiling);
            feed(&mut r, 120, 0.1, [450_000, 110_000, 30_000], 3_000_000);
            assert_eq!((r.mbps, r.fps), (ceiling.min(2), 10));
            feed(&mut r, 1000, 1. / 60., FAST, 1000);
            assert_eq!((r.mbps, r.fps), (ceiling, 60));
        }
    }

    #[test]
    fn pictures_keep_their_distance() {
        assert_eq!(delay(60, 5., 5.001), 0.);
        assert_eq!(delay(10, 5., 6.), 0.);
        assert_eq!(delay(10, 0., 5.), 0.);
        assert!((delay(10, 5., 5.01) - 0.09).abs() < 1e-3);
    }
}
