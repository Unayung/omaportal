//! What is scrolled, and how fast fingers were when they left the touchpad.
use std::collections::VecDeque;

/// Up and to the right, in steps of a wheel, like SDL counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    Wheel {
        y: f64,
        x: f64,
    },
    Fingers {
        y: f64,
        x: f64,
    },
    /// The fingers left at this speed, in steps per second.
    Lifted {
        y: f64,
        x: f64,
    },
    /// They rest on the touchpad.
    Rest,
}

/// How fast the fingers were in the end.
#[derive(Default)]
pub struct Flick(VecDeque<(u32, f64, f64)>);
impl Flick {
    /// Milliseconds that count.
    const RECENT: u32 = 80;
    /// After as many without a movement, the fingers rested before they left.
    const STILL: u32 = 50;

    pub fn moved(&mut self, time: u32, y: f64, x: f64) {
        self.0.push_back((time, y, x));
        while time.wrapping_sub(self.0[0].0) > Self::RECENT {
            self.0.pop_front();
        }
    }
    pub fn speed(&self, lifted: u32) -> (f64, f64) {
        let (Some(first), Some(last)) = (self.0.front(), self.0.back()) else {
            return (0., 0.);
        };
        let span = last.0.wrapping_sub(first.0);
        if span == 0 || lifted.wrapping_sub(last.0) > Self::STILL {
            return (0., 0.);
        }
        // The first movement took place before its time.
        let way = self.0.iter().skip(1);
        let (y, x) = way.fold((0., 0.), |(y, x), step| (y + step.1, x + step.2));
        let seconds = f64::from(span) / 1000.;
        (y / seconds, x / seconds)
    }
}

#[test]
fn fingers_that_rest_first_leave_no_speed() {
    let mut flick = Flick::default();
    assert_eq!(flick.speed(0), (0., 0.));
    // It was slow before.
    for (time, y) in [(0, 0.1), (8, 0.1), (100, 1.), (110, 1.), (120, 1.)] {
        flick.moved(time, y, 0.);
    }
    assert_eq!(flick.speed(130), (100., 0.));
    assert_eq!(flick.speed(170), (100., 0.));
    assert_eq!(flick.speed(171), (0., 0.));
}
