// Typing on the Mac with this computer's input method.
//
// While a mirror has the keyboard, the desktop's input method sees every key
// first, as in any other app. A key it doesn't want is an ordinary key for the
// Mac. What it composes reaches the Mac as text. The composition itself is only
// drawn here, where the Mac says it will type next.
//
// SDL queues the text of an ordinary key right behind that key, in the same
// kind of event an input method's text comes in. `Display::typed` takes it from
// there. It shows whether a Mac with a US keyboard would type the same.
use super::{
    display::{Display, error, on_wayland},
    keys::{Rect, mac_key},
    overlay,
    shortcuts::modifier,
};
use crate::protocol::{SHIFT, Size};
use sdl3_sys::everything::*;
use std::ffi::{CStr, c_char};

const SYMBOLS: &str = "1!2@3#4$5%6^7&8*9(0)-_=+[{]}\\|;:'\",<.>/?`~  ";

/// What a US keyboard types.
fn us(key: SDL_Keycode, shift: bool) -> Option<char> {
    let key = char::from_u32(key.0).filter(char::is_ascii)?;
    if key.is_ascii_lowercase() {
        return Some(if shift { key.to_ascii_uppercase() } else { key });
    }
    let symbols = SYMBOLS.as_bytes().chunks(2);
    symbols
        .map(|pair| (char::from(pair[0]), char::from(pair[1])))
        .find(|(plain, _)| *plain == key)
        .map(|(plain, shifted)| if shift { shifted } else { plain })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stroke {
    Key,
    /// Another layout, Caps Lock or a dead key made this out of the key.
    Text(String),
    /// The input method or a compose sequence took the key.
    Taken,
}
/// What a key press is to the Mac. `composing` says whether keys that type no
/// text belong to the input method at the moment.
pub fn stroke(key: SDL_Keycode, held: i32, typed: Option<String>, composing: bool) -> Stroke {
    if held & !SHIFT != 0 || modifier(key).is_some() {
        return Stroke::Key;
    }
    match (us(key, held & SHIFT != 0), typed) {
        (Some(us), Some(text)) if text.chars().eq([us]) => Stroke::Key,
        (_, Some(text)) => Stroke::Text(text),
        (Some(_), None) => Stroke::Taken,
        (None, None) if composing && mac_key(key).is_some() => Stroke::Taken,
        (None, None) => Stroke::Key,
    }
}

/// What the input method is composing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    /// The part being chosen, in characters. Empty where the next one goes.
    pub chosen: Option<(usize, usize)>,
}
impl Draft {
    /// As SDL reports it. Negative numbers stand for nothing.
    pub fn new(text: String, start: i32, length: i32) -> Self {
        let chosen = usize::try_from(start)
            .ok()
            .map(|start| (start, usize::try_from(length).unwrap_or(0)));
        Self { text, chosen }
    }
}

// Pointer units, as the Mac sends them.
pub type Caret = [u16; 4];

#[derive(Default)]
pub struct Typing {
    pub draft: Draft,
    caret: Option<Caret>,
    click: Option<(f32, f32)>,
    // The held key that the input method repeats itself.
    repeating: Option<u16>,
}
impl Typing {
    /// fcitx5 repeats a held key by letting go and pressing it again, both
    /// dated back to the first press. SDL then finds the key was down all that
    /// time and catches up on its own repeats at the end. Make one normal
    /// repeat out of each pair and return whether the event counts at all.
    /// `next` is the event after this one, if that is a key press.
    pub fn repeats(&mut self, k: &mut SDL_KeyboardEvent, next: Option<SDL_KeyboardEvent>) -> bool {
        if !k.down {
            let again =
                next.is_some_and(|n| !n.repeat && n.raw == k.raw && n.timestamp == k.timestamp);
            self.repeating = again.then_some(k.raw);
            return !again;
        }
        if self.repeating != Some(k.raw) {
            return true;
        }
        !std::mem::replace(&mut k.repeat, true)
    }
    /// Returns whether to ask the Mac where this goes.
    pub fn compose(&mut self, draft: Draft) -> bool {
        let began = self.draft.text.is_empty() && !draft.text.is_empty();
        self.draft = draft;
        began
    }
    pub fn found(&mut self, caret: Caret) {
        self.caret = (caret[3] > 0).then_some(caret);
    }
    /// Most clicks place the caret. This will do until the Mac answers.
    pub fn clicked(&mut self, x: f32, y: f32) {
        self.caret = None;
        self.click = Some((x, y));
    }
    /// Where the composition goes, in window coordinates.
    pub fn place(&self, d: &Display) -> Rect {
        const LINE: f64 = 20.;
        if let Some([x, y, w, h]) = self.caret
            && let (Some(top), Some(bottom)) = (
                d.place(x, y),
                d.place(x.saturating_add(w), y.saturating_add(h)),
            )
        {
            let height = f64::from(bottom.1 - top.1).max(1.);
            return Rect(top.0.into(), top.1.into(), 1., height);
        }
        if let Some((x, y)) = self.click {
            return Rect(x.into(), f64::from(y) - LINE / 2., 1., LINE);
        }
        let Size(w, h) = d.window_size();
        Rect(f64::from(w) / 2. - 40., f64::from(h) * 0.8, 1., LINE)
    }
}

