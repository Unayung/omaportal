// Shortcut sharing for app mirrors.
//
// Super is both the desktop's modifier and the Mac's Cmd. While Super alone is
// held over a mirror, the viewer inhibits the compositor's shortcuts and picks
// an owner for the next key. Super+C belongs to the app and goes to the Mac.
// Super+2 belongs to the desktop: the viewer steps aside, presses the key on a
// virtual keyboard and takes the shortcuts back. All of that happens on SDL's
// Wayland connection, which keeps the requests in order. With Ctrl as well, the
// app gets what the desktop keeps: Ctrl+Super+2 arrives as Cmd+2. The rest of
// the time the compositor is in charge, so media keys, hold-to-talk and longer
// shortcuts work as they do in any other window.
use super::keys::mac_key;
use crate::protocol::{COMMAND, CONTROL, SHIFT};
use crate::settings::{Machine, Machines, ShortcutOwner};
use omaportal_session::{
    hyprland,
    shortcuts::{self, BOTH, Bind, Key, Owners, app_key, window_key},
};
use sdl3_sys::everything::*;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    time::{Duration, Instant},
};

// A key the desktop doesn't use returns within a round trip. Key repeat starts
// later than this.
const RETURNED: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trigger {
    Key(u32),
    Code(u16),
    Button(u8),
    Wheel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    App,
    Desktop,
    /// Offer it to the desktop. The app gets it if it comes back.
    Ask,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Forward,
    Consumed,
}

struct Lent {
    raw: u16,
    at: Instant,
    ask: bool,
    returned: bool,
    repeat: bool,
}

#[derive(Default)]
pub struct Shortcuts {
    /// The ID of the computer that the app runs on, and what is saved for it.
    machine: String,
    saved: Owners,
    owners: BTreeMap<(Trigger, i32), ShortcutOwner>,
    // Hyprland can list its shortcuts. Others only answer by using a key.
    binds: Option<Vec<(Trigger, Bind)>>,
    // Whether it can spare those with Super and Ctrl.
    shares_ctrl: bool,
    scroll_delay: Duration,
    lent: Vec<Lent>,
    /// The app and this desktop both run on Linux, where Super is for the desktop.
    pub linux: bool,
    /// Its keys for windows are the only ones that lead to its home screen and to a search.
    phone: bool,
}

/// Such as "pageup", as `shortcuts::Key` has it.
fn name(key: SDL_Keycode) -> String {
    let name = unsafe { CStr::from_ptr(SDL_GetKeyName(key)) };
    name.to_string_lossy().to_ascii_lowercase()
}
pub fn modifier(key: SDL_Keycode) -> Option<SDL_Keymod> {
    Some(match key {
        SDLK_LSHIFT => SDL_KMOD_LSHIFT,
        SDLK_RSHIFT => SDL_KMOD_RSHIFT,
        SDLK_LCTRL => SDL_KMOD_LCTRL,
        SDLK_RCTRL => SDL_KMOD_RCTRL,
        SDLK_LALT => SDL_KMOD_LALT,
        SDLK_RALT => SDL_KMOD_RALT,
        SDLK_LGUI => SDL_KMOD_LGUI,
        SDLK_RGUI => SDL_KMOD_RGUI,
        _ => return None,
    })
}

