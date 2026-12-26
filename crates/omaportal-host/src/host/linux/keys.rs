//! The keymap that goes with the keys of a viewer says the same as they do, whatever
//! keyboard this computer has.
pub use super::super::keys::*;
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};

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

#[test]
fn modifiers_have_their_bits() {
    assert_eq!(held(SHIFT | COMMAND), 65);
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
