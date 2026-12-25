//! Keys come as the Mac's virtual key codes, which say where a key is on an American
//! keyboard. The keymap that goes with them says the same, whatever keyboard this
//! computer has.
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

/// Linux's code of the same key. The other half is for keys that Macs don't have.
#[rustfmt::skip]
const CODES: [u8; 128] = [
    // a s d f h g z x c v § b q w e r
    30, 31, 32, 33, 35, 34, 44, 45, 46, 47, 86, 48, 16, 17, 18, 19,
    // y t 1 2 3 4 6 5 = 9 7 - 8 0 ] o
    21, 20, 2, 3, 4, 5, 7, 6, 13, 10, 8, 12, 9, 11, 27, 24,
    // u [ i p Return l j ' k ; \ , / n m .
    22, 26, 23, 25, 28, 38, 36, 40, 37, 39, 43, 51, 53, 49, 50, 52,
    // Tab Space ` Backspace - Escape Super Super Shift Caps Alt Ctrl Shift Alt Ctrl -
    15, 57, 41, 14, 0, 1, 126, 125, 42, 58, 56, 29, 54, 100, 97, 0,
    // F17 . - * - + - NumLock VolumeUp VolumeDown Mute / Enter - - -
    187, 83, 0, 55, 0, 78, 0, 69, 115, 114, 113, 98, 96, 0, 74, 188,
    // F19 = 0 1 2 3 4 5 6 7 F20 8 9 ¥ _ ,
    189, 117, 82, 79, 80, 81, 75, 76, 77, 71, 190, 72, 73, 124, 89, 121,
    // F5 F6 F7 F3 F8 F9 Eisu F11 Kana Print F16 ScrollLock - F10 Menu F12
    63, 64, 65, 61, 66, 67, 94, 87, 92, 99, 186, 70, 0, 68, 127, 88,
    // - Pause Insert Home PageUp Delete F4 End F2 PageDown F1 Left Right Down Up -
    0, 119, 110, 102, 104, 111, 62, 107, 60, 109, 59, 105, 106, 108, 103, 0,
];

pub fn code(key: i32) -> Option<u32> {
    let code = *CODES.get(usize::try_from(key).ok()?)?;
    (code > 0).then_some(code.into())
}

/// What the key itself holds, if it is one of these.
pub fn modifier(key: i32) -> Option<i32> {
    Some(match key {
        54 | 55 => COMMAND,
        56 | 60 => SHIFT,
        58 | 61 => OPTION,
        59 | 62 => CONTROL,
        _ => return None,
    })
}

/// What is held for the app when the viewer holds Super. That works desktops, and the
/// one here is out of sight for someone who only has a window of it. With a key or a
/// button, it stands for a shortcut of the app, as on a Mac. In a terminal, programs
/// have those with letters, and it takes its own with Shift.
pub fn shortcut(kind: u8, key: i32, modifiers: i32, terminal: impl FnOnce() -> bool) -> i32 {
    let rest = modifiers & !COMMAND;
    // Q to P, A to L, and Z to M.
    let letter = matches!(code(key), Some(16..=25 | 30..=38 | 44..=50));
    match kind {
        _ if rest == modifiers => rest,
        b'K' if letter && terminal() => rest | CONTROL | SHIFT,
        b'K' | b'B' | b'W' => rest | CONTROL,
        _ => rest,
    }
}

/// Whether this closes the window in front, as it does on the desktop of Omarchy. On a
/// Mac it means about the same. Many apps have no key of their own for that.
pub fn closes(key: i32, modifiers: i32) -> bool {
    matches!(key, W | Q) && modifiers == COMMAND
}

const Q: i32 = 12;
const W: i32 = 13;
const U: i32 = 32;
const BACKSPACE: i32 = 51;
const HOME: i32 = 115;
const DELETE: i32 = 117;
const END: i32 = 119;
const LEFT: i32 = 123;
const RIGHT: i32 = 124;
const DOWN: i32 = 125;
const UP: i32 = 126;

/// The viewer runs on a Mac, and whoever types there is used to that.
pub static MAC: AtomicBool = AtomicBool::new(false);