impl Shortcuts {
    pub fn new(machine: &Machine) -> Self {
        let mut shortcuts = Self {
            machine: machine.id.clone(),
            phone: machine.is_phone(),
            ..Default::default()
        };
        shortcuts.decide(&machine.settings.shortcut_owners);
        shortcuts.refresh();
        shortcuts
    }
    fn decide(&mut self, saved: &Owners) {
        if self.saved == *saved {
            return;
        }
        self.saved = saved.clone();
        self.owners.clear();
        for (text, owner) in saved {
            match chord(text) {
                Some((_, held)) if *owner == ShortcutOwner::App && held & !SHIFT == 0 => {
                    eprintln!("{text:?} can't be given to the app without Super, Ctrl or Alt");
                }
                Some(chord) => {
                    self.owners.insert(chord, *owner);
                }
                None => eprintln!("Ignoring unknown shortcut {text:?}"),
            }
        }
    }
    fn list(&mut self, list: Option<serde_json::Value>) {
        let all = list.map(|list| shortcuts::parse(&list));
        self.shares_ctrl = all.as_deref().is_some_and(shortcuts::shares_ctrl);
        let known = |bind: Bind| Some((trigger(&bind.key)?, bind));
        self.binds = all.map(|all| all.into_iter().filter_map(known).collect());
    }
    #[cfg(test)]
    pub fn listed(binds: serde_json::Value) -> Self {
        let mut shortcuts = Self::default();
        shortcuts.list(Some(binds));
        shortcuts
    }
    #[cfg(test)]
    pub fn give(&mut self, text: &str) {
        self.owners.insert(chord(text).unwrap(), ShortcutOwner::App);
    }
    /// Pick up what changed while another window had focus.
    pub fn refresh(&mut self) {
        let saved = Machines::load().unwrap_or_default();
        if let Some(machine) = saved.by_id(&self.machine) {
            self.decide(&machine.settings.shortcut_owners);
        }
        self.list(hyprland::ask("j/binds"));
        let delay = hyprland::option("binds:scroll_event_delay");
        let delay = delay.and_then(|o| o["int"].as_u64()).unwrap_or(300);
        self.scroll_delay = Duration::from_millis(delay);
    }
    /// How long after a scroll event Hyprland ignores the next one, even if it
    /// left the first to a window.
    pub fn scroll_delay(&self) -> Duration {
        self.scroll_delay
    }
    pub fn reset(&mut self) {
        self.lent.clear();
    }
    /// Whether the app gets some with these modifiers that the desktop may use.
    /// With Super alone, it always does.
    pub fn claims(&self, held: i32) -> bool {
        let mut owners = self.owners.iter();
        held == BOTH && self.passes_on()
            || owners.any(|((_, with), owner)| *with == held && *owner == ShortcutOwner::App)
    }
    fn passes_on(&self) -> bool {
        self.shares_ctrl && !self.linux
    }
    /// What the app sees instead of these modifiers, if this is the way to give it
    /// a shortcut that it wouldn't get without Ctrl.
    pub fn passed(&self, k: &SDL_KeyboardEvent, held: i32) -> Option<i32> {
        let bare = held & !CONTROL;
        if self.linux
            || bare == held
            || bare & COMMAND == 0
            || mac_key(k.key).is_none()
            || modifier(k.key).is_some()
            || self.lent.iter().any(|l| l.raw == k.raw)
            || self.wish(k, held).is_some()
        {
            return None;
        }
        let kept = match name(k.key).as_str() {
            // Super+Q only closes the mirror. With Shift, the Mac would log out.
            "q" => bare == COMMAND && self.wish(k, bare) != Some(ShortcutOwner::App),
            name => (self.phone || !window_key(name)) && self.owner(k, bare) != Owner::App,
        };
        // Even longer ones are for the desktop first.
        let first = held == BOTH && self.passes_on() || self.owner(k, held) != Owner::Desktop;
        (kept && first).then_some(bare)
    }
    pub fn uses(&self, trigger: Trigger, held: i32) -> bool {
        self.bind(&[trigger], held).is_some()
    }
    fn bind(&self, triggers: &[Trigger], held: i32) -> Option<&Bind> {
        let mut binds = self.binds.iter().flatten();
        let bind = binds.find(|(trigger, b)| b.held == held && triggers.contains(trigger));
        bind.map(|(_, bind)| bind)
    }
    /// Whether it isn't for this window, whatever it would mean here.
    pub fn taken(&self, k: &SDL_KeyboardEvent, held: i32) -> bool {
        self.wish(k, held).is_some() || self.owner(k, held) == Owner::Desktop
    }
    fn wish(&self, k: &SDL_KeyboardEvent, held: i32) -> Option<ShortcutOwner> {
        let of = |trigger| self.owners.get(&(trigger, held)).copied();
        of(Trigger::Key(k.key.0)).or_else(|| of(Trigger::Code(k.raw)))
    }
    fn owner(&self, k: &SDL_KeyboardEvent, held: i32) -> Owner {
        match self.wish(k, held) {
            Some(ShortcutOwner::App) => return Owner::App,
            Some(ShortcutOwner::Desktop) => return Owner::Desktop,
            None => {}
        }
        let bind = self.bind(&[Trigger::Key(k.key.0), Trigger::Code(k.raw)], held);
        if held != COMMAND {
            // The compositor had first pick, unless another key is the Mac's, or
            // this one followed Super so closely that the shortcuts were still
            // inhibited.
            return match bind {
                // It would have passed this on after using it, but never saw it.
                Some(_) if held == BOTH && self.passes_on() => Owner::Desktop,
                Some(bind) if !bind.passes => Owner::Desktop,
                None if self.binds.is_none() && self.claims(held) => Owner::Ask,
                _ => Owner::App,
            };
        }
        if self.linux {
            // No app takes any of these, but every app copies and pastes.
            return match k.key {
                SDLK_A | SDLK_C | SDLK_V | SDLK_X => Owner::App,
                _ => Owner::Desktop,
            };
        }
        let name = name(k.key);
        if window_key(&name) || bind.is_some_and(|b| b.ours) {
            Owner::Desktop
        } else if app_key(&name) {
            Owner::App
        } else if self.binds.is_none() {
            Owner::Ask
        } else if bind.is_some() || mac_key(k.key).is_none() {
            Owner::Desktop
        } else {
            Owner::App
        }
    }
    pub fn route(
        &mut self,
        k: &mut SDL_KeyboardEvent,
        held: i32,
        now: Instant,
        mut lend: impl FnMut(u16, i32) -> bool,
    ) -> Verdict {
        if let Some(i) = self.lent.iter().position(|l| l.raw == k.raw) {
            let lent = &mut self.lent[i];
            // Hyprland merges both keyboards and never returns a key.
            if k.down && self.binds.is_none() && now.duration_since(lent.at) < RETURNED {
                if !lent.ask || lent.returned {
                    return Verdict::Consumed;
                }
                // SDL reports it as a repeat of the physical key.
                lent.returned = true;
                k.repeat = false;
                return Verdict::Forward;
            }
            if k.down && k.repeat && !lent.repeat {
                return Verdict::Consumed;
            }
            let lent = self.lent.remove(i);
            if !k.down {
                return if lent.returned {
                    Verdict::Forward
                } else {
                    Verdict::Consumed
                };
            }
        } else if k.down && k.repeat {
            return Verdict::Forward;
        }
        let ours = held & COMMAND != 0 || self.claims(held);
        if !k.down || !ours || modifier(k.key).is_some() {
            return Verdict::Forward;
        }
        let owner = self.owner(k, held);
        if owner == Owner::App || (!lend(k.raw, held) && owner == Owner::Ask) {
            return Verdict::Forward;
        }
        let triggers = [Trigger::Key(k.key.0), Trigger::Code(k.raw)];
        self.lent.push(Lent {
            raw: k.raw,
            at: now,
            ask: owner == Owner::Ask,
            returned: false,
            repeat: self.binds.is_none() || self.bind(&triggers, held).is_some_and(|b| b.repeat),
        });
        Verdict::Consumed
    }
}

