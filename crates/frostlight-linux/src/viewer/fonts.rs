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
    fn FcPatternCreate() -> Pattern;
    fn FcPatternAddString(p: Pattern, object: *const c_char, s: *const c_char) -> c_int;
    fn FcPatternAddCharSet(p: Pattern, object: *const c_char, set: CharSet) -> c_int;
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

fn covering(c: char) -> Option<String> {
    unsafe {
        let set = FcCharSetCreate();
        let wanted = FcPatternCreate();
        FcCharSetAddChar(set, c.into());
        FcPatternAddString(wanted, c"family".as_ptr(), c"sans".as_ptr());
        FcPatternAddCharSet(wanted, c"charset".as_ptr(), set);
        FcCharSetDestroy(set);
        FcConfigSubstitute(null_mut(), wanted, 0);
        FcDefaultSubstitute(wanted);
        let mut result = 0;
        let found = FcFontMatch(null_mut(), wanted, &mut result);
        FcPatternDestroy(wanted);
        if found.is_null() {
            return None;
        }
        let mut name = null_mut();
        // The string belongs to the pattern.
        let family = (FcPatternGetString(found, c"family".as_ptr(), 0, &mut name) == 0)
            .then(|| CStr::from_ptr(name).to_string_lossy().into_owned());
        FcPatternDestroy(found);
        family
    }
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
        let family = || covering(c).unwrap_or_else(|| SANS.to_owned());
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
}
