//! The windows that Hyprland knows, and what it can do with them.
use anyhow::{Context, Result, anyhow};
use omaportal_session::hyprland;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixStream,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub address: String,
    /// The same for as long as the window is there, and never used again.
    pub id: u32,
    pub pid: i32,
    pub class: String,
    pub title: String,
    /// How to call the workspace that it is on.
    pub workspace: String,
    /// The number of its screen.
    pub screen: i64,
    pub at: (i64, i64),
    pub size: (i64, i64),
    pub floating: bool,
    pub pinned: bool,
    /// How much of a screen it fills, and how much the app thinks it does.
    pub fullscreen: (i64, i64),
    /// Zero for the one that has the focus, and more for those before it.
    pub rank: i64,
    pub terminal: bool,
    pub x11: bool,
}

/// A workspace may have a number, a name or a special place.
pub fn workspace(of: &Value) -> Option<String> {
    let name = of["name"].as_str()?;
    Some(match of["id"].as_i64() {
        Some(id) if id > 0 => id.to_string(),
        _ if name.starts_with("special") => name.to_owned(),
        _ => format!("name:{name}"),
    })
}

impl Window {
    fn parse(of: &Value) -> Option<Self> {
        let text = |name: &str| Some(of[name].as_str()?.to_owned());
        let pair = |name: &str| Some((of[name][0].as_i64()?, of[name][1].as_i64()?));
        let tags = of["tags"].as_array().into_iter().flatten();
        of["mapped"].as_bool().filter(|mapped| *mapped)?;
        Some(Self {
            address: text("address")?,
            id: u32::from_str_radix(of["stableId"].as_str()?, 16).ok()?,
            pid: of["pid"].as_i64()?.try_into().ok()?,
            class: text("class")?,
            title: text("title")?,
            workspace: workspace(&of["workspace"])?,
            screen: of["monitor"].as_i64()?,
            at: pair("at")?,
            size: pair("size")?,
            floating: of["floating"].as_bool()?,
            pinned: of["pinned"].as_bool()?,
            fullscreen: (of["fullscreen"].as_i64()?, of["fullscreenClient"].as_i64()?),
            rank: of["focusHistoryID"].as_i64()?,
            // Omarchy gives this tag to every terminal, and an asterisk to tags
            // that came from a rule.
            terminal: tags
                .filter_map(Value::as_str)
                .any(|tag| tag.trim_end_matches('*') == "terminal"),
            x11: of["xwayland"].as_bool().unwrap_or_default(),
        })
    }

    /// What is too small is a helper that nobody wants to see.
    pub fn worthwhile(&self) -> bool {
        self.size.0 >= 100 && self.size.1 >= 60
    }

    /// Some windows have no title.
    pub fn title_or_class(&self) -> &str {
        if self.title.trim().is_empty() {
            &self.class
        } else {
            &self.title
        }
    }

    /// The app may ask about unsaved work first.
    pub fn close(&self) -> Result<()> {
        run(&action("window.close", &self.address, ""))
    }
}

fn parse(list: &Value) -> Vec<Window> {
    let mut windows: Vec<_> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Window::parse)
        .collect();
    windows.sort_by_key(|window| window.rank);
    windows
}

/// The last one that had the focus is the first.
pub fn all() -> Result<Vec<Window>> {
    let list = hyprland::ask("j/clients").context("Hyprland doesn't answer")?;
    Ok(parse(&list))
}

/// The window that this dialog belongs to. Hyprland doesn't tell. But it only lets
/// windows float by itself if they have one, and that had the focus before.
pub fn parent<'a>(dialog: &Window, all: &'a [Window]) -> Option<&'a Window> {
    let mut related = all.iter().filter(|w| w.pid == dialog.pid && !w.floating);
    related.next().filter(|_| dialog.floating && !dialog.pinned)
}

/// Lua that does this to a window.
pub fn action(name: &str, address: &str, settings: &str) -> String {
    let window = format!("window=\"address:{address}\"");
    format!("hl.dispatch(hl.dsp.{name}({{{settings}{window}}})) ")
}

pub fn run(lua: &str) -> Result<()> {
    hyprland::eval(lua).map_err(|error| anyhow!("Hyprland refuses: {error}"))
}

/// What happens from now on, and what Hyprland says about it.
pub fn events(socket: UnixStream) -> impl Iterator<Item = (String, String)> {
    let lines = BufReader::new(socket).split(b'\n').map_while(Result::ok);
    lines.filter_map(|line| {
        let line = String::from_utf8_lossy(&line);
        let (event, of) = line.split_once(">>")?;
        Some((event.to_owned(), of.to_owned()))
    })
}

/// Gives the keyboard to this window.
pub fn focus(address: &str) -> Result<()> {
    run(&action("focus", address, ""))
}

#[test]
fn dialogs_have_a_window() {
    let window = |address: &str, pid, floating| Window {
        address: address.into(),
        pid,
        floating,
        ..Window::default()
    };
    // The last one with the focus comes first.
    let all = [
        window("ask", 7, true),
        window("other", 8, false),
        window("front", 7, false),
        window("behind", 7, false),
        window("alone", 9, true),
    ];
    let parent = |i: usize| parent(&all[i], &all).map(|w| w.address.as_str());
    assert_eq!([0, 2, 4].map(parent), [Some("front"), None, None]);
    let pinned = Window {
        pinned: true,
        ..all[0].clone()
    };
    assert_eq!(self::parent(&pinned, &all), None);
}

#[test]
fn windows_as_hyprland_lists_them() {
    let window = |more: Value| {
        let mut window = serde_json::json!({
            "address": "0xaaab", "mapped": true, "at": [12, -4], "size": [1488, 958],
            "workspace": {"address": "2", "id": 2, "type": "normal", "name": "2"},
            "monitor": 3, "floating": false, "class": "foot", "title": "~", "pid": 34, "pinned": false,
            "fullscreen": 1, "fullscreenClient": 0, "tags": ["web", "terminal*"],
            "focusHistoryID": 1, "stableId": "1800000c",
        });
        let fields = more.as_object().unwrap().clone();
        window.as_object_mut().unwrap().extend(fields);
        window
    };
    use serde_json::json;
    let special = json!({"address": "special:magic", "type": "special", "name": "special:magic"});
    let list = json!([
        window(json!({})),
        window(json!({"mapped": false})),
        window(json!({"focusHistoryID": 0, "tags": [], "workspace": special})),
        window(json!({"focusHistoryID": 2, "workspace": {"type": "normal", "name": "mail"}})),
        {"address": "0x1"},
    ]);
    let windows = parse(&list);
    let places: Vec<_> = windows.iter().map(|w| w.workspace.as_str()).collect();
    assert_eq!(places, ["special:magic", "2", "name:mail"]);
    assert_eq!((windows[1].id, windows[1].screen), (0x1800_000c, 3));
    assert_eq!((windows[1].at, windows[1].fullscreen), ((12, -4), (1, 0)));
    assert!(windows[1].terminal && !windows[0].terminal);
    assert_eq!(
        action("window.move", "0x1", "workspace=\"2\","),
        "hl.dispatch(hl.dsp.window.move({workspace=\"2\",window=\"address:0x1\"})) "
    );
}
