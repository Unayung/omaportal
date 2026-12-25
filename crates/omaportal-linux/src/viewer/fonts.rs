// Cairo draws a string with a single font, and the usual "sans" has no Chinese,
// Japanese or Korean. Ask fontconfig, which Cairo already uses, for one that
// covers the text.
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, c_char, c_int, c_void},
    ptr::null_mut,
};

const SANS: &str = "sans";

type Pattern = *mut c_void;
type CharSet = *mut c_void;
#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcCharSetCreate() -> CharSet;
    fn FcCharSetAddChar(set: CharSet, c: u32) -> c_int;
    fn FcCharSetDestroy(set: CharSet);
    fn FcCharSetIsSubset(part: CharSet, whole: CharSet) -> c_int;
    fn FcPatternCreate() -> Pattern;
    fn FcPatternAddString(p: Pattern, object: *const c_char, s: *const c_char) -> c_int;
    fn FcPatternAddCharSet(p: Pattern, object: *const c_char, set: CharSet) -> c_int;
    fn FcPatternGetCharSet(p: Pattern, object: *const c_char, n: c_int, set: *mut CharSet)
    -> c_int;
    fn FcPatternGetString(
        p: Pattern,
        object: *const c_char,
        n: c_int,
        s: *mut *mut c_char,
    ) -> c_int;
    fn FcPatternDestroy(p: Pattern);
    fn FcConfigSubstitute(config: *mut c_void, p: Pattern, kind: c_int) -> c_int;
    fn FcDefaultSubstitute(p: Pattern);
    fn FcFontMatch(config: *mut c_void, p: Pattern, result: *mut c_int) -> Pattern;
}

/// A family for these characters, and whether it really has them all.
fn covering(text: &str) -> Option<(String, bool)> {
    unsafe {
        let set = FcCharSetCreate();
        let wanted = FcPatternCreate();
        for c in text.chars() {
            FcCharSetAddChar(set, c.into());
        }
        FcPatternAddString(wanted, c"family".as_ptr(), c"sans".as_ptr());
        FcPatternAddCharSet(wanted, c"charset".as_ptr(), set);
        FcConfigSubstitute(null_mut(), wanted, 0);
        FcDefaultSubstitute(wanted);
        let mut result = 0;
        let found = FcFontMatch(null_mut(), wanted, &mut result);
        FcPatternDestroy(wanted);
        if found.is_null() {
            FcCharSetDestroy(set);
            return None;
        }
        let mut has = null_mut();
        let all = FcPatternGetCharSet(found, c"charset".as_ptr(), 0, &mut has) == 0
            && FcCharSetIsSubset(set, has) != 0;
        FcCharSetDestroy(set);
        let mut name = null_mut();
        // The string belongs to the pattern.
        let family = (FcPatternGetString(found, c"family".as_ptr(), 0, &mut name) == 0)
            .then(|| CStr::from_ptr(name).to_string_lossy().into_owned());
        FcPatternDestroy(found);
        family.map(|family| (family, all))
    }
}

/// The signs Mac menus use for keys.
pub const KEY_SIGNS: &str = "⌃⌥⇧⌘↩⇥⌫⎋⌤↖⇞⌦↘⇟←→↓↑";

/// A font family that has them, if there is one.
pub fn key_signs() -> Option<String> {
    thread_local!(static FAMILY: Option<String> =
        covering(KEY_SIGNS).and_then(|(family, all)| all.then_some(family)));
    FAMILY.with(Clone::clone)
}

thread_local!(static FAMILIES: RefCell<HashMap<u32, String>> = RefCell::default());

/// The font family to draw this text with.
pub fn family(text: &str) -> String {
    // The first letter of another script decides. Every font has the general
    // punctuation before it, and no text font has the emoji.
    let Some(c) = text.chars().find(
        |c| matches!(*c, '\u{300}'..='\u{1fff}' | '\u{2c00}'..='\u{d7ff}' | '\u{f900}'..='\u{1cfff}' | '\u{20000}'..),
    ) else {
        return SANS.to_owned();
    };
    FAMILIES.with_borrow_mut(|known| {
        let family = || {
            covering(c.encode_utf8(&mut [0; 4]))
                .map_or_else(|| SANS.to_owned(), |(family, _)| family)
        };
        known.entry(c as u32 >> 8).or_insert_with(family).clone()
    })
}

#[test]
fn latin_needs_no_lookup() {
    for text in ["", "Notes", "Zoë — “résumé” · 100 %", "🎉 party"] {
        assert_eq!(family(text), SANS);
    }
    // Whatever is installed, this answers with a family.
    assert!(!family("備忘錄").is_empty());
    assert_eq!(family("備忘錄"), family("Notes 備"));
    // Nothing has a character that will never exist.
    assert!(covering("\u{fdd0}").is_none_or(|(_, all)| !all));
    assert!(covering("A").is_none_or(|(_, all)| all));
    key_signs();
}
