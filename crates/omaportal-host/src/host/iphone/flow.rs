//! No more pictures than the viewer can take. Each one builds upon the last, so that none
//! can be left out.
use super::frames::Picture;
use std::{collections::VecDeque, sync::LazyLock, time::Instant};

/// What the viewer takes before it has shown the first of them.
const FLYING: usize = 4;
/// More would be too late anyway.
const WAITING: usize = 8;

pub struct Flow {
    send: fn(&[u8], u64),
    flying: usize,
    /// With the time when each of them was there.
    waiting: VecDeque<(Vec<u8>, u64)>,
    /// Nothing helps but a picture that needs no other.
    lost: bool,
}
impl Flow {
    pub const fn new(send: fn(&[u8], u64)) -> Self {
        Self {
            send,
            flying: 0,
            waiting: VecDeque::new(),
            lost: false,
        }
    }

    /// False if this one can't be shown, and the next one had better be a key frame.
    pub fn push(&mut self, Picture { data, key }: Picture) -> bool {
        static BEGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
        if key {
            // Those before it would only hold it up.
            self.waiting.clear();
            self.lost = false;
        } else if self.lost || self.waiting.len() == WAITING {
            self.waiting.clear();
            self.lost = true;
            return false;
        }
        // Zero stands for none.
        let time = BEGIN.elapsed().as_micros() as u64 + 1;
        self.waiting.push_back((data, time));
        self.go_on();
        true
    }
    /// The viewer has shown one.
    pub fn landed(&mut self) {
        self.flying = self.flying.saturating_sub(1);
        self.go_on();
    }
    fn go_on(&mut self) {
        while self.flying < FLYING
            && let Some((data, time)) = self.waiting.pop_front()
        {
            self.flying += 1;
            (self.send)(&data, time);
        }
    }
}

#[test]
fn whoever_lags_behind_starts_over_with_a_key_frame() {
    let mut flow = Flow::new(|_, time| assert!(time > 0));
    let picture = |key| Picture { data: vec![1], key };
    assert!(flow.push(picture(true)));
    for _ in 1..FLYING + WAITING {
        assert!(flow.push(picture(false)));
    }
    assert_eq!((flow.flying, flow.waiting.len()), (FLYING, WAITING));
    // One too many, and then none of those that build upon it.
    for _ in 0..2 {
        assert!(!flow.push(picture(false)));
        assert!(flow.waiting.is_empty());
        flow.landed();
    }
    assert!(flow.push(picture(true)) && flow.push(picture(false)));
    assert_eq!((flow.flying, flow.waiting.len()), (FLYING, 0));
    // The next key frame doesn't wait for what came before.
    assert!(flow.push(picture(false)) && flow.push(picture(true)));
    assert_eq!(flow.waiting.len(), 1);
}
