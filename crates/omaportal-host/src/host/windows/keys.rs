//! The same keys as Windows calls them. A key there is what it writes, and where that is
//! depends on the keyboard that somebody chose for this computer.
pub use super::super::keys::*;
use crate::protocol::SHIFT;
use ::windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetKeyboardLayout, HKL, MAPVK_VK_TO_CHAR, MapVirtualKeyExW, VkKeyScanExW,
    },
    WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

/// What Windows calls each key of an American keyboard.
#[rustfmt::skip]
const KEYS: [u8; 128] = [
    // a s d f h g z x c v § b q w e r
    b'A', b'S', b'D', b'F', b'H', b'G', b'Z', b'X', b'C', b'V', 0xe2, b'B', b'Q', b'W', b'E', b'R',
    // y t 1 2 3 4 6 5 = 9 7 - 8 0 ] o
    b'Y', b'T', b'1', b'2', b'3', b'4', b'6', b'5', 0xbb, b'9', b'7', 0xbd, b'8', b'0', 0xdd, b'O',
    // u [ i p Return l j ' k ; \ , / n m .
    b'U', 0xdb, b'I', b'P', 0x0d, b'L', b'J', 0xde, b'K', 0xba, 0xdc, 0xbc, 0xbf, b'N', b'M', 0xbe,
    // Tab Space ` Backspace - Escape Super Super Shift Caps Alt Ctrl Shift Alt Ctrl -
    0x09, 0x20, 0xc0, 0x08, 0, 0x1b, 0x5c, 0x5b, 0xa0, 0x14, 0xa4, 0xa2, 0xa1, 0xa5, 0xa3, 0,
    // F17 . - * - + - NumLock VolumeUp VolumeDown Mute / Enter - - -
    0x80, 0x6e, 0, 0x6a, 0, 0x6b, 0, 0x90, 0xaf, 0xae, 0xad, 0x6f, 0x0d, 0, 0x6d, 0x81,
    // F19 = 0 1 2 3 4 5 6 7 F20 8 9 ¥ _ ,
    0x82, 0x92, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x83, 0x68, 0x69, 0xdc, 0xe2, 0x6c,
    // F5 F6 F7 F3 F8 F9 Eisu F11 Kana Print F16 ScrollLock - F10 Menu F12
    0x74, 0x75, 0x76, 0x72, 0x77, 0x78, 0x1d, 0x7a, 0x1c, 0x2c, 0x7f, 0x91, 0, 0x79, 0x5d, 0x7b,
    // - Pause Insert Home PageUp Delete F4 End F2 PageDown F1 Left Right Down Up -
    0, 0x13, 0x2d, 0x24, 0x21, 0x2e, 0x73, 0x23, 0x71, 0x22, 0x70, 0x25, 0x27, 0x28, 0x26, 0,
];
const ENTER: i32 = 76;

/// What the keys with signs write, alone and with Shift.
const SIGNS: [(u8, &str); 22] = [
    (b'1', "1!"),
    (b'2', "2@"),
    (b'3', "3#"),
    (b'4', "4$"),
    (b'5', "5%"),
    (b'6', "6^"),
    (b'7', "7&"),
    (b'8', "8*"),
    (b'9', "9("),
    (b'0', "0)"),
    (0xbd, "-_"),
    (0xbb, "=+"),
    (0xdb, "[{"),
    (0xdd, "]}"),
    (0xdc, "\\|"),
    (0xba, ";:"),
    (0xde, "'\""),
    (0xbc, ",<"),
    (0xbe, ".>"),
    (0xbf, "/?"),
    (0xc0, "`~"),
    (0x20, "  "),
];

/// What a key writes on an American keyboard, which is what the viewer goes by.
fn written(key: u8, shift: bool) -> Option<char> {
    if key.is_ascii_uppercase() {
        let small = key.to_ascii_lowercase();
        return Some(if shift { key } else { small }.into());
    }
    let (_, signs) = SIGNS.iter().find(|(known, _)| *known == key)?;
    signs.chars().nth(shift.into())
}

/// How to do what the viewer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
    /// Windows' number of a key, and whether it isn't among the first ones that computers
    /// had. Some have the same number as one of those.
    Key(u8, bool),
    /// No single key here writes this.
    Letter(char),
}

/// The keyboard that somebody chose for the window in front.
#[derive(Clone, Copy)]
pub struct Layout(HKL);

