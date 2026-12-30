//! What can be set for each computer, in the order of the list.
use crate::settings::{Machine, Notifications, Settings};

#[derive(Debug, PartialEq, Eq)]
pub enum Value {
    Switch(bool),
    Choice(String),
}

pub struct Preference {
    pub group: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub value: fn(&Settings) -> Value,
    /// To the next value, or back to the one before.
    pub change: fn(&mut Settings, bool),
}

/// What only has a meaning on Linux.
const LINUX: [&str; 4] = [
    "Share Super with apps",
    "App shortcuts",
    "Capture app shortcuts",
    "Notifications",
];

/// What a phone has no use for.
const COMPUTERS: [&str; 8] = [
    "Maximum bitrate",
    "Sharp colors",
    "Resize the original",
    "Cursor size",
    "Desktop mode",
    "Audio",
    "Notifications",
    "Live previews",
];

impl Preference {
    /// Whether it changes anything here.
    pub fn applies(&self, machine: &Machine) -> bool {
        // The decoder of Windows has only the usual colors.
        let known = !cfg!(windows) || self.name != "Sharp colors";
        let meant = !machine.is_phone() || !COMPUTERS.contains(&self.name);
        known && meant && (cfg!(target_os = "linux") || !LINUX.contains(&self.name))
    }
}

fn step(values: &[u32], current: u32, back: bool) -> u32 {
    let mut values = values.iter().copied();
    let (first, last) = (values.clone().next(), values.clone().next_back());
    let next = if back {
        values.rfind(|v| *v < current).or(last)
    } else {
        values.find(|v| *v > current).or(first)
    };
    next.unwrap_or(current)
}

macro_rules! switch {
    ($group:literal, $name:literal, $help:literal, $field:ident) => {
        switch!($group, $name, $help, $field, |on| on)
    };
    ($group:literal, $name:literal, $help:literal, $field:ident, |$on:ident| $shown:expr) => {
        Preference {
            group: $group,
            name: $name,
            help: $help,
            value: |s| {
                let $on = s.$field;
                Value::Switch($shown)
            },
            change: |s, _| s.$field = !s.$field,
        }
    };
}

macro_rules! either {
    ($group:literal, $name:literal, $help:literal, $field:ident, $on:literal, $off:literal) => {
        Preference {
            group: $group,
            name: $name,
            help: $help,
            value: |s| Value::Choice(if s.$field { $on } else { $off }.into()),
            change: |s, _| s.$field = !s.$field,
        }
    };
}