fn trigger(key: &Key) -> Option<Trigger> {
    let name = match key {
        // SDL counts keys as the kernel does.
        Key::Code(code) => return code.checked_sub(8).map(Trigger::Code),
        Key::Name(name) => name.as_str(),
    };
    match name {
        "mouse:272" => Some(Trigger::Button(1)),
        "mouse:274" => Some(Trigger::Button(2)),
        "mouse:273" => Some(Trigger::Button(3)),
        "mouse_up" | "mouse_down" => Some(Trigger::Wheel),
        _ => {
            let name = CString::new(name).ok()?;
            let key = unsafe { SDL_GetKeyFromName(name.as_ptr()) };
            (key != SDLK_UNKNOWN).then_some(Trigger::Key(key.0))
        }
    }
}
fn chord(text: &str) -> Option<(Trigger, i32)> {
    let (key, held) = shortcuts::chord(text)?;
    Some((trigger(&key)?, held))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::OPTION;
    use Verdict::*;
    use serde_json::{Value, json};

    // The shapes a real Hyprland 0.57 prints.
    fn hyprland_binds() -> Value {
        json!([
            {"modmask": 64, "key": "", "keycode": 11, "description": "Switch to workspace 2"},
            {"modmask": 64, "key": "RIGHT", "keycode": 0},
            {"modmask": 64, "key": "C", "keycode": 0, "description": "Universal copy"},
            {"modmask": 64, "key": "I", "keycode": 0, "description": "Switch input language"},
            {"modmask": 64, "key": "J", "keycode": 0, "dispatcher": "HL.Dispatcher(layout)",
             "arg": "126", "description": "Toggle window split"},
            {"modmask": 65, "key": "T", "keycode": 0},
            {"modmask": 65, "key": "P", "keycode": 0, "non_consuming": true},
            {"modmask": 64, "key": "F5", "keycode": 0, "repeat": true},
            {"modmask": 64, "key": "mouse:272", "keycode": 0, "mouse": true},
            {"modmask": 64, "key": "mouse_down", "keycode": 0},
            {"modmask": 64, "key": "END", "keycode": 0, "submap": "resize"},
            {"modmask": 64, "key": "no such key", "keycode": 0},
        ])
    }
    fn shortcuts(binds: Option<Value>) -> Shortcuts {
        let mut shortcuts = Shortcuts::default();
        shortcuts.list(binds);
        shortcuts
    }
    fn event(key: SDL_Keycode, raw: u16, down: bool, repeat: bool) -> SDL_KeyboardEvent {
        SDL_KeyboardEvent {
            key,
            raw,
            down,
            repeat,
            ..Default::default()
        }
    }
    // Press, hold and release a key. `returns` plays a compositor that hands
    // back a key nothing is bound to.
    fn press(s: &mut Shortcuts, key: SDL_Keycode, held: i32, returns: bool) -> (Vec<Verdict>, u32) {
        let raw = if key == SDLK_2 { 3 } else { 999 };
        let start = Instant::now();
        let mut lent = 0;
        let mut lend = |code, mask| {
            assert_eq!((code, mask), (raw, held));
            lent += 1;
            true
        };
        let mut seen = vec![s.route(&mut event(key, raw, true, false), held, start, &mut lend)];
        if returns && seen[0] == Consumed {
            let mut echo = event(key, raw, true, true);
            seen.push(s.route(&mut echo, held, start + Duration::from_millis(3), &mut lend));
            assert_eq!(echo.repeat, seen[1] == Consumed);
        } else {
            let later = start + Duration::from_millis(400);
            seen.push(s.route(&mut event(key, raw, true, true), held, later, &mut lend));
        }
        seen.push(s.route(&mut event(key, raw, false, false), held, start, &mut lend));
        assert!(s.lent.is_empty());
        (seen, lent)
    }

    #[test]
    fn super_letters_belong_to_the_app() {
        for binds in [None, Some(hyprland_binds())] {
            let mut s = shortcuts(binds);
            for key in [
                SDLK_C,
                SDLK_V,
                SDLK_W,
                SDLK_T,
                SDLK_COMMA,
                SDLK_MINUS,
                SDLK_BACKSPACE,
            ] {
                assert_eq!(
                    press(&mut s, key, COMMAND, false),
                    (vec![Forward; 3], 0),
                    "{:#x}",
                    key.0
                );
            }
            // Typing and the app's other shortcuts never wait for the desktop.
            for (key, held) in [
                (SDLK_A, 0),
                (SDLK_2, 0),
                (SDLK_C, CONTROL),
                (SDLK_RIGHT, OPTION),
            ] {
                assert_eq!(
                    press(&mut s, key, held, false),
                    (vec![Forward; 3], 0),
                    "{:#x}",
                    key.0
                );
            }
            assert_eq!(
                press(&mut s, SDLK_LGUI, COMMAND, false),
                (vec![Forward; 3], 0)
            );
        }
    }

    #[test]
    fn listed_desktop_shortcuts_stay_on_linux() {
        let mut s = shortcuts(Some(hyprland_binds()));
        for key in [
            SDLK_2, SDLK_RIGHT, SDLK_I, SDLK_J, SDLK_TAB, SDLK_SPACE, SDLK_H,
        ] {
            assert_eq!(
                press(&mut s, key, COMMAND, false),
                (vec![Consumed; 3], 1),
                "{:#x}",
                key.0
            );
        }
        // Only shortcuts that repeat on the desktop repeat here.
        assert_eq!(
            press(&mut s, SDLK_F5, COMMAND, false),
            (vec![Consumed; 3], 2)
        );
        // Nothing uses these, so the app may.
        for key in [SDLK_LEFT, SDLK_RETURN, SDLK_3, SDLK_END] {
            assert_eq!(
                press(&mut s, key, COMMAND, false),
                (vec![Forward; 3], 0),
                "{:#x}",
                key.0
            );
        }
        // A longer shortcut only gets here if it is free, if the desktop
        // passes it on, or if it was typed faster than we could step aside.
        for (key, lent) in [(SDLK_Z, 0), (SDLK_P, 0), (SDLK_T, 1)] {
            assert_eq!(
                press(&mut s, key, COMMAND | SHIFT, false).1,
                lent,
                "{:#x}",
                key.0
            );
        }
        assert!(s.uses(Trigger::Button(1), COMMAND) && s.uses(Trigger::Wheel, COMMAND));
        assert!(!s.uses(Trigger::Button(3), COMMAND) && !s.uses(Trigger::Button(1), 0));
    }

    #[test]
    fn super_is_for_the_desktop_if_the_app_runs_on_linux() {
        for binds in [None, Some(hyprland_binds())] {
            let mut s = shortcuts(binds);
            s.linux = true;
            for key in [SDLK_A, SDLK_C, SDLK_V, SDLK_X] {
                assert_eq!(press(&mut s, key, COMMAND, false).1, 0);
            }
            for key in [SDLK_W, SDLK_2, SDLK_LEFT, SDLK_RETURN, SDLK_H, SDLK_I] {
                let (seen, _) = press(&mut s, key, COMMAND, false);
                assert_eq!(seen, [Consumed; 3], "{:#x}", key.0);
            }
            // The desktop would have taken what it uses.
            for (key, held) in [(SDLK_C, CONTROL), (SDLK_Y, COMMAND | SHIFT)] {
                assert_eq!(press(&mut s, key, held, false).1, 0);
            }
            s.give("super+j");
            assert_eq!(press(&mut s, SDLK_J, COMMAND, false).1, 0);
        }
    }

    #[test]
    fn unlisted_shortcuts_are_offered_to_the_desktop_first() {
        let mut s = shortcuts(None);
        assert_eq!(
            press(&mut s, SDLK_LEFT, COMMAND, true),
            (vec![Consumed, Forward, Forward], 1)
        );
        assert_eq!(
            press(&mut s, SDLK_LEFT, COMMAND, false),
            (vec![Consumed; 3], 2)
        );
        // Hiding the only window helps nobody, even if the desktop is fine
        // with it.
        assert_eq!(press(&mut s, SDLK_H, COMMAND, true), (vec![Consumed; 3], 1));
        // Without a way to ask, the Mac gets the key.
        let mut left = event(SDLK_LEFT, 105, true, false);
        assert_eq!(
            s.route(&mut left, COMMAND, Instant::now(), |_, _| false),
            Forward
        );
        assert!(s.lent.is_empty());
    }

    #[test]
    fn owners_override_the_defaults() {
        let mut s = shortcuts(Some(hyprland_binds()));
        for (text, owner) in [
            ("Super+K", ShortcutOwner::Desktop),
            ("super+j", ShortcutOwner::App),
            ("cmd + right", ShortcutOwner::App),
        ] {
            s.owners.insert(chord(text).unwrap(), owner);
        }
        assert_eq!(press(&mut s, SDLK_K, COMMAND, false).1, 1);
        assert_eq!(press(&mut s, SDLK_J, COMMAND, false).1, 0);
        assert_eq!(press(&mut s, SDLK_RIGHT, COMMAND, false).1, 0);
        // The desktop doesn't see any of those with the same modifiers, so it
        // gets back what it uses.
        let long = COMMAND | SHIFT;
        s.owners
            .insert(chord("super+shift+j").unwrap(), ShortcutOwner::Desktop);
        assert!(!s.claims(long) && !s.claims(CONTROL | OPTION));
        s.give("super+shift+t");
        s.give("ctrl+alt+delete");
        assert!(s.claims(long) && s.claims(CONTROL | OPTION) && !s.claims(CONTROL));
        let mut binds = hyprland_binds();
        let more = [
            json!({"modmask": 65, "key": "2"}),
            json!({"modmask": 12, "key": "2"}),
        ];
        binds.as_array_mut().unwrap().extend(more);
        for listed in [true, false] {
            s.list(listed.then(|| binds.clone()));
            for held in [long, CONTROL | OPTION] {
                assert_eq!(
                    press(&mut s, SDLK_2, held, false),
                    (vec![Consumed; 3], 2 - u32::from(listed))
                );
                let unused = press(&mut s, SDLK_Y, held, true);
                let asked = (vec![Consumed, Forward, Forward], 1);
                assert_eq!(unused, if listed { (vec![Forward; 3], 0) } else { asked });
            }
            assert_eq!(press(&mut s, SDLK_T, long, false).1, 0);
            assert_eq!(press(&mut s, SDLK_DELETE, CONTROL | OPTION, false).1, 0);
        }
        assert_eq!(
            chord("super+shift+page_up"),
            Some((Trigger::Key(SDLK_PAGEUP.0), COMMAND | SHIFT))
        );
        for bad in ["", "super", "super+nope", "a+b"] {
            assert_eq!(chord(bad), None, "{bad}");
        }
        // Without modifiers, it would be all the time.
        let owners = [("f5", ShortcutOwner::App), ("shift+f6", ShortcutOwner::App)];
        let mut s = Shortcuts::default();
        s.decide(&owners.map(|(text, owner)| (text.into(), owner)).into());
        assert!(!s.claims(0) && !s.claims(SHIFT));
    }

    #[test]
    fn ctrl_gives_the_app_what_the_desktop_keeps() {
        let of = |s: &Shortcuts, key, held| s.passed(&event(key, 999, true, false), held);
        let mut s = shortcuts(Some(hyprland_binds()));
        assert!(s.claims(BOTH) && !s.claims(BOTH | SHIFT) && !s.claims(CONTROL));
        // The one of the split and the one of Chinese are letters, too.
        for key in [SDLK_RIGHT, SDLK_I, SDLK_J, SDLK_Q] {
            assert_eq!(of(&s, key, BOTH), Some(COMMAND), "{:#x}", key.0);
        }
        // A place on the keyboard instead of a character.
        let two = event(SDLK_2, 3, true, false);
        assert_eq!(s.passed(&two, BOTH), Some(COMMAND));
        assert_eq!(of(&s, SDLK_T, BOTH | SHIFT), Some(COMMAND | SHIFT));
        // The app has these already, or shouldn't get them at all.
        for key in [
            SDLK_C, SDLK_T, SDLK_LEFT, SDLK_3, SDLK_TAB, SDLK_SPACE, SDLK_GRAVE, SDLK_H, SDLK_M,
            SDLK_LCTRL, SDLK_F24,
        ] {
            assert_eq!(of(&s, key, BOTH), None, "{:#x}", key.0);
        }
        // The Mac would log out.
        assert_eq!(of(&s, SDLK_Q, BOTH | SHIFT), None);
        for held in [0, COMMAND, CONTROL, CONTROL | SHIFT] {
            assert_eq!(of(&s, SDLK_J, held), None);
        }
        // What the desktop got before Ctrl was down stays there until it is let go.
        let mut j = event(SDLK_J, 999, true, false);
        assert_eq!(
            s.route(&mut j, COMMAND, Instant::now(), |_, _| true),
            Consumed
        );
        assert_eq!(of(&s, SDLK_J, BOTH), None);
        s.reset();
        // Its own ones with Ctrl come back to it, unless the app needs them.
        let mut binds = hyprland_binds();
        let more = [
            json!({"modmask": 68, "key": "J"}),
            json!({"modmask": 68, "key": "C"}),
            json!({"modmask": 69, "key": "T"}),
        ];
        binds.as_array_mut().unwrap().extend(more);
        s.list(Some(binds.clone()));
        assert_eq!(of(&s, SDLK_J, BOTH), Some(COMMAND));
        assert_eq!(press(&mut s, SDLK_C, BOTH, false), (vec![Consumed; 3], 1));
        assert_eq!(of(&s, SDLK_T, BOTH | SHIFT), None);
        // Wishes count as they were written.
        s.owners
            .insert(chord("super+ctrl+j").unwrap(), ShortcutOwner::Desktop);
        s.owners
            .insert(chord("super+c").unwrap(), ShortcutOwner::Desktop);
        s.give("super+code:11");
        s.give("super+q");
        assert_eq!(of(&s, SDLK_J, BOTH), None);
        assert_eq!(press(&mut s, SDLK_J, BOTH, false), (vec![Consumed; 3], 1));
        assert_eq!(of(&s, SDLK_C, BOTH), Some(COMMAND));
        assert_eq!((s.passed(&two, BOTH), of(&s, SDLK_Q, BOTH)), (None, None));
        // Somebody talks while these are down.
        let talk = json!({"modmask": 68, "key": "D", "release": true});
        binds.as_array_mut().unwrap().push(talk);
        let mut s = shortcuts(Some(binds));
        assert!(!s.claims(BOTH));
        assert_eq!(
            (of(&s, SDLK_J, BOTH), of(&s, SDLK_I, BOTH)),
            (None, Some(COMMAND))
        );
        // Home and the search of a phone are among those that a Mac keeps.
        assert_eq!(of(&s, SDLK_H, BOTH), None);
        s.phone = true;
        for key in [SDLK_H, SDLK_SPACE, SDLK_TAB, SDLK_I] {
            assert_eq!(of(&s, key, BOTH), Some(COMMAND), "{:#x}", key.0);
        }
        s.phone = false;
        s.linux = true;
        assert_eq!(of(&s, SDLK_I, BOTH), None);
        // Another desktop takes what it wants before anybody asks.
        let s = shortcuts(None);
        assert!(!s.claims(BOTH));
        assert_eq!(of(&s, SDLK_3, BOTH), Some(COMMAND));
        assert_eq!((of(&s, SDLK_J, BOTH), of(&s, SDLK_TAB, BOTH)), (None, None));
    }

    // The launcher shows who gets what by rules of its own, without SDL.
    #[test]
    fn decides_as_the_launcher_says() {
        let mut seed = 1u32;
        let mut one_in = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16).is_multiple_of(n)
        };
        let names = "1234567890-=qwertyuiop[]asdfghjkl;'`\\zxcvbnm,./";
        let mut names: Vec<_> = names.chars().map(String::from).collect();
        names.extend((1..=12).map(|n| format!("f{n}")));
        let others = "return escape tab space backspace delete home end pageup pagedown";
        let others = others.split(' ').chain(["left", "right", "up", "down"]);
        names.extend(others.map(String::from));
        let masks = [
            (64, COMMAND),
            (65, COMMAND | SHIFT),
            (68, BOTH),
            (69, BOTH | SHIFT),
        ];
        let mut seen = [0; 4];
        for _ in 0..50 {
            let (mut binds, mut owners) = (vec![], Owners::new());
            for (name, (mask, held)) in names.iter().flat_map(|n| masks.map(|m| (n, m))) {
                if one_in(2) {
                    let about = if one_in(8) { "Toggle window split" } else { "" };
                    binds.push(json!({"modmask": mask, "key": name, "description": about,
                        "non_consuming": one_in(8)}));
                }
                if one_in(8) {
                    let owner = [ShortcutOwner::App, ShortcutOwner::Desktop];
                    let text = shortcuts::modifiers(held) + "+" + name;
                    owners.insert(text, owner[usize::from(one_in(2))]);
                }
            }
            if one_in(4) {
                binds.push(json!({"modmask": 68, "key": "XF86Launch1", "release": true}));
            }
            let binds = Value::Array(binds);
            let mut s = shortcuts(Some(binds.clone()));
            s.decide(&owners);
            let gets = |key: SDL_Keycode, held| {
                let k = event(key, 999, true, false);
                let closes = key == SDLK_Q && !s.taken(&k, held);
                let app = !closes && s.owner(&k, held) == Owner::App;
                s.passed(&k, held).or(app.then_some(held))
            };
            let list = shortcuts::List::of(shortcuts::parse(&binds));
            let rules = shortcuts::Rules {
                list: &list,
                owners: &owners,
            };
            for bind in &list.binds {
                let Some(Trigger::Key(key)) = trigger(&bind.key) else {
                    panic!("{bind:?}");
                };
                let key = SDL_Keycode(key);
                let app = rules.owner(bind) == ShortcutOwner::App;
                let sent = app.then(|| rules.sent(bind));
                assert_eq!(gets(key, bind.held), sent, "{bind:?} {owners:?}");
                let with_ctrl = gets(key, bind.held | CONTROL);
                let with_ctrl = with_ctrl.filter(|_| !app && bind.held & CONTROL == 0);
                assert_eq!(
                    with_ctrl.filter(|sent| *sent == bind.held),
                    rules.sent_with_ctrl(bind),
                    "{bind:?} {owners:?}"
                );
                let kind = [
                    sent.is_none(),
                    sent == Some(bind.held),
                    sent.is_some(),
                    true,
                ];
                seen[kind.iter().position(|is| *is).unwrap()] += 1;
            }
            assert!(list.binds.len() > 100);
        }
        // Left to the desktop, given to the app as it is, and without Ctrl.
        assert!(seen[..3].iter().all(|count| *count > 100), "{seen:?}");
    }
}