impl Layout {
    pub fn now() -> Self {
        // SAFETY: It only asks.
        unsafe {
            Self(GetKeyboardLayout(GetWindowThreadProcessId(
                GetForegroundWindow(),
                None,
            )))
        }
    }

    /// Whether an input method makes words of what is typed. The viewer has one of its own,
    /// and what comes from there is complete.
    pub fn composes(self) -> bool {
        // Chinese, Japanese and Korean.
        matches!(self.0.0 as usize & 0x3ff, 0x04 | 0x11 | 0x12)
    }

    /// The key that writes this, and what has to be held. None if there isn't one, or if it
    /// waits for another letter.
    fn find(self, letter: char) -> Option<(u8, u8)> {
        let unit = u16::try_from(u32::from(letter)).ok()?;
        // SAFETY: It only asks.
        let found = unsafe { VkKeyScanExW(unit, self.0) };
        let [key, held] = found.to_le_bytes();
        let writes = unsafe { MapVirtualKeyExW(key.into(), MAPVK_VK_TO_CHAR, Some(self.0)) };
        (found != -1 && writes >> 31 == 0).then_some((key, held))
    }
}

/// What to press for a key of the viewer while these are held.
pub fn stroke(key: i32, modifiers: i32, layout: Layout) -> Option<Stroke> {
    translate(key, modifiers, layout.composes(), |letter| {
        layout.find(letter)
    })
}

fn translate(
    key: i32,
    modifiers: i32,
    composes: bool,
    find: impl Fn(char) -> Option<(u8, u8)>,
) -> Option<Stroke> {
    let number = *KEYS.get(usize::try_from(key).ok()?)?;
    let shift = modifiers & SHIFT != 0;
    let plain = modifiers & !SHIFT == 0;
    let Some(letter) = written(number, shift && plain) else {
        let further = key == ENTER
            || matches!(number, 0x21..=0x2e | 0x5b..=0x5d | 0x6f | 0x90 | 0xa3 | 0xa5 | 0xad..=0xaf);
        return (number > 0).then_some(Stroke::Key(number, further));
    };
    let found = find(letter);
    Some(match found {
        // With Ctrl, only the key counts.
        Some((key, _)) if !plain => Stroke::Key(key, false),
        None if !plain => Stroke::Key(number, false),
        Some((key, held)) if !composes && held == u8::from(shift) => Stroke::Key(key, false),
        _ => Stroke::Letter(letter),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::CONTROL;

    #[test]
    fn every_key_is_there() {
        for key in 0..128 {
            let here = KEYS[key as usize] > 0;
            assert_eq!(here, code(key).is_some(), "{key}");
        }
        let stroke = |key| translate(key, 0, false, |_| None);
        assert_eq!(stroke(123), Some(Stroke::Key(0x25, true)));
        assert_eq!(stroke(122), Some(Stroke::Key(0x70, false)));
        assert_eq!(stroke(36), Some(Stroke::Key(0x0d, false)));
        assert_eq!(stroke(76), Some(Stroke::Key(0x0d, true)));
        assert_eq!([-1, 52, 128].map(stroke), [None; 3]);
    }

    #[test]
    fn keys_of_other_keyboards_write_the_same() {
        // On a German one, Z and Y have changed places, and / is above the 7.
        let german = |letter: char| match letter {
            '/' => Some((b'7', 1)),
            '[' => Some((b'8', 6)),
            'z' | 'Z' => Some((b'Z', letter.is_uppercase().into())),
            _ => None,
        };
        let (z, slash, bracket) = (6, 44, 33);
        let press = |key, modifiers| translate(key, modifiers, false, german).unwrap();
        assert_eq!(press(z, 0), Stroke::Key(b'Z', false));
        assert_eq!(press(z, SHIFT), Stroke::Key(b'Z', false));
        assert_eq!(press(z, CONTROL | SHIFT), Stroke::Key(b'Z', false));
        assert_eq!(press(slash, 0), Stroke::Letter('/'));
        assert_eq!(press(slash, SHIFT), Stroke::Letter('?'));
        assert_eq!(press(slash, CONTROL), Stroke::Key(b'7', false));
        assert_eq!(press(bracket, 0), Stroke::Letter('['));
        // An input method would take it.
        let press = |modifiers| translate(z, modifiers, true, german).unwrap();
        assert_eq!(press(SHIFT), Stroke::Letter('Z'));
        assert_eq!(press(CONTROL), Stroke::Key(b'Z', false));
    }
}
