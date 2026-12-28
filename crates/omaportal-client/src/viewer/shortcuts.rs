// Shortcut sharing for app mirrors.
//
// Super is both the desktop's modifier and the Mac's Cmd. While Super alone is
// held over a mirror, the viewer inhibits the compositor's shortcuts and picks
// an owner for the next key. Super+C belongs to the app and goes to the Mac.
// Super+2 belongs to the desktop: the viewer steps aside, presses the key on a
// virtual keyboard and takes the shortcuts back. All of that happens on SDL's
// Wayland connection, which keeps the requests in order. The rest of the time
// the compositor is in charge, so media keys, hold-to-talk and longer
// shortcuts work as they do in any other window.
use super::keys::mac_key;
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use crate::settings::{Settings, ShortcutOwner};
use omaportal_session::hyprland;
use sdl3_sys::everything::*;
use std::{
    collections::BTreeMap,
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
struct Bind {
    trigger: Trigger,
    held: i32,
    repeat: bool,
    // The compositor acts on it and still sends it to the window.
    passes: bool,
    // Only the desktop can do it, whatever letter it is on.
    ours: bool,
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

pub struct Shortcuts {
    owners: BTreeMap<(Trigger, i32), ShortcutOwner>,
    // Hyprland can list its shortcuts. Others only answer by using a key.
    binds: Option<Vec<Bind>>,
    scroll_delay: Duration,
    lent: Vec<Lent>,
    /// The app and this desktop both run on Linux, where Super is for the desktop.
    pub linux: bool,
}

// The Mac equivalents switch away from, hide or minimize the only window a
// mirror can show.
fn window_key(key: SDL_Keycode) -> bool {
    matches!(key, SDLK_TAB | SDLK_SPACE | SDLK_GRAVE | SDLK_H | SDLK_M)
}
fn app_key(key: SDL_Keycode) -> bool {
    (SDLK_A.0..=SDLK_Z.0).contains(&key.0)
        || matches!(
            key,
            SDLK_COMMA
                | SDLK_PERIOD
                | SDLK_SLASH
                | SDLK_SEMICOLON
                | SDLK_APOSTROPHE
                | SDLK_LEFTBRACKET
                | SDLK_RIGHTBRACKET
                | SDLK_BACKSLASH
                | SDLK_MINUS
                | SDLK_EQUALS
                | SDLK_BACKSPACE
                | SDLK_DELETE
        )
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
    pub fn new(settings: &Settings) -> Self {
        let mut owners = BTreeMap::new();
        for (text, owner) in &settings.shortcut_owners {
            match chord(text) {
                Some((_, held)) if *owner == ShortcutOwner::App && held & !SHIFT == 0 => {
                    eprintln!("{text:?} can't be given to the app without Super, Ctrl or Alt");
                }
                Some(chord) => {
                    owners.insert(chord, *owner);
                }
                None => eprintln!("Ignoring unknown shortcut {text:?}"),
            }
        }
        let mut shortcuts = Self {
            owners,
            binds: None,
            scroll_delay: Duration::ZERO,
            lent: vec![],
            linux: false,
        };
        shortcuts.refresh();
        shortcuts
    }
    #[cfg(test)]
    pub fn listed(binds: serde_json::Value) -> Self {
        Self {
            owners: BTreeMap::new(),
            binds: Some(parse_binds(&binds)),
            scroll_delay: Duration::ZERO,
            lent: vec![],
            linux: false,
        }
    }
    #[cfg(test)]
    pub fn give(&mut self, text: &str) {
        self.owners.insert(chord(text).unwrap(), ShortcutOwner::App);
    }
    /// Pick up shortcuts changed while another window had focus.
    pub fn refresh(&mut self) {
        self.binds = hyprland::ask("j/binds").map(|list| parse_binds(&list));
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
    /// Whether one with these modifiers was given to the Mac. Super alone needs
    /// no such wish.
    pub fn claims(&self, held: i32) -> bool {
        let mut owners = self.owners.iter();
        owners.any(|((_, with), owner)| *with == held && *owner == ShortcutOwner::App)
    }
    pub fn uses(&self, trigger: Trigger, held: i32) -> bool {
        self.bind(&[trigger], held).is_some()
    }
    fn bind(&self, triggers: &[Trigger], held: i32) -> Option<&Bind> {
        self.binds
            .iter()
            .flatten()
            .find(|b| b.held == held && triggers.contains(&b.trigger))
    }
    /// Whether it isn't for this window, whatever it would mean here.
    pub fn taken(&self, k: &SDL_KeyboardEvent, held: i32) -> bool {
        self.wish(k, held).is_some() || self.owner(k, held) == Owner::Desktop
    }
    fn wish(&self, k: &SDL_KeyboardEvent, held: i32) -> Option<ShortcutOwner> {
        self.owners.get(&(Trigger::Key(k.key.0), held)).copied()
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
        if window_key(k.key) || bind.is_some_and(|b| b.ours) {
            Owner::Desktop
        } else if app_key(k.key) {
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

// Hyprland names keys as X does. SDL agrees on the rest.
fn key_named(name: &str) -> Option<Trigger> {
    let name = match name.to_ascii_lowercase().as_str() {
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "semicolon" => ";",
        "apostrophe" => "'",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        "prior" | "page_up" => "PageUp",
        "next" | "page_down" => "PageDown",
        "print" => "PrintScreen",
        _ => name,
    };
    let name = std::ffi::CString::new(name).ok()?;
    let key = unsafe { SDL_GetKeyFromName(name.as_ptr()) };
    (key != SDLK_UNKNOWN).then_some(Trigger::Key(key.0))
}
fn chord(text: &str) -> Option<(Trigger, i32)> {
    let mut held = 0;
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "cmd" | "command" => held |= COMMAND,
            "shift" => held |= SHIFT,
            "ctrl" | "control" => held |= CONTROL,
            "alt" | "option" => held |= OPTION,
            _ if key.is_none() => key = Some(key_named(part)?),
            _ => return None,
        }
    }
    Some((key?, held))
}

fn parse_binds(list: &serde_json::Value) -> Vec<Bind> {
    let parse = |bind: &serde_json::Value| {
        let text = |field: &str| bind[field].as_str().unwrap_or_default();
        let flag = |field: &str| bind[field].as_bool().unwrap_or_default();
        if !text("submap").is_empty() && !flag("submap_universal") {
            return None;
        }
        let trigger = match (text("key"), bind["keycode"].as_u64()) {
            ("", Some(code)) => Trigger::Code(code.checked_sub(8)?.try_into().ok()?),
            ("mouse:272", _) => Trigger::Button(1),
            ("mouse:274", _) => Trigger::Button(2),
            ("mouse:273", _) => Trigger::Button(3),
            ("mouse_up" | "mouse_down", _) => Trigger::Wheel,
            (name, _) => key_named(name)?,
        };
        let mask = bind["modmask"].as_u64()?;
        let held = [(1, SHIFT), (4, CONTROL), (8, OPTION), (64, COMMAND)]
            .iter()
            .fold(
                0,
                |held, (bit, m)| if mask & bit != 0 { held | m } else { held },
            );
        let about = ["description", "dispatcher", "arg"].map(text).join(" ");
        let about = about.to_ascii_lowercase();
        Some(Bind {
            trigger,
            held,
            repeat: flag("repeat"),
            passes: flag("non_consuming"),
            ours: [
                // Without it there would be no way to start typing Chinese.
                "input language",
                "input method",
                "keyboard layout",
                "fcitx5-remote",
                "switchxkblayout",
                // Two windows side by side or one above the other.
                "window split",
                "togglesplit",
            ]
            .iter()
            .any(|name| about.contains(name)),
        })
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Verdict::*;

    // The shapes a real Hyprland 0.57 prints.
    fn hyprland_binds() -> Vec<Bind> {
        parse_binds(&serde_json::json!([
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
        ]))
    }
    fn shortcuts(binds: Option<Vec<Bind>>) -> Shortcuts {
        Shortcuts {
            owners: BTreeMap::new(),
            binds,
            scroll_delay: Duration::ZERO,
            lent: vec![],
            linux: false,
        }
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
    fn knows_the_split_without_a_description() {
        let binds = parse_binds(&serde_json::json!([
            {"modmask": 64, "key": "J", "dispatcher": "layoutmsg", "arg": "togglesplit"},
            {"modmask": 64, "key": "J", "dispatcher": "togglesplit", "arg": ""},
            {"modmask": 64, "key": "J", "dispatcher": "layoutmsg", "arg": "cyclenext"},
        ]));
        assert_eq!(
            binds.iter().map(|b| b.ours).collect::<Vec<_>>(),
            [true, true, false]
        );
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
        s.binds
            .as_mut()
            .unwrap()
            .extend(parse_binds(&serde_json::json!([
                {"modmask": 65, "key": "2"}, {"modmask": 12, "key": "2"},
            ])));
        for listed in [true, false] {
            if !listed {
                s.binds = None;
            }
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
        let s = Shortcuts::new(&Settings {
            shortcut_owners: owners.map(|(text, owner)| (text.into(), owner)).into(),
            ..Default::default()
        });
        assert!(!s.claims(0) && !s.claims(SHIFT));
    }
}
