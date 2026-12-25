//! What fingers do on a touchpad.
//!
//! SDL says how far something scrolled, but not that it was fingers, nor when
//! they left. With that, the apps of a Mac bounce at the end of a page and
//! coast after a flick. So this listens to the pointer on the same connection.
//! As soon as it hears something, SDL's events about scrolling are done for.
use super::display::{Display, on_wayland, wayland};
use sdl3_sys::everything::*;
use std::{collections::VecDeque, mem};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::ObjectId,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_pointer::{self, Axis, AxisSource, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
    },
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1 as Hold},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1 as Gestures,
};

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
struct Flick(VecDeque<(u32, f64, f64)>);
impl Flick {
    /// Milliseconds that count.
    const RECENT: u32 = 80;
    /// After as many without a movement, the fingers rested before they left.
    const STILL: u32 = 50;

    fn moved(&mut self, time: u32, y: f64, x: f64) {
        self.0.push_back((time, y, x));
        while time.wrapping_sub(self.0[0].0) > Self::RECENT {
            self.0.pop_front();
        }
    }
    fn speed(&self, lifted: u32) -> (f64, f64) {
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

/// What belongs together. Vertical comes first, down and right are positive.
#[derive(Default)]
struct Frame {
    fingers: bool,
    time: u32,
    way: [f64; 2],
    // Only from wheels that click.
    steps: [Option<f64>; 2],
    stops: [bool; 2],
}

#[derive(Default)]
struct State {
    has_pointer: bool,
    hears: bool,
    // Over the frame around the window, for one.
    elsewhere: bool,
    frame: Frame,
    // The axes that fingers move along.
    moving: [bool; 2],
    flick: Flick,
    found: Vec<Scroll>,
}
impl State {
    fn finish(&mut self) {
        let frame = mem::take(&mut self.frame);
        if self.elsewhere {
            return;
        }
        // SDL's idea of a step for whatever has none.
        let step = |axis: usize| frame.steps[axis].unwrap_or(frame.way[axis] / 10.);
        let (y, x) = (0. - step(0), step(1));
        if (y, x) != (0., 0.) {
            if frame.fingers {
                if self.moving == [false; 2] {
                    self.flick = Flick::default();
                }
                self.flick.moved(frame.time, y, x);
                self.found.push(Scroll::Fingers { y, x });
            } else {
                self.found.push(Scroll::Wheel { y, x });
            }
        }
        let before = self.moving;
        for axis in 0..2 {
            self.moving[axis] =
                frame.fingers && frame.way[axis] != 0. || self.moving[axis] && !frame.stops[axis];
        }
        if before != [false; 2] && self.moving == [false; 2] {
            let (y, x) = self.flick.speed(frame.time);
            self.found.push(Scroll::Lifted { y, x });
        }
    }
    fn leave(&mut self) {
        if mem::take(&mut self.moving) != [false; 2] {
            self.found.push(Scroll::Lifted { y: 0., x: 0. });
        }
    }
}
impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        {
            state.has_pointer = has.contains(wl_seat::Capability::Pointer);
        }
    }
}
impl Dispatch<WlPointer, ObjectId> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        window: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        fn index(axis: WEnum<Axis>) -> Option<usize> {
            match axis {
                WEnum::Value(Axis::VerticalScroll) => Some(0),
                WEnum::Value(Axis::HorizontalScroll) => Some(1),
                _ => None,
            }
        }
        state.hears = true;
        let frame = &mut state.frame;
        match event {
            wl_pointer::Event::Enter { surface, .. } => state.elsewhere = surface.id() != *window,
            wl_pointer::Event::Leave { .. } => state.leave(),
            wl_pointer::Event::AxisSource { axis_source } => {
                frame.fingers = axis_source == WEnum::Value(AxisSource::Finger);
            }
            wl_pointer::Event::Axis { time, axis, value } => {
                if let Some(axis) = index(axis) {
                    frame.time = time;
                    frame.way[axis] += value;
                }
            }
            wl_pointer::Event::AxisDiscrete { axis, discrete } => {
                if let Some(axis) = index(axis) {
                    frame.steps[axis] = Some(discrete.into());
                }
            }
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                if let Some(axis) = index(axis) {
                    *frame.steps[axis].get_or_insert(0.) += f64::from(value120) / 120.;
                }
            }
            wl_pointer::Event::AxisStop { time, axis } => {
                if let Some(axis) = index(axis) {
                    frame.time = time;
                    frame.stops[axis] = true;
                }
            }
            wl_pointer::Event::Frame => state.finish(),
            _ => {}
        }
    }
}
impl Dispatch<Hold, ()> for State {
    fn event(
        state: &mut Self,
        _: &Hold,
        event: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_pointer_gesture_hold_v1::Event::Begin { .. } = event {
            state.found.push(Scroll::Rest);
        }
    }
}
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: Gestures);

struct Pointer {
    pointer: WlPointer,
    hold: Option<Hold>,
}
impl Drop for Pointer {
    fn drop(&mut self) {
        if let Some(hold) = &self.hold {
            hold.destroy();
        }
        self.pointer.release();
    }
}