/// Copy what an SDL event points to.
///
/// # Safety
/// The pointer is null or a C string that is still alive.
pub unsafe fn string(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// Whether a key can type anything. Text that comes behind another one is from
/// the input method, such as when Shift ends a composition.
pub fn types(key: SDL_Keycode) -> bool {
    match key {
        SDLK_RETURN | SDLK_TAB | SDLK_BACKSPACE | SDLK_ESCAPE | SDLK_DELETE => false,
        SDLK_KP_EQUALS | SDLK_KP_COMMA => true,
        _ => {
            key.0 & (SDLK_SCANCODE_MASK.0 | SDLK_EXTENDED_MASK.0) == 0
                || (SDLK_KP_DIVIDE.0..=SDLK_KP_PERIOD.0).contains(&key.0) && key != SDLK_KP_ENTER
        }
    }
}

// Another thread's wakeup can land between two events that belong together.
fn queued(action: SDL_EventAction, first: u32) -> Option<SDL_Event> {
    let last = if first == SDL_EVENT_FIRST.0 {
        SDL_EVENT_USER.0 - 1
    } else {
        first
    };
    unsafe {
        let mut e = std::mem::zeroed();
        (SDL_PeepEvents(&mut e, 1, action, first, last) == 1).then_some(e)
    }
}

impl Display {
    /// Let the desktop's input method take part, or keep it out.
    pub fn listen(&self, on: bool) {
        if self.listening() == on {
            return;
        }
        let changed = unsafe {
            if on {
                SDL_StartTextInput(self.window)
            } else {
                SDL_StopTextInput(self.window)
            }
        };
        if !changed {
            eprintln!("Input method unavailable: {}", error());
        }
        if !on {
            *self.draft.borrow_mut() = None;
        }
    }
    /// Makes the input method forget what it is composing.
    pub fn listen_anew(&self) {
        if self.listening() {
            self.listen(false);
            self.listen(true);
        }
    }
    pub fn listening(&self) -> bool {
        unsafe { SDL_TextInputActive(self.window) }
    }
    /// The text of the key that was just read from the queue.
    pub fn typed(&self) -> Option<String> {
        let text = SDL_EVENT_TEXT_INPUT.0;
        let e = queued(SDL_PEEKEVENT, SDL_EVENT_FIRST.0)?;
        if unsafe { e.r#type } != text {
            return None;
        }
        let e = queued(SDL_GETEVENT, text)?;
        Some(unsafe { string(e.text.text) })
    }
    /// The next event in the queue, if a key is pressed there.
    pub fn next_press(&self) -> Option<SDL_KeyboardEvent> {
        let e = queued(SDL_PEEKEVENT, SDL_EVENT_FIRST.0)?;
        // Only a key event has a valid keyboard event in it.
        if unsafe { e.r#type } == SDL_EVENT_KEY_DOWN.0 {
            Some(unsafe { e.key })
        } else {
            None
        }
    }
    /// Draw a composition, and keep the list of candidates next to it.
    pub fn compose(&self, draft: &Draft, place: Rect) {
        let mut shown = self.draft.borrow_mut();
        if draft.text.is_empty() {
            *shown = None;
        } else {
            let style = overlay::DraftStyle::new(draft.clone(), place.3);
            let at = style.bounds(place, self.window_size());
            *shown = Some((style, at));
        }
        let Rect(x, y, w, h) = shown.as_ref().map_or(place, |(_, at)| *at);
        let area = SDL_Rect {
            x: x as i32,
            y: y as i32,
            w: w.ceil() as i32,
            h: h.ceil() as i32,
        };
        unsafe { SDL_SetTextInputArea(self.window, &area, 0) };
    }
    #[cfg(test)]
    pub fn composing(&self) -> bool {
        self.draft.borrow().is_some()
    }
    /// Whether keys arrive that the input method already used.
    pub fn sees_used_keys(&self) -> bool {
        !on_wayland()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{COMMAND, CONTROL, OPTION};
    use Stroke::*;

    #[test]
    fn only_some_keys_have_a_text() {
        let e_acute = SDL_Keycode(0xe9);
        for key in [
            SDLK_A,
            SDLK_SPACE,
            SDLK_GRAVE,
            e_acute,
            SDLK_KP_0,
            SDLK_KP_PLUS,
        ] {
            assert!(types(key), "{:#x}", key.0);
        }
        for key in [
            SDLK_LSHIFT,
            SDLK_CAPSLOCK,
            SDLK_LEFT,
            SDLK_F5,
            SDLK_RETURN,
            SDLK_KP_ENTER,
            SDLK_DELETE,
            SDLK_MULTI_KEY_COMPOSE,
        ] {
            assert!(!types(key), "{:#x}", key.0);
        }
    }

    #[test]
    fn keys_stay_keys_where_a_us_mac_types_the_same() {
        let stroke = |key, held, typed: &str| {
            let typed = (!typed.is_empty()).then(|| typed.to_owned());
            super::stroke(key, held, typed, false)
        };
        for (key, held, typed) in [
            (SDLK_A, 0, "a"),
            (SDLK_A, SHIFT, "A"),
            (SDLK_2, SHIFT, "@"),
            (SDLK_BACKSLASH, SHIFT, "|"),
            (SDLK_GRAVE, 0, "`"),
            (SDLK_SPACE, SHIFT, " "),
            // SDL has a text for Super+V, and none with Ctrl or Alt.
            (SDLK_V, COMMAND, "v"),
            (SDLK_C, CONTROL, ""),
            (SDLK_E, OPTION | SHIFT, ""),
            // These type nothing anywhere.
            (SDLK_RETURN, 0, ""),
            (SDLK_LEFT, SHIFT, ""),
            (SDLK_LSHIFT, SHIFT, ""),
        ] {
            assert_eq!(stroke(key, held, typed), Key, "{typed:?}");
        }
        for (key, held, typed) in [
            // German and French keyboards, Caps Lock, a dead key, AltGr.
            (SDLK_2, SHIFT, "\""),
            (SDL_Keycode(0xfc), 0, "ü"),
            (SDLK_A, 0, "A"),
            (SDLK_E, 0, "é"),
            (SDLK_Q, 0, "@"),
        ] {
            assert_eq!(stroke(key, held, typed), Text(typed.into()));
        }
    }

    #[test]
    fn composing_keeps_keys_from_the_mac() {
        assert_eq!(stroke(SDLK_A, 0, None, false), Taken);
        assert_eq!(stroke(SDLK_BACKSPACE, 0, None, false), Key);
        assert_eq!(stroke(SDLK_BACKSPACE, 0, None, true), Taken);
        assert_eq!(stroke(SDLK_LSHIFT, SHIFT, None, true), Key);
        assert_eq!(stroke(SDLK_C, CONTROL, None, true), Key);
    }

    #[test]
    fn a_held_key_repeats_like_any_other() {
        let event = |down, repeat, timestamp| SDL_KeyboardEvent {
            raw: 14,
            down,
            repeat,
            timestamp,
            ..Default::default()
        };
        // What SDL 3.4 reports with fcitx5 5.1 on Hyprland.
        let mut queue = vec![event(true, false, 1010)];
        for _ in 0..3 {
            queue.extend([event(false, false, 1010), event(true, false, 1010)]);
        }
        queue.extend([event(true, true, 186), event(true, true, 211)]);
        // Two quick taps are no repeat.
        queue.extend([event(false, false, 1434), event(true, false, 1450)]);
        // Without fcitx5, SDL repeats.
        queue.extend([event(true, true, 1700), event(false, false, 1710)]);
        let mut t = Typing::default();
        let mut heard = vec![];
        for (i, k) in queue.iter().enumerate() {
            let mut k = *k;
            if t.repeats(&mut k, queue.get(i + 1).copied().filter(|n| n.down)) {
                heard.push((k.down, k.repeat));
            }
        }
        let (press, again, release) = ((true, false), (true, true), (false, false));
        assert_eq!(
            heard,
            [press, again, again, again, release, press, again, release]
        );
    }

    #[test]
    fn a_composition_asks_for_its_place_once() {
        let mut t = Typing::default();
        assert!(!t.compose(Draft::new(String::new(), 0, 0)));
        assert!(t.compose(Draft::new("ab".into(), 2, 0)));
        assert!(!t.compose(Draft::new("abc".into(), 0, 3)));
        assert_eq!(t.draft.chosen, Some((0, 3)));
        assert!(!t.compose(Draft::new(String::new(), -1, -1)));
        assert_eq!(t.draft, Draft::default());
        assert!(t.compose(Draft::new("d".into(), -1, -1)) && t.draft.chosen.is_none());
        t.found([1, 2, 0, 40]);
        assert_eq!(t.caret, Some([1, 2, 0, 40]));
        t.found([0; 4]);
        assert_eq!(t.caret, None);
    }
}