/// What does here what these keys do on a Mac. They move and delete by words with
/// Option, and as far as the line or the text goes with Cmd.
fn habit(key: i32, modifiers: i32, terminal: impl Fn() -> bool) -> (i32, i32) {
    let shift = modifiers & SHIFT;
    match (key, modifiers & !SHIFT) {
        // Programs in a terminal have it on Alt, too.
        (BACKSPACE, OPTION) if terminal() => (key, modifiers),
        (BACKSPACE | DELETE | LEFT | RIGHT, OPTION) => (key, shift | CONTROL),
        (BACKSPACE, COMMAND) if terminal() => (U, CONTROL),
        (BACKSPACE, COMMAND) => (key, SHIFT | CONTROL),
        (LEFT, COMMAND) => (HOME, shift),
        (RIGHT, COMMAND) => (END, shift),
        (UP, COMMAND) => (HOME, shift | CONTROL),
        (DOWN, COMMAND) => (END, shift | CONTROL),
        _ => (key, modifiers),
    }
}

/// What the keys that are down at the viewer have become here. They come up as the
/// same, whatever is held by then.
#[derive(Default)]
pub struct Pressed(BTreeMap<i32, i32>);
impl Pressed {
    pub fn down(&mut self, key: i32, modifiers: i32, terminal: impl Fn() -> bool) -> (i32, i32) {
        let (now, modifiers) = match MAC.load(Ordering::Relaxed) {
            true => habit(key, modifiers, &terminal),
            false => (key, modifiers),
        };
        self.0.insert(key, now);
        (now, shortcut(b'K', now, modifiers, terminal))
    }
    /// None if it didn't go down here.
    pub fn up(&mut self, key: i32) -> Option<i32> {
        self.0.remove(&key)
    }
}

/// X11's bits for the same modifiers.
pub fn held(modifiers: i32) -> u32 {
    [(SHIFT, 1), (CONTROL, 4), (OPTION, 8), (COMMAND, 64)]
        .into_iter()
        .filter(|(modifier, _)| modifiers & modifier != 0)
        .map(|(_, bit)| bit)
        .sum()
}

/// X11's bit for Num Lock. The viewer has looked at its own, and only sends these keys
/// if they are numbers.
pub fn lock(code: u32) -> u32 {
    if matches!(code, 71..=83) { 16 } else { 0 }
}

/// F13 to F24 also write text that has no keys. Chromium leaves out every key that it
/// doesn't know, and these are the ones that nobody misses.
pub const SPARE: std::ops::RangeInclusive<u32> = 183..=194;

/// An American keyboard whose spare keys write these characters.
pub fn keymap(text: &[char]) -> String {
    let mut symbols = String::new();
    for (key, c) in (13..).zip(text).take(SPARE.count()) {
        // X11 calls Unicode by its number.
        symbols += &format!("key <FK{key}> {{ [ U{:04X} ] }};\n", u32::from(*c));
    }
    format!(
        "xkb_keymap {{\n\
         xkb_keycodes {{ include \"evdev+aliases(qwerty)\" }};\n\
         xkb_types {{ include \"complete\" }};\n\
         xkb_compat {{ include \"complete\" }};\n\
         xkb_symbols {{ include \"pc+us+inet(evdev)\"\n{symbols}}};\n\
         }};\n"
    )
}

