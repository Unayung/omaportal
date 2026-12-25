//! A pointer and a keyboard for the viewer. Hyprland has one pointer and one focus
//! for everyone, so they move for whoever sits at this computer, too.
use super::{keys, stage::lua, windows};
use crate::protocol::Phase;
use anyhow::{Context, Result};
use omaportal_session::hyprland;
use std::{
    io::Write,
    os::fd::AsFd,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_output::{self, WlOutput},
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry,
        wl_seat::WlSeat,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Keyboards,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Pointers,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};

/// Finds a screen by its name.
#[derive(Default)]
struct State {
    screens: Vec<(WlOutput, String)>,
}

pub struct Hands {
    connection: Connection,
    pointer: Pointer,
    keyboard: Keyboard,
    /// What Hyprland calls the keyboard.
    names: Vec<String>,
    /// Whether the shortcuts of this desktop are for the viewer, too.
    shortcuts: bool,
    begin: Instant,
    state: Mutex<Held>,
}
#[derive(Default)]
struct Held {
    /// What apps know to be held, as X11's bits.
    modifiers: u32,
    /// The part of it whose keys are down. Some keys only come along with others.
    down: u32,
    /// Some keys write characters instead of what they usually do.
    writes: bool,
    /// What is left of a step of the wheel, up and to the left.
    rest: [i32; 2],
}

/// Points for a step of the wheel, as the viewer counts them.
const STEP: i32 = 36;
/// How far Linux says that a step goes.
const DISTANCE: f64 = 15.;

/// The virtual keyboards of all programs.
fn plugged() -> Vec<String> {
    let devices = hyprland::ask("j/devices").unwrap_or_default();
    let all = devices["keyboards"].as_array().into_iter().flatten();
    let names = all.filter_map(|keyboard| Some(keyboard["name"].as_str()?.to_owned()));
    names
        .filter(|name| name.starts_with("hl-virtual-keyboard"))
        .collect()
}