pub struct Touchpad {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    seat: WlSeat,
    gestures: Option<Gestures>,
    window: ObjectId,
    pointer: Option<Pointer>,
}
impl Touchpad {
    fn new(window: *mut SDL_Window) -> Option<Self> {
        let (connection, surface) = wayland(window)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        Some(Self {
            // The first version that tells fingers from wheels.
            seat: globals.bind(&handle, 5..=9, ()).ok()?,
            gestures: globals.bind(&handle, 3..=3, ()).ok(),
            window: surface.id(),
            pointer: None,
            state: State::default(),
            queue,
            connection,
        })
    }
    // SDL reads the connection. This only looks at what came for us.
    fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut self.state);
        // It comes and goes with the devices. Asking a seat without one is an
        // error.
        if self.state.has_pointer == self.pointer.is_some() {
            return;
        }
        self.state.leave();
        self.state.hears = false;
        self.pointer = self.state.has_pointer.then(|| {
            let handle = self.queue.handle();
            let pointer = self.seat.get_pointer(&handle, self.window.clone());
            let gestures = self.gestures.as_ref();
            Pointer {
                hold: gestures.map(|g| g.get_hold_gesture(&pointer, &handle, ())),
                pointer,
            }
        });
        let _ = self.connection.flush();
    }
}
impl Drop for Touchpad {
    fn drop(&mut self) {
        self.pointer = None;
        if let Some(gestures) = &self.gestures {
            gestures.release();
        }
        self.seat.release();
        let _ = self.connection.flush();
    }
}

impl Display {
    pub fn listen_for_scrolls(&self) {
        *self.touchpad.borrow_mut() = on_wayland().then(|| Touchpad::new(self.window)).flatten();
    }
    /// What was scrolled since the last time. None if only SDL knows.
    pub fn scrolls(&self) -> Option<Vec<Scroll>> {
        let mut touchpad = self.touchpad.borrow_mut();
        let touchpad = touchpad.as_mut()?;
        touchpad.dispatch();
        let found = mem::take(&mut touchpad.state.found);
        (touchpad.state.hears || !found.is_empty()).then_some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(state: &mut State, frame: Frame) -> Vec<Scroll> {
        state.frame = frame;
        state.finish();
        mem::take(&mut state.found)
    }
    fn fingers(time: u32, down: f64, right: f64) -> Frame {
        Frame {
            fingers: true,
            time,
            way: [down, right],
            ..Default::default()
        }
    }
    fn stop(time: u32, stops: [bool; 2]) -> Frame {
        Frame {
            fingers: true,
            time,
            stops,
            ..Default::default()
        }
    }

    #[test]
    fn tells_fingers_from_wheels() {
        let mut state = State::default();
        let click = Frame {
            way: [15., 0.],
            steps: [Some(1.), None],
            ..Default::default()
        };
        assert_eq!(frame(&mut state, click), [Scroll::Wheel { y: -1., x: 0. }]);
        // A trackpoint, for one.
        let smooth = Frame {
            way: [0., -5.],
            ..Default::default()
        };
        assert_eq!(
            frame(&mut state, smooth),
            [Scroll::Wheel { y: 0., x: -0.5 }]
        );
        assert_eq!(
            frame(&mut state, fingers(1000, 10., 20.)),
            [Scroll::Fingers { y: -1., x: 2. }]
        );
        assert_eq!(frame(&mut state, Frame::default()), []);
        state.elsewhere = true;
        assert_eq!(frame(&mut state, fingers(1008, 10., 0.)), []);
    }

    #[test]
    fn a_gesture_ends_once_with_its_speed() {
        let mut state = State::default();
        // Almost a full turn of the clock.
        let start = u32::MAX - 60;
        for i in 0..20 {
            let found = frame(&mut state, fingers(start.wrapping_add(i * 8), 16., -8.));
            assert_eq!(found, [Scroll::Fingers { y: -1.6, x: -0.8 }]);
        }
        // One axis alone can pause.
        let end = start.wrapping_add(19 * 8 + 10);
        assert_eq!(frame(&mut state, stop(end, [false, true])), []);
        let [Scroll::Lifted { y, x }] = frame(&mut state, stop(end, [true, true]))[..] else {
            panic!("not lifted");
        };
        assert!((y + 200.).abs() < 1e-6 && (x + 100.).abs() < 1e-6);
        assert_eq!(frame(&mut state, stop(end, [true, true])), []);
        // A stop of an axis that doesn't move means nothing.
        let both = Frame {
            stops: [false, true],
            ..fingers(0, 5., 0.)
        };
        assert_eq!(
            frame(&mut state, both),
            [Scroll::Fingers { y: -0.5, x: 0. }]
        );
        // One movement has no speed.
        assert_eq!(
            frame(&mut state, stop(8, [true, false])),
            [Scroll::Lifted { y: 0., x: 0. }]
        );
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

    #[test]
    fn ends_when_the_pointer_leaves() {
        let mut state = State::default();
        state.leave();
        assert_eq!(state.found, []);
        frame(&mut state, fingers(0, 5., 0.));
        state.leave();
        state.leave();
        assert_eq!(state.found, [Scroll::Lifted { y: 0., x: 0. }]);
    }
}
