//! What this desktop does with Super and another key, and who gets that in an app
//! of a Mac. Only Hyprland lists its shortcuts.
use crate::{
    hyprland,
    settings::ShortcutOwner::{self, App, Desktop},
};
use omaportal_proto::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use serde_json::Value;
use std::collections::BTreeMap;

/// What the user has decided. The texts are such as "super+ctrl+j".
pub type Owners = BTreeMap<String, ShortcutOwner>;

pub const BOTH: i32 = COMMAND | CONTROL;

/// What a US keyboard types from this key on, as X counts them.
const US: [(u16, &str); 4] = [
    (10, "1234567890-="),
    (24, "qwertyuiop[]"),
    (38, "asdfghjkl;'`"),
    (51, "\\zxcvbnm,./"),
];

/// The other keys that a Mac has as well, apart from F1 to F12.
const NAMED: [&str; 14] = [
    "return",
    "escape",
    "tab",
    "space",
    "backspace",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
    "left",
    "right",
    "up",
    "down",
];

fn types(name: &str) -> bool {
    name.len() == 1 && US.iter().any(|(_, keys)| keys.contains(name))
}

/// The Mac equivalents switch away from, hide or minimize the only window a
/// mirror can show.
pub fn window_key(name: &str) -> bool {
    matches!(name, "tab" | "space" | "`" | "h" | "m")
}

/// What apps use with Super, whatever the desktop does with it.
pub fn app_key(name: &str) -> bool {
    let digit = name.starts_with(|c: char| c.is_ascii_digit());
    matches!(name, "backspace" | "delete") || types(name) && !digit
}

/// What is pressed while modifiers are held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// In small letters, or the character that it types. Or "mouse:272".
    Name(String),
    /// A place on the keyboard, as X counts them.
    Code(u16),
}

impl Key {
    fn named(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        if let Some(code) = name.strip_prefix("code:") {
            return code.parse().ok().map(Self::Code);
        }
        // Hyprland names keys as X does.
        let name = match name.as_str() {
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
            "prior" | "page_up" => "pageup",
            "next" | "page_down" => "pagedown",
            "print" => "printscreen",
            name => name,
        };
        (!name.is_empty()).then(|| Self::Name(name.into()))
    }

    fn name(&self) -> String {
        let typed = |code: &u16| {
            let mut rows = US.iter();
            rows.find_map(|(first, keys)| keys.chars().nth(code.checked_sub(*first)?.into()))
        };
        match self {
            Self::Name(name) => name.clone(),
            Self::Code(code) => typed(code).map_or(String::new(), String::from),
        }
    }

    fn label(&self) -> String {
        match self.name().as_str() {
            "pageup" => "Page Up".into(),
            "pagedown" => "Page Down".into(),
            name => {
                let mut letters = name.chars();
                let first = letters.next().map(|c| c.to_ascii_uppercase());
                first.into_iter().chain(letters).collect()
            }
        }
    }

    /// Whether a Mac has it, too.
    fn known(&self) -> bool {
        let name = self.name();
        let number = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok());
        types(&name)
            || NAMED.contains(&name.as_str())
            || number.is_some_and(|n| (1..=12).contains(&n))
    }
}

/// Reads one as the settings have it.
pub fn chord(text: &str) -> Option<(Key, i32)> {
    let mut held = 0;
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "cmd" | "command" => held |= COMMAND,
            "shift" => held |= SHIFT,
            "ctrl" | "control" => held |= CONTROL,
            "alt" | "option" => held |= OPTION,
            _ if key.is_none() => key = Some(Key::named(part)?),
            _ => return None,
        }
    }
    Some((key?, held))
}

/// Such as "Super+Ctrl".
pub fn modifiers(held: i32) -> String {
    let names = [
        (COMMAND, "Super"),
        (SHIFT, "Shift"),
        (CONTROL, "Ctrl"),
        (OPTION, "Alt"),
    ];
    let held = names.iter().filter(|(m, _)| held & m != 0);
    held.map(|(_, name)| *name).collect::<Vec<_>>().join("+")
}

/// One that the desktop has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bind {
    pub key: Key,
    pub held: i32,
    /// What it does.
    pub about: String,
    pub repeat: bool,
    /// The desktop acts on it and still sends it to the window.
    pub passes: bool,
    /// It also matters when the key is let go, as if to talk.
    pub holds: bool,
    /// Only the desktop can do it, whatever letter it is on.
    pub ours: bool,
}

impl Bind {
    fn is(&self, key: &Key, held: i32) -> bool {
        held == self.held && (*key == self.key || key.name() == self.key.name())
    }

    /// As the settings have it.
    fn text(&self) -> String {
        let key = match &self.key {
            Key::Name(name) => name.clone(),
            Key::Code(code) => format!("code:{code}"),
        };
        modifiers(self.held).to_ascii_lowercase() + "+" + &key
    }

