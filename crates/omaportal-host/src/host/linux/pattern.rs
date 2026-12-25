//! Pictures that need no screen, to try and measure everything behind them.
use super::video::{self, Shot};
use crate::{host::output, protocol::Size};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

/// Rows of something like words, which move to the right.
fn draw(pixels: &mut Vec<u8>, w: usize, h: usize, tick: u64) {
    pixels.clear();
    pixels.resize(4 * w * h, 32);
    for (y, line) in pixels.chunks_exact_mut(4 * w).enumerate() {
        if y % 20 >= 14 {
            continue;
        }
        let offset = (tick as usize * 7 + y / 20 * 19) % 96;
        for x in (offset..w.saturating_sub(48)).step_by(96) {
            line[4 * x..][..4 * 48].fill(205);
        }
    }
}

/// Sixty pictures a second, for as long as this process lives.
pub fn play(Size(w, h): Size) {
    let (w, h) = (w as usize, h as usize);
    let start = Instant::now();
    let mut buffers = [0; 3].map(|_| Arc::new(Vec::new()));
    let mut due = start;
    loop {
        thread::sleep(due.saturating_duration_since(Instant::now()));
        due += Duration::from_nanos(1_000_000_000 / 60);
        // One waits and one is on its way, so another one is free.
        let Some(free) = buffers.iter_mut().find(|b| Arc::strong_count(b) == 1) else {
            continue;
        };
        // What it had no time for doesn't come later.
        let tick = start.elapsed().as_micros() * 60 / 1_000_000;
        draw(Arc::get_mut(free).unwrap(), w, h, tick as u64);
        video::show(Shot {
            pixels: free.clone(),
            stride: 4 * w,
            width: w,
            height: h,
            time_us: start.elapsed().as_micros() as u64,
            geometry: output::geometry(),
        });
    }
}
