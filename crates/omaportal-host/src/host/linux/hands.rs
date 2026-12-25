//! A pointer and a keyboard for the viewer. Hyprland has one pointer and one focus
//! for everyone, so they move for whoever sits at this computer, too.
use super::{keys, stage::lua, windows};
use crate::protocol::Phase;
use anyhow::{Context, Result};
use omaportal_session::hyprland;
use std::{
    collections::BTreeMap,
    io::Write,
    os::fd::AsFd,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_output::{self, WlOutput},
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry::{self, WlRegistry},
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

/// The screens that there are at the moment.
#[derive(Default)]
struct Screens {
    all: Mutex<Vec<Screen>>,
    news: Condvar,
}
struct Screen {
    /// What the compositor calls it.
    number: u32,
    output: WlOutput,
    name: String,
}
impl Screens {
    fn find(&self, name: &str) -> Option<WlOutput> {
        let all = self.all.lock().unwrap();
        let unknown = |all: &mut Vec<Screen>| !all.iter().any(|s| s.name == name);
        // Hyprland may have told others about a new one first.
        let patience = Duration::from_secs(1);
        let (all, _) = self
            .news
            .wait_timeout_while(all, patience, unknown)
            .unwrap();
        Some(all.iter().find(|s| s.name == name)?.output.clone())
    }
}
#[derive(Default)]
struct State(Arc<Screens>);

pub struct Hands {
    connection: Connection,
    handle: QueueHandle<State>,
    screens: Arc<Screens>,
    seat: WlSeat,
    pointers: Pointers,
    pointer: Mutex<Pointer>,
    /// They take turns with new symbols. Hyprland only tells an input method about those
    /// of a keyboard if another one was used before.
    keyboards: [Keyboard; 2],
    /// What Hyprland calls the keyboards.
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
    /// The keyboard with the symbols of the moment.
    keyboard: usize,
    /// The one that something came from last.
    used: usize,
    /// Which keyboard each key is down on.
    keys: BTreeMap<u32, usize>,
    /// What is left of a step of the wheel, up and to the left.
    rest: [i32; 2],
}

impl Held {
    /// Which keyboard gets new symbols.
    fn turn(&mut self) -> usize {
        self.keyboard = 1 - self.used;
        self.keyboard
    }

    /// Which keyboard this key belongs to. It comes up where it went down.
    fn place(&mut self, code: u32, down: bool) -> usize {
        self.used = if down {
            self.keys.insert(code, self.keyboard);
            self.keyboard
        } else {
            self.keys.remove(&code).unwrap_or(self.keyboard)
        };
        self.used
    }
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
        for global in globals.contents().clone_list() {
            let (number, interface) = (global.name, &global.interface);
            state.add(
                globals.registry(),
                number,
                interface,
                global.version,
                &handle,
            );
        }
        let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
        let pointers: Pointers = globals.bind(&handle, 2..=2, ())?;
        let keyboards: Keyboards = globals.bind(&handle, 1..=1, ())?;
        queue.roundtrip(&mut state)?;
        let screens = state.0.clone();
        let output = screens.find(screen).context(GONE)?;
        let pointer =
            pointers.create_virtual_pointer_with_output(Some(&seat), Some(&output), &handle, ());
        let others = plugged();
        let mut hands = Self {
            pointer: Mutex::new(pointer),
            keyboards: [0; 2].map(|_| keyboards.create_virtual_keyboard(&seat, &handle, ())),
            connection,
            handle,
            screens,
            seat,
            pointers,
            names: vec![],
            shortcuts,
            begin: Instant::now(),
            state: Mutex::default(),
        };
        for keyboard in &hands.keyboards {
            hands.plug(keyboard, &keys::keymap(&[]))?;
        }
        queue.roundtrip(&mut state)?;
        hands.names = plugged();
        hands.names.retain(|name| !others.contains(name));
        hands.rule();
        thread::spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {});
        Ok(hands)
    }

    /// The pointer moves on this screen from now on.
    pub fn aim(&self, screen: &str) -> Result<()> {
        let output = self.screens.find(screen).context(GONE)?;
        let pointer = self.pointers.create_virtual_pointer_with_output(
            Some(&self.seat),
            Some(&output),
            &self.handle,
            (),
        );
        std::mem::replace(&mut *self.pointer.lock().unwrap(), pointer).destroy();
        self.connection.flush()?;
        Ok(())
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
    fn plug(&self, keyboard: &Keyboard, keymap: &str) -> Result<()> {
        let mut file = tempfile::tempfile()?;
        file.write_all(keymap.as_bytes())?;
        file.write_all(&[0])?;
        // Its only format is X11's.
        keyboard.keymap(1, file.as_fd(), keymap.len() as u32 + 1);
        self.connection.flush()?;
        Ok(())
    }

    /// Goes on with these symbols.
    fn change(&self, state: &mut Held, keymap: &str) -> Result<()> {
        let modifiers = state.modifiers;
        self.hold(state, 0);
        self.plug(&self.keyboards[state.turn()], keymap)?;
        self.hold(state, modifiers);
        Ok(())
    }

    fn key(&self, state: &mut Held, code: u32, down: bool) {
        self.keyboards[state.place(code, down)].key(self.now(), code, down as u32);
    }

    fn now(&self) -> u32 {
        self.begin.elapsed().as_millis() as u32
    }

    fn hold(&self, state: &mut Held, modifiers: u32) {
        if state.modifiers != modifiers {
            state.modifiers = modifiers;
            state.used = state.keyboard;
            self.keyboards[state.keyboard].modifiers(modifiers, 0, 0, 0);
        }
    }

    /// Does what the viewer did, in the words of the protocol.
    pub fn post(&self, kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> bool {
        let state = &mut *self.state.lock().unwrap();
        let pointer = &*self.pointer.lock().unwrap();
        let bits = keys::held(modifiers);
        let time = self.now();
        match kind {
            b'M' => {
                self.hold(state, bits);
                let place = |x: i32| x.clamp(0, 65535) as u32;
                pointer.motion_absolute(time, place(a), place(b), 65535, 65535);
                pointer.frame();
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
                pointer.button(time, button, pressed);
                pointer.frame();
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
                    && self.change(state, &keys::keymap(&[])).is_err()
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
                self.key(state, code, b != 0);
                if b == 0 || keys::modifier(a).is_some() {
                    self.hold(state, state.down);
                }
            }
            b'W' => {
                self.hold(state, bits);
                let Ok(phase) = Phase::try_from(c) else {
                    return false;
                };
                scroll(pointer, &mut state.rest, [a, b], phase, time);
            }
            _ => return false,
        }
        self.connection.flush().is_ok()
    }

    /// Writes characters that may not have a key.
    pub fn text(&self, text: &str) -> bool {
        let state = &mut *self.state.lock().unwrap();
        for (keymap, codes) in keys::typed(text) {
            self.hold(state, 0);
            state.writes = true;
            if self.change(state, &keymap).is_err() {
                return false;
            }
            for code in codes {
                for down in [true, false] {
                    self.key(state, code, down);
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

const GONE: &str = "The screen is gone";

fn scroll(pointer: &Pointer, rest: &mut [i32; 2], by: [i32; 2], phase: Phase, time: u32) {
    let axes = [Axis::VerticalScroll, Axis::HorizontalScroll];
    let source = match phase {
        Phase::Wheel => AxisSource::Wheel,
        // The app sees for itself that they rest.
        Phase::Rests => return,
        _ => AxisSource::Finger,
    };
    pointer.axis_source(source);
    for ((axis, points), rest) in axes.into_iter().zip(by).zip(rest) {
        // Linux counts down and to the right.
        let distance = f64::from(-points) * DISTANCE / f64::from(STEP);
        match phase {
            Phase::Wheel if points != 0 => {
                let steps = steps(rest, points);
                if steps != 0 {
                    pointer.axis_discrete(time, axis, distance, -steps);
                } else {
                    pointer.axis(time, axis, distance);
                }
            }
            // From here on, the app decides how far it goes.
            Phase::Ended => pointer.axis_stop(time, axis),
            Phase::Began | Phase::Moved if points != 0 => {
                pointer.axis(time, axis, distance * FINGERS);
            }
            _ => {}
        }
    }
    pointer.frame();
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

impl State {
    fn add(
        &mut self,
        registry: &WlRegistry,
        number: u32,
        interface: &str,
        version: u32,
        handle: &QueueHandle<Self>,
    ) {
        // The name comes with the fourth version.
        if interface == "wl_output" && version >= 4 {
            self.0.all.lock().unwrap().push(Screen {
                number,
                output: registry.bind(number, 4, handle, number),
                name: String::new(),
            });
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => state.add(registry, name, &interface, version, handle),
            wl_registry::Event::GlobalRemove { name } => {
                state.0.all.lock().unwrap().retain(|s| s.number != name);
            }
            _ => {}
        }
    }
}
impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            let mut all = state.0.all.lock().unwrap();
            if let Some(screen) = all.iter_mut().find(|s| s.number == *number) {
                screen.name = name;
                state.0.news.notify_all();
            }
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

#[test]
fn keyboards_take_turns() {
    let mut held = Held::default();
    // Nothing came from the second one yet, so it can change once more.
    assert_eq!([held.turn(), held.turn()], [1, 1]);
    assert_eq!(held.place(30, true), 1);
    assert_eq!(held.turn(), 0);
    assert_eq!(held.place(183, true), 0);
    assert_eq!(held.place(30, false), 1);
    assert_eq!(held.place(183, false), 0);
    assert_eq!(held.turn(), 1);
}