/// The characters in portions that one keymap can hold, and the codes that then
/// write them.
pub fn typed(text: &str) -> Vec<(String, Vec<u32>)> {
    let mut parts: Vec<(Vec<char>, Vec<u32>)> = vec![];
    for c in text.chars() {
        let full =
            |(known, _): &(Vec<char>, _)| !known.contains(&c) && known.len() == SPARE.count();
        if parts.last().is_none_or(full) {
            parts.push(Default::default());
        }
        let (known, codes) = parts.last_mut().unwrap();
        let at = known.iter().position(|k| *k == c).unwrap_or_else(|| {
            known.push(c);
            known.len() - 1
        });
        codes.push(SPARE.start() + at as u32);
    }
    let map = |(known, codes): (Vec<char>, _)| (keymap(&known), codes);
    parts.into_iter().map(map).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_both_systems() {
        // Apple's numbers, and those in Linux's input-event-codes.h.
        for (mac, linux) in [
            (0, 30),
            (6, 44),
            (9, 47),
            (16, 21),
            (36, 28),
            (48, 15),
            (51, 14),
            (53, 1),
            (55, 125),
            (61, 100),
            (96, 63),
            (103, 87),
            (111, 88),
            (117, 111),
            (122, 59),
            (123, 105),
            (126, 103),
        ] {
            assert_eq!(code(mac), Some(linux), "{mac}");
        }
        assert_eq!([-1, 52, 127, 128].map(code), [None; 4]);
        let mut all: Vec<_> = (0..128).filter_map(code).collect();
        let count = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count, "two keys are the same");
        assert_eq!(modifier(55), Some(COMMAND));
        assert_eq!(held(SHIFT | COMMAND), 65);
    }

    #[test]
    fn super_is_control_for_an_app() {
        let held = |kind, key, modifiers| shortcut(kind, key, modifiers, || false);
        assert_eq!(held(b'K', 8, COMMAND), CONTROL);
        assert_eq!(held(b'K', 17, COMMAND | SHIFT), CONTROL | SHIFT);
        assert_eq!(held(b'B', 0, COMMAND), CONTROL);
        assert_eq!(held(b'M', 900, COMMAND | SHIFT), SHIFT);
        let terminal = |key, modifiers| shortcut(b'K', key, modifiers, || true);
        assert_eq!(terminal(9, COMMAND), CONTROL | SHIFT);
        // The size of its text.
        assert_eq!(terminal(24, COMMAND), CONTROL);
        // Everything else is as it was pressed.
        assert_eq!(terminal(8, CONTROL), CONTROL);
    }

    #[test]
    fn keys_of_a_mac_do_the_same_here() {
        let app = |key, modifiers| habit(key, modifiers, || false);
        let terminal = |key, modifiers| habit(key, modifiers, || true);
        // By words.
        for key in [LEFT, RIGHT, BACKSPACE, DELETE] {
            assert_eq!(app(key, OPTION), (key, CONTROL));
        }
        assert_eq!(app(LEFT, OPTION | SHIFT), (LEFT, CONTROL | SHIFT));
        assert_eq!(terminal(RIGHT, OPTION), (RIGHT, CONTROL));
        assert_eq!(terminal(BACKSPACE, OPTION), (BACKSPACE, OPTION));
        // To the ends of the line and of everything.
        assert_eq!(app(LEFT, COMMAND), (HOME, 0));
        assert_eq!(app(RIGHT, COMMAND | SHIFT), (END, SHIFT));
        assert_eq!(app(UP, COMMAND), (HOME, CONTROL));
        assert_eq!(app(DOWN, COMMAND | SHIFT), (END, CONTROL | SHIFT));
        assert_eq!(app(BACKSPACE, COMMAND), (BACKSPACE, CONTROL | SHIFT));
        assert_eq!(terminal(BACKSPACE, COMMAND), (U, CONTROL));
        // Editors move lines with the first one, on both systems.
        for (key, modifiers) in [(UP, OPTION), (LEFT, COMMAND | OPTION), (8, COMMAND)] {
            assert_eq!(app(key, modifiers), (key, modifiers));
        }
    }

    #[test]
    fn a_key_comes_up_as_what_went_down() {
        let mut pressed = Pressed::default();
        let app = || false;
        assert_eq!(pressed.down(LEFT, COMMAND, app), (LEFT, CONTROL));
        assert_eq!(pressed.up(LEFT), Some(LEFT));
        MAC.store(true, Ordering::Relaxed);
        assert_eq!(pressed.down(LEFT, COMMAND, app), (HOME, 0));
        assert_eq!(pressed.down(8, COMMAND, app), (8, CONTROL));
        MAC.store(false, Ordering::Relaxed);
        assert_eq!([LEFT, 8].map(|key| pressed.up(key)), [HOME, 8].map(Some));
        assert_eq!(pressed.up(LEFT), None);
    }

    #[test]
    fn super_with_two_letters_closes_the_window() {
        assert!(closes(W, COMMAND) && closes(Q, COMMAND));
        // A browser closes just the tab.
        assert!(!closes(W, CONTROL) && !closes(Q, 0));
        assert!(!closes(Q, COMMAND | SHIFT) && !closes(8, COMMAND));
    }

    #[test]
    fn text_becomes_keys() {
        let parts = typed("你好你");
        assert_eq!(parts.len(), 1);
        let (map, codes) = &parts[0];
        assert_eq!(codes, &[183, 184, 183]);
        assert!(map.contains("key <FK13> { [ U4F60 ] };\nkey <FK14> { [ U597D ] };"));
        let long: String = (0..14)
            .map(|i| char::from_u32(0x4E00 + i).unwrap())
            .collect();
        let parts = typed(&long);
        assert_eq!(parts.iter().map(|p| p.1.len()).collect::<Vec<_>>(), [12, 2]);
        assert_eq!(*parts[0].1.last().unwrap(), *SPARE.end());
    }
}
