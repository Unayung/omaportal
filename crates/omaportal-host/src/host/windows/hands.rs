//! A pointer and a keyboard for the viewer. Windows has one of each for everyone, so they
//! move for whoever sits at this computer, too.
use super::keys::{self, Layout, Stroke};
use crate::protocol::{COMMAND, CONTROL, OPTION, Phase, SHIFT};
use ::windows::Win32::{
    Foundation::{POINT, RECT},
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
            MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
            MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        },
    },
};
use std::{collections::BTreeMap, sync::Mutex};

/// Points for a step of the wheel, as the viewer counts them, and what Windows counts.
const STEP: i32 = 36;
const WHEEL: i32 = 120;

/// What can be held with another key, and the key for each on the left side.
const HELD: [(i32, u8); 4] = [
    (SHIFT, 0xa0),
    (CONTROL, 0xa2),
    (OPTION, 0xa4),
    (COMMAND, 0x5b),
];
const RETURN: Stroke = Stroke::Key(0x0d, false);
const TAB: Stroke = Stroke::Key(0x09, false);

#[derive(Default)]
struct State {
    /// Which of these are down here, and what they are.
    held: BTreeMap<i32, Stroke>,
    /// Those that the viewer has down. Some only come along with other keys.
    own: BTreeMap<i32, Stroke>,
    /// What went down for each key of the viewer.
    down: BTreeMap<i32, Stroke>,
    /// Where the viewer's pointer is on the picture.
    place: (i32, i32),
    /// What is left of a step of the wheel, up and to the left.
    rest: [i32; 2],
}

#[derive(Default)]
pub struct Hands(Mutex<State>);

fn send(inputs: &[INPUT]) -> bool {
    // SAFETY: Windows only reads them.
    let taken = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    taken as usize == inputs.len()
}

/// The pointer moves by zero pixels. Windows only lets a program change what is in front if
/// it had the last input.
pub fn touch() {
    send(&[mouse(MOUSE_EVENT_FLAGS(0), 0, (0, 0))]);
}

fn mouse(what: MOUSE_EVENT_FLAGS, data: i32, (dx, dy): (i32, i32)) -> INPUT {
    let mi = MOUSEINPUT {
        dx,
        dy,
        mouseData: data as u32,
        dwFlags: what,
        ..Default::default()
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    }
}