impl Hands {
    pub fn new(screen: &str, shortcuts: bool) -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let mut state = State::default();
        bind(&globals, &handle, &mut state);
        let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
        let pointers: Pointers = globals.bind(&handle, 2..=2, ())?;
        let keyboards: Keyboards = globals.bind(&handle, 1..=1, ())?;
        queue.roundtrip(&mut state)?;
        let output = state.screens.iter().find(|(_, name)| name == screen);
        let (output, _) = output.context("The screen is gone")?;
        let pointer =
            pointers.create_virtual_pointer_with_output(Some(&seat), Some(output), &handle, ());
        let others = plugged();
        let mut hands = Self {
            pointer,
            keyboard: keyboards.create_virtual_keyboard(&seat, &handle, ()),
            connection,
            names: vec![],
            shortcuts,
            begin: Instant::now(),
            state: Mutex::default(),
        };
        hands.connect(&keys::keymap(&[]))?;
        queue.roundtrip(&mut state)?;
        hands.names = plugged();
        hands.names.retain(|name| !others.contains(name));
        hands.rule();
        // Nothing comes, but somebody has to look.
        thread::spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {});
        Ok(hands)
    }

    /// Tells Hyprland whose shortcuts these are. After a new configuration, it has
    /// forgotten.
    pub fn rule(&self) {
        for name in &self.names {
            let (name, shortcuts) = (lua(name), self.shortcuts);
            let _ = windows::run(&format!("hl.device({{name={name},keybinds={shortcuts}}})"));
        }
    }

    /// Plugs in a keyboard with these symbols.
    fn connect(&self, keymap: &str) -> Result<()> {
        let mut file = tempfile::tempfile()?;
        file.write_all(keymap.as_bytes())?;
        file.write_all(&[0])?;
        // Its only format is X11's.
        self.keyboard
            .keymap(1, file.as_fd(), keymap.len() as u32 + 1);
        self.connection.flush()?;
        Ok(())
    }

    fn now(&self) -> u32 {
        self.begin.elapsed().as_millis() as u32
    }

    fn hold(&self, state: &mut Held, modifiers: u32) {
        if state.modifiers != modifiers {
            state.modifiers = modifiers;
            self.keyboard.modifiers(modifiers, 0, 0, 0);
        }
    }

    /// Does what the viewer did, in the words of the protocol.
    pub fn post(&self, kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> bool {
        let state = &mut *self.state.lock().unwrap();
        let bits = keys::held(modifiers);
        let time = self.now();
        match kind {
            b'M' => {
                self.hold(state, bits);
                let place = |x: i32| x.clamp(0, 65535) as u32;
                self.pointer
                    .motion_absolute(time, place(a), place(b), 65535, 65535);
                self.pointer.frame();
            }
            b'B' => {
                self.hold(state, bits);
                // Left, right and middle, as Linux counts them, too.
                let button = 0x110 + a as u32;
                let pressed = if b != 0 {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                self.pointer.button(time, button, pressed);
                self.pointer.frame();
            }
            b'K' => {
                let Some(code) = keys::code(a) else {
                    return false;
                };
                // Apps repeat a key by themselves while it is held.
                if c != 0 {
                    return true;
                }
                if keys::SPARE.contains(&code)
                    && std::mem::take(&mut state.writes)
                    && self.connect(&keys::keymap(&[])).is_err()
                {
                    return false;
                }
                match (keys::modifier(a).map(keys::held), b != 0) {
                    (Some(own), true) => state.down |= own,
                    (Some(own), false) => state.down &= !own,
                    // Whoever sits here may have used their keyboard since.
                    (None, true) => {
                        state.modifiers = !bits;
                        self.hold(state, bits | keys::lock(code));
                    }
                    (None, false) => {}
                }
                self.keyboard.key(time, code, b as u32);
                if b == 0 || keys::modifier(a).is_some() {
                    self.hold(state, state.down);
                }
            }
            b'W' => {
                self.hold(state, bits);
                let Ok(phase) = Phase::try_from(c) else {
                    return false;
                };
                self.scroll(state, [a, b], phase, time);
            }
            _ => return false,
        }
        self.connection.flush().is_ok()
    }

    fn scroll(&self, state: &mut Held, by: [i32; 2], phase: Phase, time: u32) {
        let axes = [Axis::VerticalScroll, Axis::HorizontalScroll];
        let source = match phase {
            Phase::Wheel => AxisSource::Wheel,
            // The app sees for itself that they rest.
            Phase::Rests => return,
            _ => AxisSource::Finger,
        };
        self.pointer.axis_source(source);
        for ((axis, points), rest) in axes.into_iter().zip(by).zip(&mut state.rest) {
            // Linux counts down and to the right.
            let distance = f64::from(-points) * DISTANCE / f64::from(STEP);
            match phase {
                Phase::Wheel if points != 0 => {
                    let steps = steps(rest, points);
                    if steps != 0 {
                        self.pointer.axis_discrete(time, axis, distance, -steps);
                    } else {
                        self.pointer.axis(time, axis, distance);
                    }
                }
                // From here on, the app decides how far it goes.
                Phase::Ended => self.pointer.axis_stop(time, axis),
                Phase::Began | Phase::Moved if points != 0 => {
                    self.pointer.axis(time, axis, distance * FINGERS);
                }
                _ => {}
            }
        }
        self.pointer.frame();
    }

    /// Writes characters that may not have a key.
    pub fn text(&self, text: &str) -> bool {
        let state = &mut *self.state.lock().unwrap();
        for (keymap, codes) in keys::typed(text) {
            self.hold(state, 0);
            state.writes = true;
            if self.connect(&keymap).is_err() {
                return false;
            }
            for code in codes {
                for down in [1, 0] {
                    self.keyboard.key(self.now(), code, down);
                }
            }
            if self.connection.flush().is_err() {
                return false;
            }
            // Apps for X11 hear about the keyboard on another way than about keys.
            thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

/// The viewer counts a tenth of what fingers do on Linux as a step.
const FINGERS: f64 = 10. / DISTANCE;

/// Whole steps of the wheel, if these points complete one.
fn steps(rest: &mut i32, points: i32) -> i32 {
    // Turning back starts over.
    if rest.signum() * points.signum() < 0 {
        *rest = 0;
    }
    *rest += points;
    let steps = *rest / STEP;
    *rest %= STEP;
    steps
}

fn bind(globals: &GlobalList, handle: &QueueHandle<State>, state: &mut State) {
    let registry = globals.registry();
    for global in globals.contents().clone_list() {
        // The name comes with the fourth version.
        if global.interface == "wl_output" && global.version >= 4 {
            let output = registry.bind(global.name, 4, handle, state.screens.len());
            state.screens.push((output, String::new()));
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.screens[*index].1 = name;
        }
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: Pointers);
delegate_noop!(State: Pointer);
delegate_noop!(State: Keyboards);
delegate_noop!(State: Keyboard);

#[test]
fn a_wheel_with_fine_steps() {
    let mut rest = 0;
    let taken: Vec<_> = [12, 12, 12, 36, 80, -8, -36]
        .map(|points| steps(&mut rest, points))
        .into();
    assert_eq!(taken, [0, 0, 1, 1, 2, 0, -1]);
}
