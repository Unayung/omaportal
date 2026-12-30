//! What a keyboard at the phone would say. Keys come as the Mac's virtual key codes, which
//! say where a key is on an American keyboard.
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use std::collections::BTreeSet;

/// The number of the same key in the tables for USB.
#[rustfmt::skip]
const USAGES: [u8; 128] = [
    // a s d f h g z x c v § b q w e r
    0x04, 0x16, 0x07, 0x09, 0x0b, 0x0a, 0x1d, 0x1b, 0x06, 0x19, 0x64, 0x05, 0x14, 0x1a, 0x08, 0x15,
    // y t 1 2 3 4 6 5 = 9 7 - 8 0 ] o
    0x1c, 0x17, 0x1e, 0x1f, 0x20, 0x21, 0x23, 0x22, 0x2e, 0x26, 0x24, 0x2d, 0x25, 0x27, 0x30, 0x12,
    // u [ i p Return l j ' k ; \ , / n m .
    0x18, 0x2f, 0x0c, 0x13, 0x28, 0x0f, 0x0d, 0x34, 0x0e, 0x33, 0x31, 0x36, 0x38, 0x11, 0x10, 0x37,
    // Tab Space ` Backspace - Escape Cmd Cmd Shift Caps Option Ctrl Shift Option Ctrl -
    0x2b, 0x2c, 0x35, 0x2a, 0, 0x29, 0xe7, 0xe3, 0xe1, 0x39, 0xe2, 0xe0, 0xe5, 0xe6, 0xe4, 0,
    // F17 . - * - + - Clear VolumeUp VolumeDown Mute / Enter - - F18
    0x6c, 0x63, 0, 0x55, 0, 0x57, 0, 0x53, 0x80, 0x81, 0x7f, 0x54, 0x58, 0, 0x56, 0x6d,
    // F19 = 0 1 2 3 4 5 6 7 F20 8 9 ¥ _ ,
    0x6e, 0x67, 0x62, 0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f, 0x6f, 0x60, 0x61, 0x89, 0x87, 0x85,
    // F5 F6 F7 F3 F8 F9 Eisu F11 Kana F13 F16 F14 - F10 Menu F12
    0x3e, 0x3f, 0x40, 0x3c, 0x41, 0x42, 0x91, 0x44, 0x90, 0x68, 0x6b, 0x69, 0, 0x43, 0x65, 0x45,
    // - F15 Help Home PageUp Delete F4 End F2 PageDown F1 Left Right Down Up -
    0, 0x6a, 0x49, 0x4a, 0x4b, 0x4c, 0x3d, 0x4d, 0x3b, 0x4e, 0x3a, 0x50, 0x4f, 0x51, 0x52, 0,
];

fn usage(key: i32) -> Option<u8> {
    let usage = *USAGES.get(usize::try_from(key).ok()?)?;
    (usage > 0).then_some(usage)
}

/// The keys that hold these, the left one of each pair.
fn holders(modifiers: i32) -> impl Iterator<Item = u8> {
    let all = [
        (CONTROL, 0xe0),
        (SHIFT, 0xe1),
        (OPTION, 0xe2),
        (COMMAND, 0xe3),
    ];
    all.into_iter()
        .filter(move |(flag, _)| modifiers & flag != 0)
        .map(|(_, usage)| usage)
}

pub type Down = BTreeSet<u8>;

#[derive(Default)]
pub struct Keyboard {
    keys: Down,
    /// Shift and the like, which are down themselves.
    own: Down,
    /// Those that only came along with another key.
    lent: Down,
}
impl Keyboard {
    /// What is down after each step. The phone only sees a shortcut if what is held for
    /// it goes down first and comes up last.
    pub fn press(&mut self, key: i32, down: bool, modifiers: i32) -> Vec<Down> {
        let Some(usage) = usage(key) else {
            return vec![];
        };
        let mut steps = vec![self.down()];
        if usage >= 0xe0 {
            change(&mut self.own, usage, down);
        } else if down {
            // Of a pair, either one is enough.
            let own = |usage: &u8| self.own.contains(usage) || self.own.contains(&(usage + 4));
            self.lent = holders(modifiers).filter(|usage| !own(usage)).collect();
            steps.push(self.down());
            self.keys.insert(usage);
        } else {
            self.keys.remove(&usage);
            steps.push(self.down());
            if self.keys.is_empty() {
                self.lent.clear();
            }
        }
        steps.push(self.down());
        steps.dedup();
        // The phone knows how it was before.
        steps.split_off(1)
    }

    fn down(&self) -> Down {
        let all = [&self.keys, &self.own, &self.lent];
        all.into_iter().flatten().copied().collect()
    }
}
fn change(keys: &mut Down, usage: u8, down: bool) {
    if down {
        keys.insert(usage);
    } else {
        keys.remove(&usage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: i32 = 9;

    #[test]
    fn keys_of_both_tables() {
        // Apple's numbers, and those of the USB forum.
        for (mac, usb) in [
            (0, 0x04),
            (6, 0x1d),
            (V, 0x19),
            (16, 0x1c),
            (18, 0x1e),
            (29, 0x27),
            (36, 0x28),
            (48, 0x2b),
            (49, 0x2c),
            (51, 0x2a),
            (53, 0x29),
            (55, 0xe3),
            (61, 0xe6),
            (76, 0x58),
            (79, 0x6d),
            (96, 0x3e),
            (111, 0x45),
            (117, 0x4c),
            (122, 0x3a),
            (123, 0x50),
            (126, 0x52),
        ] {
            assert_eq!(usage(mac), Some(usb), "{mac}");
        }
        for key in [-1, 52, 63, 127, 128, i32::MAX] {
            assert_eq!(usage(key), None);
        }
        // No two keys are the same.
        let all: Vec<_> = (0..128).filter_map(usage).collect();
        assert_eq!(all.iter().copied().collect::<Down>().len(), all.len());
    }

    #[test]
    fn what_is_held_goes_down_first_and_comes_up_last() {
        let mut keyboard = Keyboard::default();
        let mut press = |key, down, modifiers, steps: &[&[u8]]| {
            let made = keyboard.press(key, down, modifiers);
            let made: Vec<Vec<u8>> = made.into_iter().map(Vec::from_iter).collect();
            assert_eq!(made, steps);
        };
        // From a menu or a paste, which presses only one key.
        press(V, true, COMMAND, &[&[0xe3], &[0x19, 0xe3]]);
        press(V, false, COMMAND, &[&[0xe3], &[]]);
        // From a keyboard.
        press(54, true, COMMAND, &[&[0xe7]]);
        press(V, true, COMMAND, &[&[0x19, 0xe7]]);
        press(54, false, 0, &[&[0x19]]);
        press(V, false, 0, &[&[]]);
        // Two keys at once, as anybody types who is fast.
        press(0, true, 0, &[&[0x04]]);
        press(1, true, SHIFT, &[&[0x04, 0xe1], &[0x04, 0x16, 0xe1]]);
        press(0, false, SHIFT, &[&[0x16, 0xe1]]);
        press(1, false, 0, &[&[0xe1], &[]]);
        // Nothing to tell.
        press(127, true, 0, &[]);
        press(1, false, 0, &[]);
    }
}