fn keyboard(key: u8, scan: u16, what: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT {
        wVk: VIRTUAL_KEY(key.into()),
        wScan: scan,
        dwFlags: what,
        ..Default::default()
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

/// One key, or a letter that has none.
fn strike(stroke: Stroke, down: bool) -> Vec<INPUT> {
    let up = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    match stroke {
        Stroke::Key(key, further) => {
            // SAFETY: It only asks.
            let scan = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) } as u16;
            let further = if further {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            vec![keyboard(key, scan, up | further)]
        }
        Stroke::Letter(letter) => {
            let mut units = [0; 2];
            let units = letter.encode_utf16(&mut units).iter();
            units
                .map(|unit| keyboard(0, *unit, KEYEVENTF_UNICODE | up))
                .collect()
        }
    }
}

/// What Windows calls a place on the picture, which shows this part of all screens.
fn position((x, y): (i32, i32), area: &RECT) -> (i32, i32) {
    // SAFETY: These only ask.
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    (
        scaled(x, (area.left, area.right), (left, width)),
        scaled(y, (area.top, area.bottom), (top, height)),
    )
}

/// The pixel that this part of the way from the first to the last one is.
fn pixel(part: i32, (first, end): (i32, i32)) -> i32 {
    let len = i64::from((end - first).max(1));
    first + (i64::from(part.clamp(0, 65535)) * len / 65536) as i32
}

/// The middle of that pixel.
fn scaled(part: i32, within: (i32, i32), (start, all): (i32, i32)) -> i32 {
    let pixel = i64::from(pixel(part, within) - start);
    ((2 * pixel + 1) * 32768 / i64::from(all.max(1))) as i32
}

impl State {
    /// Has just these held.
    fn hold(&mut self, modifiers: i32) {
        let mut changes = vec![];
        for (bit, left) in HELD {
            let wanted = modifiers & bit != 0;
            if wanted && !self.held.contains_key(&bit) {
                let left = Stroke::Key(left, bit == COMMAND);
                let key = *self.own.get(&bit).unwrap_or(&left);
                changes.extend(strike(key, true));
                self.held.insert(bit, key);
            } else if !wanted && let Some(key) = self.held.remove(&bit) {
                changes.extend(strike(key, false));
            }
        }
        if !changes.is_empty() {
            send(&changes);
        }
    }

    fn own(&self) -> i32 {
        self.own.keys().sum()
    }

    fn key(&mut self, key: i32, down: bool, modifiers: i32) -> bool {
        let layout = Layout::now();
        if let Some(bit) = keys::modifier(key) {
            if down {
                let Some(stroke) = keys::stroke(key, 0, layout) else {
                    return false;
                };
                self.own.insert(bit, stroke);
            } else {
                self.own.remove(&bit);
            }
            // Shift alone switches an input method to another language.
            let alone = layout.composes() && bit == SHIFT && down;
            self.hold(self.own() & if alone { !SHIFT } else { !0 });
            return true;
        }
        if !down {
            let known = self.down.remove(&key);
            let done = known.is_none_or(|stroke| send(&strike(stroke, false)));
            self.hold(self.own() & if layout.composes() { !SHIFT } else { !0 });
            return done;
        }
        let Some(stroke) = keys::stroke(key, modifiers, layout) else {
            return false;
        };
        if let Stroke::Letter(_) = stroke {
            self.hold(0);
            return send(&[strike(stroke, true), strike(stroke, false)].concat());
        }
        self.hold(modifiers);
        self.down.insert(key, stroke);
        send(&strike(stroke, true))
    }

    fn wheel(&mut self, by: [i32; 2]) -> bool {
        // Windows counts to the right.
        let ways = [(MOUSEEVENTF_WHEEL, 1), (MOUSEEVENTF_HWHEEL, -1)];
        let mut turns = vec![];
        for ((way, sign), (points, rest)) in ways.into_iter().zip(by.iter().zip(&mut self.rest)) {
            *rest += points * WHEEL;
            let turn = *rest / STEP;
            *rest %= STEP;
            if turn != 0 {
                turns.push(mouse(way, sign * turn, (0, 0)));
            }
        }
        turns.is_empty() || send(&turns)
    }
}
const GO: MOUSE_EVENT_FLAGS =
    MOUSE_EVENT_FLAGS(MOUSEEVENTF_MOVE.0 | MOUSEEVENTF_ABSOLUTE.0 | MOUSEEVENTF_VIRTUALDESK.0);

impl Hands {
    /// Remembers where the pointer is, while something else is in front.
    pub fn keep_place(&self, x: i32, y: i32) {
        self.0.lock().unwrap().place = (x, y);
    }

    /// Where it is on the desktop, if this part of that is in the picture.
    pub fn place(&self, area: &RECT) -> POINT {
        let (x, y) = self.0.lock().unwrap().place;
        POINT {
            x: pixel(x, (area.left, area.right)),
            y: pixel(y, (area.top, area.bottom)),
        }
    }

    /// Does what the viewer did on the picture of this part of all screens. Without one, the
    /// pointer stays where it is.
    pub fn post(
        &self,
        area: Option<&RECT>,
        kind: u8,
        a: i32,
        b: i32,
        c: i32,
        modifiers: i32,
    ) -> bool {
        let state = &mut *self.0.lock().unwrap();
        if kind == b'M' {
            state.place = (a, b);
        }
        // Whoever sits here may have moved it since.
        let go = area.map(|area| mouse(GO, 0, position(state.place, area)));
        let go = go.as_slice();
        match kind {
            b'M' => send(go),
            b'B' => {
                let button = match (a, b != 0) {
                    (0, true) => MOUSEEVENTF_LEFTDOWN,
                    (0, false) => MOUSEEVENTF_LEFTUP,
                    (1, true) => MOUSEEVENTF_RIGHTDOWN,
                    (1, false) => MOUSEEVENTF_RIGHTUP,
                    (_, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (_, false) => MOUSEEVENTF_MIDDLEUP,
                };
                state.hold(modifiers);
                let done = send(&[go, &[mouse(button, 0, (0, 0))]].concat());
                if b == 0 {
                    state.hold(state.own());
                }
                done
            }
            b'K' => state.key(a, b != 0, modifiers),
            b'W' => match Phase::try_from(c) {
                Ok(Phase::Wheel | Phase::Began | Phase::Moved) => {
                    state.hold(modifiers);
                    let done = send(go) && state.wheel([a, b]);
                    state.hold(state.own());
                    done
                }
                phase => phase.is_ok(),
            },
            _ => false,
        }
    }

    /// Writes characters that may not have a key.
    pub fn text(&self, text: &str) -> bool {
        self.0.lock().unwrap().hold(0);
        let strokes = text.chars().map(|letter| match letter {
            '\n' | '\r' => RETURN,
            '\t' => TAB,
            letter => Stroke::Letter(letter),
        });
        let inputs: Vec<_> = strokes
            .flat_map(|stroke| [strike(stroke, true), strike(stroke, false)].concat())
            .collect();
        inputs.is_empty() || send(&inputs)
    }
}

#[test]
fn places_on_the_picture() {
    // Windows turns them into pixels like this.
    let pixel = |place: i32, all: i32| i64::from(place) * i64::from(all) / 65536;
    for (first, end, all) in [(0, 1920, 1920), (100, 1678, 2560), (2560, 5000, 6000)] {
        for wanted in [first, first + 1, (first + end) / 2, end - 1] {
            // The first part of that pixel, as the viewer counts.
            let part = (i64::from(wanted - first) * 65536 / i64::from(end - first) + 1) as i32;
            let place = scaled(part, (first, end), (0, all));
            assert_eq!(pixel(place, all), i64::from(wanted), "{wanted} of {all}");
        }
    }
    // Other screens may be to the left of the main one.
    let place = scaled(0, (-1920, 0), (-1920, 4480));
    assert_eq!(pixel(place, 4480), 0);
}