    pub fn label(&self) -> String {
        modifiers(self.held) + "+" + &self.key.label()
    }

    /// The same key with these modifiers, as a Mac writes it.
    pub fn on_a_mac(&self, held: i32) -> String {
        let signs = [(CONTROL, '⌃'), (OPTION, '⌥'), (SHIFT, '⇧'), (COMMAND, '⌘')];
        let held = signs.iter().filter(|(m, _)| held & m != 0);
        held.map(|(_, sign)| *sign).collect::<String>() + &self.key.label()
    }
}

/// Reads the answer to `j/binds`.
pub fn parse(list: &Value) -> Vec<Bind> {
    let parse = |bind: &Value| {
        let text = |field: &str| bind[field].as_str().unwrap_or_default();
        let flag = |field: &str| bind[field].as_bool().unwrap_or_default();
        if !text("submap").is_empty() && !flag("submap_universal") {
            return None;
        }
        let key = match (text("key"), bind["keycode"].as_u64()) {
            ("", Some(code)) => Key::Code(code.try_into().ok()?),
            (name, _) => Key::named(name)?,
        };
        let mask = bind["modmask"].as_u64()?;
        let held = [(1, SHIFT), (4, CONTROL), (8, OPTION), (64, COMMAND)]
            .iter()
            .fold(
                0,
                |held, (bit, m)| if mask & bit != 0 { held | m } else { held },
            );
        let command = format!("{} {}", text("dispatcher"), text("arg"));
        let all = format!("{} {command}", text("description")).to_ascii_lowercase();
        Some(Bind {
            key,
            held,
            about: match text("description") {
                "" => command.trim().into(),
                description => description.into(),
            },
            repeat: flag("repeat"),
            passes: flag("non_consuming"),
            holds: flag("release") || flag("longPress"),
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
            .any(|name| all.contains(name)),
        })
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse)
        .collect()
}

/// Whether Super and Ctrl can be for the app. The desktop gets its own ones back,
/// but only as a tap on a key. That is too short to talk, and no mouse.
pub fn shares_ctrl(all: &[Bind]) -> bool {
    let mouse = |key: &Key| matches!(key, Key::Name(name) if name.starts_with("mouse"));
    let mut both = all.iter().filter(|bind| bind.held == BOTH);
    !both.any(|bind| bind.holds || mouse(&bind.key))
}

/// Those with Super that an app could use, too.
pub struct List {
    pub binds: Vec<Bind>,
    shares_ctrl: bool,
}

impl List {
    pub fn of(all: Vec<Bind>) -> Self {
        let shares_ctrl = shares_ctrl(&all);
        let mut binds: Vec<Bind> = vec![];
        for bind in all {
            let twice = binds.iter().any(|other| other.is(&bind.key, bind.held));
            if bind.held & COMMAND != 0 && bind.key.known() && !twice {
                binds.push(bind);
            }
        }
        binds.sort_by_key(|bind| bind.held);
        Self { binds, shares_ctrl }
    }
}

/// None if this desktop doesn't say what it has.
pub fn listed() -> Option<List> {
    Some(List::of(parse(&hyprland::ask("j/binds")?)))
}

/// Who gets what in the apps of one Mac. The viewer decides the same for every
/// key, whether the desktop uses it or not.
pub struct Rules<'a> {
    pub list: &'a List,
    pub owners: &'a Owners,
}

impl Rules<'_> {
    fn wish(&self, key: &Key, held: i32) -> Option<ShortcutOwner> {
        let same =
            |text: &str| chord(text).is_some_and(|(k, h)| h == held && k.name() == key.name());
        let mut owners = self.owners.iter();
        owners.find(|(text, _)| same(text)).map(|(_, owner)| *owner)
    }

    pub fn owner(&self, bind: &Bind) -> ShortcutOwner {
        if let Some(owner) = self.wish(&bind.key, bind.held) {
            return owner;
        }
        let name = bind.key.name();
        let app = match bind.held {
            BOTH if self.list.shares_ctrl => self.stays(&bind.key, COMMAND),
            // It closes the mirror.
            _ if name == "q" => false,
            COMMAND => app_key(&name) && !window_key(&name) && !bind.ours,
            _ => bind.passes,
        };
        if app { App } else { Desktop }
    }

    /// Whether the app gets this one if Ctrl is held as well.
    fn stays(&self, key: &Key, held: i32) -> bool {
        let wish = self.wish(key, held);
        match key.name().as_str() {
            // With Shift, a Mac logs out.
            "q" => held == COMMAND && wish != Some(App),
            name if window_key(name) => false,
            _ => match self.list.binds.iter().find(|bind| bind.is(key, held)) {
                Some(bind) => self.owner(bind) == Desktop,
                None => wish == Some(Desktop),
            },
        }
    }

    /// The modifiers that the app sees, if this one is for it.
    pub fn sent(&self, bind: &Bind) -> i32 {
        let bare = bind.held & !CONTROL;
        let as_it_is = bare == bind.held || self.wish(&bind.key, bind.held).is_some();
        if !as_it_is && self.stays(&bind.key, bare) {
            bare
        } else {
            bind.held
        }
    }

    /// The same if Ctrl is held as well. None if that doesn't bring it to the app.
    pub fn sent_with_ctrl(&self, bind: &Bind) -> Option<i32> {
        let long = bind.held | CONTROL;
        let mut binds = self.list.binds.iter();
        let other = binds.find(|other| other.is(&bind.key, long));
        let free = self.wish(&bind.key, long).is_none()
            && other.is_none_or(|other| self.owner(other) == App);
        (long != bind.held && free && self.stays(&bind.key, bind.held)).then_some(bind.held)
    }
}

