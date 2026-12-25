// Cairo draws a string with a single font, and few fonts have both Latin
// letters and Chinese, Japanese or Korean. Ask fontconfig, which Cairo already
// uses, who has what, and take each part of a text from a font that has it.
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::null_mut,
    rc::Rc,
};

type Pattern = *mut c_void;
type CharSet = *mut c_void;
#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcCharSetCreate() -> CharSet;
    fn FcCharSetAddChar(set: CharSet, c: u32) -> c_int;
    fn FcCharSetDestroy(set: CharSet);
    fn FcCharSetHasChar(set: CharSet, c: u32) -> c_int;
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

/// A font, and the characters that it has.
struct Face {
    family: Rc<str>,
    font: Pattern,
    // Belongs to the font.
    characters: CharSet,
}
impl Face {
    /// What fontconfig prefers for these characters, or in general without any.
    fn matching(families: &[&str], text: &str) -> Option<Self> {
        // SAFETY: Each object is valid until it is destroyed here, or by Drop.
        // The strings outlive the calls, which copy them.
        unsafe {
            let wanted = FcPatternCreate();
            for name in families.iter().filter_map(|name| CString::new(*name).ok()) {
                FcPatternAddString(wanted, c"family".as_ptr(), name.as_ptr());
            }
            if !text.is_empty() {
                let set = FcCharSetCreate();
                for c in text.chars() {
                    FcCharSetAddChar(set, c.into());
                }
                FcPatternAddCharSet(wanted, c"charset".as_ptr(), set);
                FcCharSetDestroy(set);
            }
            FcConfigSubstitute(null_mut(), wanted, 0);
            FcDefaultSubstitute(wanted);
            let mut result = 0;
            let font = FcFontMatch(null_mut(), wanted, &mut result);
            FcPatternDestroy(wanted);
            if font.is_null() {
                return None;
            }
            let mut face = Self {
                family: "".into(),
                font,
                characters: null_mut(),
            };
            let mut name = null_mut();
            if FcPatternGetString(font, c"family".as_ptr(), 0, &mut name) != 0
                || FcPatternGetCharSet(font, c"charset".as_ptr(), 0, &mut face.characters) != 0
            {
                return None;
            }
            face.family = CStr::from_ptr(name).to_string_lossy().into();
            Some(face)
        }
    }
    fn has(&self, c: char) -> bool {
        // SAFETY: The set lives as long as the font, which this owns.
        unsafe { FcCharSetHasChar(self.characters, c.into()) != 0 }
    }
}
impl Drop for Face {
    fn drop(&mut self) {
        // SAFETY: Nobody else has this font.
        unsafe { FcPatternDestroy(self.font) }
    }
}

/// The signs Mac menus use for keys.
const KEY_SIGNS: &str = "⌃⌥⇧⌘↩⇥⌫⎋⌤↖⇞⌦↘⇟←→↓↑";

/// A font for everything, and others for what it doesn't have.
struct Fonts {
    name: String,
    usual: Option<Face>,
    signs: Option<Face>,
    others: HashMap<char, Rc<str>>,
}
impl Fonts {
    fn new(name: &str) -> Self {
        // They look best if they all come from the same one.
        let signs = Face::matching(&[name, "sans"], KEY_SIGNS);
        Self {
            name: name.to_owned(),
            usual: Face::matching(&[name], ""),
            signs: signs.filter(|face| KEY_SIGNS.chars().all(|c| face.has(c))),
            others: HashMap::new(),
        }
    }
    fn family(&mut self, c: char) -> Rc<str> {
        if let Some(signs) = self.signs.as_ref().filter(|_| KEY_SIGNS.contains(c)) {
            return signs.family.clone();
        }
        let Some(usual) = &self.usual else {
            return self.name.as_str().into();
        };
        if c.is_ascii() || usual.has(c) {
            return usual.family.clone();
        }
        let find = || {
            let face = Face::matching(&[&self.name, "sans"], c.encode_utf8(&mut [0; 4]));
            face.map_or_else(|| usual.family.clone(), |face| face.family.clone())
        };
        self.others.entry(c).or_insert_with(find).clone()
    }
}

thread_local!(static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) });

fn with<T>(name: &str, ask: impl FnOnce(&mut Fonts) -> T) -> T {
    FONTS.with_borrow_mut(|fonts| {
        let fonts = match fonts {
            Some(fonts) if fonts.name == name => fonts,
            other => other.insert(Fonts::new(name)),
        };
        ask(fonts)
    })
}

/// Whether some font has all the signs of keys. Words have to do otherwise.
pub fn key_signs(font: &str) -> bool {
    with(font, |fonts| fonts.signs.is_some())
}

/// The parts of a text, each with the family that it is in.
pub fn parts<'a>(font: &str, text: &'a str) -> Vec<(Rc<str>, &'a str)> {
    with(font, |fonts| {
        let mut parts: Vec<(Rc<str>, usize)> = vec![];
        for (at, c) in text.char_indices() {
            // These only change the character in front of them.
            let joins = matches!(c, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}');
            if joins && !parts.is_empty() {
                continue;
            }
            let family = fonts.family(c);
            if parts.last().is_none_or(|(last, _)| *last != family) {
                parts.push((family, at));
            }
        }
        let ends = parts.iter().skip(1).map(|(_, at)| *at).chain([text.len()]);
        let ends: Vec<_> = ends.collect();
        let parts = parts.into_iter().zip(ends);
        parts
            .map(|((family, from), to)| (family, &text[from..to]))
            .collect()
    })
}

#[test]
fn takes_each_part_from_a_font_that_has_it() {
    let whole = |text| parts("monospace", text);
    assert!(whole("").is_empty());
    for text in ["Notes", "100 % (a, b)"] {
        assert_eq!(whole(text).len(), 1, "{text}");
        assert_eq!(whole(text)[0].1, text);
    }
    let usual = whole("Notes")[0].0.clone();
    assert!(!usual.is_empty());
    // Nothing gets lost, whatever is installed. No font has the last one.
    let mixed = "Zoë — 備忘錄 2 · e\u{301} 👩\u{200d}💻\u{fe0f} \u{fdd0}";
    let text: String = whole(mixed).iter().map(|(_, part)| *part).collect();
    assert_eq!(text, mixed);
    // A font without Chinese doesn't have to be used for it.
    let has = |family: &str, c| Face::matching(&[family], "").is_some_and(|face| face.has(c));
    if Face::matching(&["sans"], "備").is_some_and(|face| face.has('備')) {
        assert!(whole("備忘錄 2").iter().any(|(family, part)| {
            part.starts_with('備') && (has(family, '備') || *family != usual)
        }));
    }
    assert_eq!(whole("備 2").last().unwrap().0, usual);
    key_signs("monospace");
}
