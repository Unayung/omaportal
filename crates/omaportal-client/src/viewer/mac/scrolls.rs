//! What fingers do on a trackpad.
use super::cocoa;
use crate::viewer::{
    display::Display,
    scroll::{Flick, Scroll},
};
use std::{cell::RefCell, ffi::c_void, mem};

unsafe extern "C" {
    fn omaportal_scrolls(window: *mut c_void, context: *mut c_void) -> *mut c_void;
    fn omaportal_scrolls_free(scrolls: *mut c_void);
}

#[derive(Default)]
struct Trackpad {
    flick: Flick,
    moving: bool,
    found: Vec<Scroll>,
}
impl Trackpad {
    fn hear(&mut self, phase: u8, y: f64, x: f64, seconds: f64) {
        // Only what lies between two of them counts.
        let time = (seconds * 1000.) as u64 as u32;
        match phase {
            0 if (y, x) != (0., 0.) => self.found.push(Scroll::Wheel { y, x }),
            1 => {
                if !mem::replace(&mut self.moving, true) {
                    self.flick = Flick::default();
                }
                if (y, x) != (0., 0.) {
                    self.flick.moved(time, y, x);
                    self.found.push(Scroll::Fingers { y, x });
                }
            }
            2 | 4 if mem::take(&mut self.moving) => {
                let (y, x) = if phase == 2 {
                    self.flick.speed(time)
                } else {
                    (0., 0.)
                };
                self.found.push(Scroll::Lifted { y, x });
            }
            3 => self.found.push(Scroll::Rest),
            _ => {}
        }
    }
}

pub struct Scrolls {
    // The other side knows where it is.
    trackpad: Box<RefCell<Trackpad>>,
    monitor: *mut c_void,
}
impl Drop for Scrolls {
    fn drop(&mut self) {
        unsafe { omaportal_scrolls_free(self.monitor) }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn omaportal_scrolled(
    context: *mut c_void,
    phase: u8,
    up: f64,
    right: f64,
    seconds: f64,
) {
    // SAFETY: It ends before the trackpad does, and both are on this thread.
    let trackpad = unsafe { &*context.cast::<RefCell<Trackpad>>() };
    trackpad.borrow_mut().hear(phase, up, right, seconds);
}

impl Display {
    pub fn listen_for_scrolls(&self) {
        let Some(window) = cocoa(self.window) else {
            return;
        };
        let trackpad = Box::<RefCell<Trackpad>>::default();
        let context = (&raw const *trackpad).cast_mut().cast();
        let monitor = unsafe { omaportal_scrolls(window, context) };
        *self.extras.scrolls.borrow_mut() = Some(Scrolls { trackpad, monitor });
    }
    /// What was scrolled since the last time. None if only SDL knows.
    pub fn scrolls(&self) -> Option<Vec<Scroll>> {
        let scrolls = self.extras.scrolls.borrow();
        let trackpad = &scrolls.as_ref()?.trackpad;
        Some(mem::take(&mut trackpad.borrow_mut().found))
    }
}

#[test]
fn a_gesture_ends_once_with_its_speed() {
    let mut trackpad = Trackpad::default();
    let mut heard = |phase, y, x, time| {
        trackpad.hear(phase, y, x, time);
        mem::take(&mut trackpad.found)
    };
    assert_eq!(heard(0, 1., 0., 0.), [Scroll::Wheel { y: 1., x: 0. }]);
    assert_eq!(heard(3, 0., 0., 1.), [Scroll::Rest]);
    assert_eq!(heard(4, 0., 0., 1.1), []);
    let mut last = 100.;
    for i in 0..20 {
        last = 100. + 0.008 * f64::from(i);
        assert_eq!(
            heard(1, 1.6, -0.8, last),
            [Scroll::Fingers { y: 1.6, x: -0.8 }]
        );
    }
    let [Scroll::Lifted { y, x }] = heard(2, 0., 0., last + 0.01)[..] else {
        panic!("not lifted");
    };
    assert!((y - 200.).abs() < 5. && (x + 100.).abs() < 3., "{y} {x}");
    assert_eq!(heard(2, 0., 0., last + 0.02), []);
    // They rested before they left.
    heard(1, 1., 0., 200.);
    heard(1, 1., 0., 200.01);
    let still = [Scroll::Lifted { y: 0., x: 0. }];
    assert_eq!(heard(2, 0., 0., 200.2), still);
    heard(1, 1., 0., 300.);
    assert_eq!(heard(4, 0., 0., 300.01), still);
}