/// Gives it to the other side.
pub fn swap(bind: &Bind, list: &List, owners: &mut Owners) {
    let other = match (Rules { list, owners }).owner(bind) {
        App => Desktop,
        Desktop => App,
    };
    owners.retain(|text, _| !chord(text).is_some_and(|(key, held)| bind.is(&key, held)));
    // What it is anyway needs no wish.
    if (Rules { list, owners }).owner(bind) != other {
        owners.insert(bind.text(), other);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Some of what Omarchy has, as Hyprland 0.57 lists it.
    fn omarchy() -> Value {
        json!([
            {"modmask": 68, "key": "RETURN", "keycode": 0, "description": "Herdr"},
            {"modmask": 68, "key": "", "keycode": 10, "description": "Bar panel 1"},
            {"modmask": 68, "key": "TAB", "keycode": 0, "description": "Former workspace"},
            {"modmask": 68, "key": "V", "keycode": 0, "description": "Clipboard manager"},
            {"modmask": 64, "key": "", "keycode": 10, "description": "Switch to workspace 1"},
            {"modmask": 64, "key": "", "keycode": 20, "description": "Expand window left"},
            {"modmask": 64, "key": "J", "keycode": 0, "description": "Toggle window split",
             "dispatcher": "HL.Dispatcher(layout)", "arg": "126"},
            {"modmask": 64, "key": "T", "keycode": 0, "description": "Toggle window floating"},
            {"modmask": 64, "key": "V", "keycode": 0, "description": "Universal paste"},
            {"modmask": 64, "key": "Q", "keycode": 0, "description": "Close window"},
            {"modmask": 64, "key": "TAB", "keycode": 0, "description": "Next workspace"},
            {"modmask": 64, "key": "RETURN", "keycode": 0, "dispatcher": "exec", "arg": "foot"},
            {"modmask": 65, "key": "T", "keycode": 0, "description": "Activity"},
            {"modmask": 65, "key": "LEFT", "keycode": 0, "description": "Swap window"},
            {"modmask": 69, "key": "LEFT", "keycode": 0, "description": "Move window"},
            // Nothing for an app: no Super, no such key on a Mac, or the same again.
            {"modmask": 8, "key": "TAB", "keycode": 0, "description": "Next window"},
            {"modmask": 64, "key": "Super_R", "keycode": 0, "description": "Dictate"},
            {"modmask": 64, "key": "PRINT", "keycode": 0, "description": "Color picker"},
            {"modmask": 65, "key": "", "keycode": 201, "description": "Menu"},
            {"modmask": 64, "key": "mouse:272", "keycode": 0, "description": "Move window"},
            {"modmask": 64, "key": "j", "keycode": 0, "description": "Again"},
            {"modmask": 64, "key": "END", "keycode": 0, "submap": "resize"},
        ])
    }

    fn table(list: &List, owners: &Owners) -> Vec<String> {
        let rules = Rules { list, owners };
        let row = |bind: &Bind| {
            let what = match (rules.owner(bind), rules.sent_with_ctrl(bind)) {
                (App, _) => format!("app {}", bind.on_a_mac(rules.sent(bind))),
                (Desktop, Some(held)) => format!("here, Ctrl {}", bind.on_a_mac(held)),
                (Desktop, None) => "here".into(),
            };
            format!("{} {what}", bind.label())
        };
        list.binds.iter().map(row).collect()
    }

    #[test]
    fn says_who_gets_what() {
        let list = List::of(parse(&omarchy()));
        assert_eq!(
            table(&list, &Owners::new()),
            [
                "Super+1 here, Ctrl ⌘1",
                "Super+- app ⌘-",
                "Super+J here, Ctrl ⌘J",
                "Super+T app ⌘T",
                "Super+V app ⌘V",
                "Super+Q here, Ctrl ⌘Q",
                "Super+Tab here",
                "Super+Return here, Ctrl ⌘Return",
                "Super+Shift+T here, Ctrl ⇧⌘T",
                "Super+Shift+Left here",
                "Super+Ctrl+Return app ⌘Return",
                "Super+Ctrl+1 app ⌘1",
                "Super+Ctrl+Tab here",
                "Super+Ctrl+V here",
                "Super+Shift+Ctrl+Left here",
            ]
        );
        let about = |i: usize| list.binds[i].about.as_str();
        assert_eq!((about(2), about(7)), ("Toggle window split", "exec foot"));
    }

    #[test]
    fn what_the_user_decides_comes_first() {
        let list = List::of(parse(&omarchy()));
        let bind = |label: &str| list.binds.iter().find(|b| b.label() == label).unwrap();
        let mut owners = Owners::new();
        let mut swap = |label, expected: &[(&str, ShortcutOwner)]| {
            super::swap(bind(label), &list, &mut owners);
            let expected = expected
                .iter()
                .map(|(text, owner)| ((*text).into(), *owner));
            assert_eq!(owners, expected.collect(), "{label}");
            table(&list, &owners)
        };
        let now = swap("Super+T", &[("super+t", Desktop)]);
        assert_eq!(now[3], "Super+T here, Ctrl ⌘T");
        // Back to what it is without a wish.
        assert_eq!(swap("Super+T", &[])[3], "Super+T app ⌘T");
        let now = swap("Super+1", &[("super+code:10", App)]);
        assert_eq!([&now[0], &now[11]], ["Super+1 app ⌘1", "Super+Ctrl+1 here"]);
        swap("Super+1", &[]);
        let now = swap("Super+Ctrl+Return", &[("super+ctrl+return", Desktop)]);
        assert_eq!(
            [&now[7], &now[10]],
            ["Super+Return here", "Super+Ctrl+Return here"]
        );
        swap("Super+Ctrl+Return", &[]);
        // What was given to the app gets there as it was pressed.
        let now = swap("Super+Ctrl+V", &[("super+ctrl+v", App)]);
        assert_eq!(now[13], "Super+Ctrl+V app ⌃⌘V");
        // People write the same in other ways.
        let mut owners = Owners::from([("Cmd + 1".into(), App), ("ctrl+super+j".into(), App)]);
        let now = table(&list, &owners);
        assert_eq!([&now[0], &now[2]], ["Super+1 app ⌘1", "Super+J here"]);
        super::swap(bind("Super+1"), &list, &mut owners);
        assert_eq!(owners.keys().collect::<Vec<_>>(), ["ctrl+super+j"]);
    }

    #[test]
    fn leaves_ctrl_to_who_talks_or_drags_with_it() {
        for other in [
            json!({"modmask": 68, "key": "", "keycode": 201, "release": true}),
            json!({"modmask": 68, "key": "D", "longPress": true}),
            json!({"modmask": 68, "key": "mouse:272", "mouse": true}),
            json!({"modmask": 68, "key": "mouse_up"}),
        ] {
            let mut all = omarchy();
            all.as_array_mut().unwrap().push(other);
            let table = table(&List::of(parse(&all)), &Owners::new());
            assert!(table.contains(&"Super+1 here".into()));
            assert!(table.contains(&"Super+Ctrl+1 here".into()));
            // Nothing else uses this one, so it still arrives.
            assert!(table.contains(&"Super+J here, Ctrl ⌘J".into()));
        }
    }

    #[test]
    fn reads_what_people_write() {
        let key = |name: &str| Key::Name(name.into());
        for (text, expected) in [
            (
                "super+shift+page_up",
                Some((key("pageup"), COMMAND | SHIFT)),
            ),
            (" Cmd + Comma ", Some((key(","), COMMAND))),
            ("ctrl+alt+code:24", Some((Key::Code(24), CONTROL | OPTION))),
            ("", None),
            ("super", None),
            ("a+b", None),
            ("super+code:x", None),
        ] {
            assert_eq!(chord(text), expected, "{text}");
        }
        let labels = [Key::Code(48), Key::Code(35), key("pagedown"), key("f5")];
        assert_eq!(labels.map(|key| key.label()), ["'", "]", "Page Down", "F5"]);
    }

    #[test]
    fn knows_the_split_without_a_description() {
        let binds = parse(&json!([
            {"modmask": 64, "key": "J", "dispatcher": "layoutmsg", "arg": "togglesplit"},
            {"modmask": 64, "key": "J", "dispatcher": "togglesplit", "arg": ""},
            {"modmask": 64, "key": "J", "dispatcher": "layoutmsg", "arg": "cyclenext"},
        ]));
        let ours: Vec<_> = binds.iter().map(|bind| bind.ours).collect();
        assert_eq!(ours, [true, true, false]);
    }
}