pub static ALL: [Preference; 15] = [
    Preference {
        group: "Picture",
        name: "Maximum bitrate",
        help: "Omaportal sends less when the network can’t keep up, and never more than this.",
        value: |s| Value::Choice(format!("{} Mbps", s.mbps)),
        change: |s, back| s.mbps = step(&[4, 8, 12, 20, 32, 50], s.mbps, back),
    },
    switch!(
        "Picture",
        "Sharp colors",
        "Shows colored text as crisp as the original. Keeps the processor here busier.",
        sharp
    ),
    switch!(
        "Picture",
        "Resize the original",
        "The app’s window over there gets the size of the one here.",
        resize
    ),
    Preference {
        group: "Picture",
        name: "Cursor size",
        help: "How large the other computer’s pointer is, whatever the size of the window.",
        value: |s| Value::Choice(format!("{}%", s.cursor)),
        change: |s, back| s.cursor = step(&[50, 65, 80, 100, 120], s.cursor, back),
    },
    either!(
        "Picture",
        "Desktop mode",
        "Whether a whole desktop starts fullscreen or in a window.",
        windowed,
        "Windowed",
        "Fullscreen"
    ),
    switch!(
        "Keyboard",
        "Share Super with apps",
        "Super and a letter go to the app. Workspaces, launchers and longer shortcuts stay here.",
        smart_shortcuts
    ),
    either!(
        "Keyboard",
        "App shortcuts",
        "Omarchy turns Super+A, C, X and V into other keys. This turns them back for the app. Standard passes on what arrives.",
        omarchy_shortcuts,
        "Omarchy",
        "Standard"
    ),
    switch!(
        "Keyboard",
        "Capture app shortcuts",
        "Asks the desktop to leave all shortcuts to the app. Ctrl+Shift+Esc disconnects.",
        capture_shortcuts
    ),
    switch!(
        "Keyboard",
        "Input method",
        "Compose Chinese, Japanese or Korean here. The app gets the finished text.",
        input_method
    ),
    switch!(
        "Keyboard",
        "On-screen keyboard",
        "Every new window starts with a US keyboard to click on.",
        keyboard
    ),
    switch!(
        "Sharing",
        "Audio",
        "Plays what the app or the desktop plays over there.",
        muted,
        |muted| !muted
    ),
    switch!(
        "Sharing",
        "Clipboard and files",
        "Copy, paste and drop text, pictures and files between both computers. Always off for view only.",
        clipboard
    ),
    Preference {
        group: "Sharing",
        name: "Notifications",
        help: "Shows here what the other computer shows while Omaportal is connected. A click opens the app.",
        value: |s| {
            let choice = match s.notifications {
                Notifications::Used => "Apps used here",
                Notifications::All => "All apps",
                Notifications::Off => "Off",
            };
            Value::Choice(choice.into())
        },
        change: |s, back| {
            use Notifications::*;
            s.notifications = match (s.notifications, back) {
                (Used, false) | (Off, true) => All,
                (All, false) | (Used, true) => Off,
                (Off, false) | (All, true) => Used,
            }
        },
    },
    switch!(
        "Sharing",
        "View only",
        "New windows ignore the pointer and the keyboard.",
        view_only
    ),
    switch!(
        "Sharing",
        "Live previews",
        "Shows the selected window in this list. Nothing of it is stored.",
        previews
    ),
];

#[test]
fn some_have_a_meaning_everywhere() {
    let machine = Machine::default();
    let here = ALL.iter().filter(|p| p.applies(&machine)).count();
    let known = LINUX.iter().chain(&COMPUTERS);
    let known = known.filter(|name| ALL.iter().any(|p| p.name == **name));
    assert_eq!(known.count(), LINUX.len() + COMPUTERS.len());
    let elsewhere = ALL.len() - LINUX.len() - usize::from(cfg!(windows));
    assert_eq!(
        here,
        if cfg!(target_os = "linux") {
            ALL.len()
        } else {
            elsewhere
        }
    );
}

#[test]
fn every_preference_changes_something_of_its_own() {
    let initial = Settings::default();
    let mut all = initial.clone();
    for preference in &ALL {
        let mut settings = initial.clone();
        (preference.change)(&mut settings, false);
        assert!(settings != initial, "{}", preference.name);
        assert_ne!((preference.value)(&settings), (preference.value)(&initial));
        (preference.change)(&mut settings, true);
        assert!(settings == initial, "{}", preference.name);
        (preference.change)(&mut all, false);
        assert!(preference.help.ends_with('.'));
    }
    assert_eq!((all.mbps, all.cursor), (32, 100));
    assert!(all.muted && all.windowed && all.keyboard && all.view_only && all.sharp);
    assert!(all.omarchy_shortcuts && all.capture_shortcuts);
    assert!(!all.smart_shortcuts && !all.input_method);
    assert!(!all.resize && !all.previews && !all.clipboard);
    assert_eq!(all.notifications, Notifications::All);
}

#[test]
fn numbers_go_around() {
    let values = [4, 8, 12];
    assert_eq!(
        [4, 5, 12, 99].map(|v| step(&values, v, false)),
        [8, 8, 4, 4]
    );
    assert_eq!(
        [4, 5, 12, 99].map(|v| step(&values, v, true)),
        [12, 4, 8, 12]
    );
}
