//! A screen that only the viewer sees. Every mirror has its own, in the size of the
//! viewer's window. Whoever sits at this computer keeps their own screens as they
//! are, apart from the window that is away.
use super::{
    super::service,
    capture::GONE,
    desktop,
    windows::{self, Window, action},
};
use crate::protocol::Size;
use anyhow::{Context, Result};
use omaportal_session::hyprland;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

const NAME: &str = "omaportal-";
/// Pixels for every point. Text looks as it does on a good display.
pub const SCALE: i32 = 2;
/// Screens may not touch each other, or the pointer could wander from one to the
/// next. Hyprland puts new ones of the user's at zero and above.
const FAR: i64 = 5000;
const PLACES: i64 = 6;

pub struct Stage {
    pub name: String,
    /// What Hyprland calls it in its lists.
    screen: i64,
    size: Size,
    place: (i64, i64),
    before: Before,
    /// Says what to put back, should this process not be able to. The lock ends
    /// with the process.
    note: File,
    path: PathBuf,
    over: bool,
}

/// What the viewer borrows from whoever sits here.
#[derive(Clone, Debug, Default, PartialEq)]
struct Before {
    /// The window with the focus.
    focus: Option<String>,
    pointer: Option<(i64, i64)>,
    /// The workspace in front, and its screen.
    place: (String, String),
}
impl Before {
    fn now(screens: &[Value], folder: &Path) -> Self {
        // Another viewer is at it. That one knows how it was before.
        let other = screens.iter().filter(|s| s["focused"] == true);
        let other = other.filter_map(|s| s["name"].as_str());
        let other = other.filter(|name| name.starts_with(NAME));
        for name in other {
            let notes = fs::read_to_string(folder.join(name));
            if let Some(before) = notes.ok().and_then(|n| Self::read(n.lines().next()?)) {
                return before;
            }
        }
        Self {
            focus: active(),
            pointer: pointer(),
            place: front(screens),
        }
    }
    /// The first line of the note.
    fn write(&self) -> String {
        let (workspace, screen) = &self.place;
        let pointer = self.pointer.map(|(x, y)| [x, y]);
        serde_json::json!([self.focus, pointer, workspace, screen]).to_string()
    }
    fn read(line: &str) -> Option<Self> {
        let of: Value = serde_json::from_str(line).ok()?;
        let text = |i: usize| Some(of[i].as_str()?.to_owned());
        Some(Self {
            focus: text(0),
            pointer: of[1][0].as_i64().zip(of[1][1].as_i64()),
            place: (text(2)?, text(3)?),
        })
    }
}

/// Where a window was before.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    address: String,
    workspace: String,
    /// The name of its screen.
    screen: String,
    floating: bool,
    pinned: bool,
    fullscreen: (i64, i64),
    at: (i64, i64),
    size: (i64, i64),
}
impl Home {
    fn of(window: &Window, screens: &[Value]) -> Self {
        let screen = screens.iter().find(|s| s["id"] == window.screen);
        let name = screen.and_then(|s| s["name"].as_str());
        Self {
            address: window.address.clone(),
            workspace: window.workspace.clone(),
            screen: name.unwrap_or_default().to_owned(),
            floating: window.floating,
            pinned: window.pinned,
            fullscreen: window.fullscreen,
            at: window.at,
            size: window.size,
        }
    }
    /// One line of the note.
    fn write(&self) -> String {
        serde_json::json!([
            self.address,
            self.workspace,
            self.screen,
            self.floating,
            self.pinned,
            [self.fullscreen.0, self.fullscreen.1],
            [self.at.0, self.at.1],
            [self.size.0, self.size.1],
        ])
        .to_string()
    }
    fn read(line: &str) -> Option<Self> {
        let of: Value = serde_json::from_str(line).ok()?;
        let text = |i: usize| Some(of[i].as_str()?.to_owned());
        let pair = |i: usize| Some((of[i][0].as_i64()?, of[i][1].as_i64()?));
        Some(Self {
            address: text(0)?,
            workspace: text(1)?,
            screen: text(2)?,
            floating: of[3].as_bool()?,
            pinned: of[4].as_bool()?,
            fullscreen: pair(5)?,
            at: pair(6)?,
            size: pair(7)?,
        })
    }
    /// Lua that brings a window to this place. Its workspace may be gone, since
    /// Hyprland only keeps those with a window. A new one would stay on the stage.
    fn bring(&self, address: &str) -> String {
        let (workspace, screen) = (lua(&self.workspace), lua(&self.screen));
        let mut all = action(
            "window.move",
            address,
            &format!("workspace={workspace},follow=false,"),
        );
        if !self.screen.is_empty() {
            all += &format!(
                "local w,m=hl.get_workspace({workspace}),hl.get_monitor({screen}) \
                 if w and m and w.monitor and w.monitor.name~=m.name then \
                 hl.dispatch(hl.dsp.workspace.move({{workspace={workspace},monitor={screen}}})) end "
            );
        }
        all
    }
    /// Lua that puts the window back as it was.
    fn restore(&self) -> String {
        let act = |name: &str, settings: &str| action(name, &self.address, settings);
        let mut all = act("window.fullscreen_state", NORMAL);
        all += &self.bring(&self.address);
        if self.floating {
            let ((x, y), (w, h)) = (self.at, self.size);
            all += &act("window.float", "action=\"on\",");
            all += &act("window.resize", &format!("x={w},y={h},relative=false,"));
            all += &act("window.move", &format!("x={x},y={y},relative=false,"));
        }
        if self.pinned {
            all += &act("window.pin", "action=\"on\",");
        }
        if self.fullscreen != (0, 0) {
            let (inside, client) = self.fullscreen;
            all += &act(
                "window.fullscreen_state",
                &format!("internal={inside},client={client},action=\"set\","),
            );
        }
        all
    }
}

const NORMAL: &str = "internal=0,client=0,action=\"set\",";
/// It fills its screen, but doesn't know.
const WHOLE: &str = "internal=2,client=0,action=\"set\",";

/// Text for Lua.
pub fn lua(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => quoted.extend(['\\', c]),
            c if c.is_ascii_control() => quoted.push_str(&format!("\\{:03}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted + "\""
}

/// Everything about this screen that Hyprland has to know before it is there, and
/// again whenever it reads its configuration.
///
/// Its workspace needs a number, or Omarchy can't cope with it. A large one is out
/// of the way, but Omarchy may still choose another. New windows open behind the
/// first, so that they get a mirror of their own. Dialogs stay in front.
fn rules(name: &str, Size(w, h): Size, (x, y): (i64, i64)) -> String {
    let number = name.strip_prefix(NAME).unwrap_or_default();
    let here = format!("workspace=\"m[{name}]\"");
    format!(
        "hl.workspace_rule({{workspace=\"9{number:0>3}\",monitor=\"{name}\",default=true}}) \
         hl.monitor({{output=\"{name}\",mode=\"{w}x{h}@60\",position=\"{x}x{y}\",scale={SCALE}}}) \
         hl.window_rule({{name=\"{name}\",match={{{here}}},\
         no_anim=true,idle_inhibit=\"always\",sync_fullscreen=false}}) \
         hl.window_rule({{name=\"{name}-behind\",match={{{here},float=false}},\
         no_initial_focus=true}})"
    )
}

fn screens() -> Vec<Value> {
    match hyprland::ask("j/monitors all") {
        Some(Value::Array(screens)) => screens,
        _ => vec![],
    }
}

/// The first place that no other screen has.
fn free(screens: &[Value]) -> (i64, i64) {
    let taken = |(x, y): (i64, i64)| {
        screens.iter().any(|screen| {
            let at = |name: &str| screen[name].as_i64().unwrap_or(0);
            (at("x") - x).abs() < FAR && (at("y") - y).abs() < FAR
        })
    };
    let place = |i: i64| (-FAR * (i % PLACES + 1), -FAR * (i / PLACES + 1));
    (0..PLACES * PLACES)
        .map(place)
        .find(|place| !taken(*place))
        .unwrap_or(place(0))
}

/// Holds up others that begin or end at the same moment.
fn alone(folder: &Path) -> Result<File> {
    let gate = File::create(folder.join("stages"))?;
    gate.lock()?;
    Ok(gate)
}

/// The workspace that whoever sits here looks at, and the name of its screen.
fn front(screens: &[Value]) -> (String, String) {
    let name = |screen: &Value| screen["name"].as_str().unwrap_or_default().to_owned();
    let own = |screen: &&Value| !name(screen).starts_with(NAME);
    let focused = screens.iter().filter(own).find(|s| s["focused"] == true);
    let Some(screen) = focused.or_else(|| screens.iter().find(own)) else {
        return ("1".into(), String::new());
    };
    let workspace = windows::workspace(&screen["activeWorkspace"]);
    (workspace.unwrap_or_else(|| "1".into()), name(screen))
}

fn active() -> Option<String> {
    let active = hyprland::ask("j/activewindow")?;
    Some(active["address"].as_str()?.to_owned())
}

fn pointer() -> Option<(i64, i64)> {
    let place = hyprland::ask("j/cursorpos")?;
    Some((place["x"].as_i64()?, place["y"].as_i64()?))
}

impl Stage {
    pub fn raise(size: Size) -> Result<Self> {
        let folder = service::folder()?;
        let _alone = alone(&folder)?;
        clear(&folder);
        let others = screens();
        let before = Before::now(&others, &folder);
        let place = free(&others);
        let known = |name: &str| others.iter().any(|s| s["name"].as_str() == Some(name));
        let name = (1..)
            .map(|i| format!("{NAME}{i}"))
            .find(|name| !known(name) && !folder.join(name).exists())
            .context("Too many mirrors")?;
        let path = folder.join(&name);
        let mut options = File::options();
        let mut note = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        note.lock()?;
        writeln!(note, "{}", before.write())?;
        desktop::launch(&["--after", &name])?;
        let mut stage = Self {
            name,
            screen: -1,
            size,
            place,
            before,
            note,
            path,
            over: false,
        };
        stage.rule()?;
        hyprland::request(&format!("/output create headless {}", stage.name));
        let there = screens()
            .iter()
            .find(|s| s["name"].as_str() == Some(&stage.name))
            .and_then(|s| s["id"].as_i64());
        stage.screen = there.context("Hyprland can't make another screen")?;
        // Omarchy looks at every new screen, and leaves the pointer elsewhere.
        point(stage.before.pointer);
        Ok(stage)
    }

    /// Tells Hyprland about it. After a new configuration, it has forgotten.
    pub fn rule(&self) -> Result<()> {
        windows::run(&rules(&self.name, self.size, self.place))
    }

    pub fn resize(&mut self, size: Size) -> Result<()> {
        self.size = size;
        self.rule()
    }

    /// Brings a window here, and lets it fill the screen.
    pub fn take(&mut self, address: &str) -> Result<()> {
        // It is somewhere else if this has just cleared away another stage.
        let windows = windows::all()?;
        let window = windows.iter().find(|w| w.address == address);
        let window = window.context(GONE)?;
        let mut home = Home::of(window, &screens());
        // Another mirror may have it, such as the one before a connection broke.
        // Only that one knows where it was. If it opened there or here, it never
        // was anywhere else.
        if home.screen.starts_with(NAME) {
            let notes = fs::read_to_string(self.path.with_file_name(&home.screen));
            let (_, homes) = read(&notes.unwrap_or_default());
            if let Some(known) = homes.iter().find(|h| h.address == home.address) {
                home = known.clone();
            } else {
                let first = homes
                    .first()
                    .map(|h| (h.workspace.clone(), h.screen.clone()));
                (home.workspace, home.screen) = first.unwrap_or(self.before.place.clone());
                (home.floating, home.fullscreen) = (false, (0, 0));
            }
        }
        writeln!(self.note, "{}", home.write())?;
        let mut all = String::new();
        if window.pinned {
            all += &action("window.pin", address, "action=\"off\",");
        }
        if window.fullscreen != (0, 0) {
            all += &action("window.fullscreen_state", address, NORMAL);
        }
        let there = format!("monitor={},follow=false,", lua(&self.name));
        all += &action("window.move", address, &there);
        all += &action("window.fullscreen_state", address, WHOLE);
        windows::run(&all)
    }

    /// Another window takes the place of one that closed.
    pub fn fill(&self, address: &str) -> Result<()> {
        windows::run(&action("window.fullscreen_state", address, WHOLE))
    }

    /// Whether this window is here.
    pub fn shows(&self, window: &Window) -> bool {
        window.screen == self.screen
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Puts everything back and goes away.
    pub fn strike(&mut self) {
        if std::mem::replace(&mut self.over, true) {
            return;
        }
        let Ok(_alone) = service::folder().and_then(|folder| alone(&folder)) else {
            return;
        };
        let _ = self.note.rewind();
        let mut notes = String::new();
        let _ = self.note.read_to_string(&mut notes);
        remove(&self.name, &notes);
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.strike();
    }
}

fn read(notes: &str) -> (Before, Vec<Home>) {
    let mut lines = notes.lines();
    let before = lines.next().and_then(Before::read);
    (
        before.unwrap_or_default(),
        lines.filter_map(Home::read).collect(),
    )
}

fn point(place: Option<(i64, i64)>) {
    if let Some((x, y)) = place {
        let lua = format!("hl.dispatch(hl.dsp.cursor.move({{x={x},y={y}}}))");
        let _ = windows::run(&lua);
    }
}

/// Whether this place is on the screen.
fn covers(screen: &Value, (x, y): (i64, i64)) -> bool {
    let is = |name: &str| screen[name].as_f64().unwrap_or_default();
    let within = |at: i64, begin: &str, length: &str| {
        (0. ..is(length) / is("scale").max(0.1)).contains(&(at as f64 - is(begin)))
    };
    within(x, "x", "width") && within(y, "y", "height")
}

/// Everything goes back to where it was. Windows that opened here meanwhile follow
/// the one that they belong to.
fn remove(name: &str, notes: &str) {
    let (before, homes) = read(notes);
    let screens = screens();
    let named = screens.iter().find(|s| s["name"].as_str() == Some(name));
    let Some((screen, id)) = named.and_then(|s| Some((s, s["id"].as_i64()?))) else {
        return;
    };
    let windows = windows::all().unwrap_or_default();
    let here = || windows.iter().filter(|window| window.screen == id);
    // Whoever sits here may use something else in the meantime.
    let (focus, place) = (active(), pointer());
    let borrowed = place.is_none_or(|place| covers(screen, place));
    let away = match &focus {
        Some(focus) => here().any(|window| window.address == *focus),
        None => borrowed,
    };
    for window in here() {
        let home = homes.iter().find(|home| home.address == window.address);
        let lua = match (home, homes.first()) {
            (Some(home), _) => home.restore(),
            (None, Some(first)) => first.bring(&window.address),
            (None, None) => continue,
        };
        let _ = windows::run(&lua);
    }
    let _ = hyprland::request(&format!("/output remove {name}"));
    if let Some(focus) = if away { before.focus } else { focus } {
        let _ = windows::focus(&focus);
    }
    point(if borrowed { before.pointer } else { place });
}

/// Removes what others left behind when they ended all of a sudden.
fn clear(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| name.starts_with(NAME)) else {
            continue;
        };
        let Ok(mut note) = File::open(entry.path()) else {
            continue;
        };
        if note.try_lock().is_ok() {
            let mut notes = String::new();
            let _ = note.read_to_string(&mut notes);
            remove(name, &notes);
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The same for someone who needs no stage.
pub fn clean() -> Result<()> {
    let folder = service::folder()?;
    let _alone = alone(&folder)?;
    clear(&folder);
    Ok(())
}

/// Waits for the end of the process that has this stage. Even if that was killed,
/// nobody has to look for a window on a screen that they can't see.
pub fn after(name: &str) -> Result<()> {
    if let Ok(note) = File::open(service::folder()?.join(name)) {
        note.lock()?;
        drop(note);
        clean()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn home() -> Home {
        Home {
            address: "0x1".into(),
            workspace: "name:it's \"mine\"".into(),
            screen: "eDP-1".into(),
            floating: true,
            pinned: false,
            fullscreen: (0, 0),
            at: (-5, 60),
            size: (300, 200),
        }
    }

    #[test]
    fn a_note_brings_back_a_window() {
        let home = home();
        let before = Before {
            focus: Some("0x2".into()),
            pointer: Some((-7, 8)),
            place: ("3".into(), "DP-2".into()),
        };
        let notes = format!("{}\n{}\n[\"0x1\"\n", before.write(), home.write());
        assert_eq!(read(&notes), (before, vec![home.clone()]));
        let nothing = Before {
            focus: None,
            pointer: None,
            place: Default::default(),
        };
        assert_eq!(read(&nothing.write()), (nothing, vec![]));
        assert_eq!(read(""), Default::default());
        let lua = home.restore();
        for part in [
            "workspace=\"name:it's \\\"mine\\\"\",follow=false,window=\"address:0x1\"",
            "hl.get_monitor(\"eDP-1\")",
            "x=300,y=200,relative=false",
            "x=-5,y=60,relative=false",
        ] {
            assert!(lua.contains(part), "{part} in {lua}");
        }
        assert!(!lua.contains("window.pin"));
        let tiled = Home {
            screen: String::new(),
            floating: false,
            pinned: true,
            fullscreen: (1, 2),
            ..home
        };
        let lua = tiled.restore();
        assert!(!lua.contains("window.resize") && lua.contains("window.pin"));
        assert!(!lua.contains("get_monitor") && lua.contains("internal=1,client=2"));
    }

    #[test]
    fn knows_the_screen_of_a_window() {
        let window = Window {
            screen: 3,
            workspace: "4".into(),
            ..Window::default()
        };
        let screens = [
            json!({"id": 0, "name": "eDP-1"}),
            json!({"id": 3, "name": "DP-2"}),
        ];
        assert_eq!(Home::of(&window, &screens).screen, "DP-2");
        assert_eq!(Home::of(&window, &screens[..1]).screen, "");
    }

    #[test]
    fn another_viewer_was_first() {
        let folder = tempfile::tempdir().unwrap();
        let before = Before {
            focus: Some("0x2".into()),
            pointer: Some((-7, 8)),
            place: ("3".into(), "DP-2".into()),
        };
        let note = format!("{}\n{}\n", before.write(), home().write());
        fs::write(folder.path().join("omaportal-1"), note).unwrap();
        let screens = [
            json!({"name": "DP-2", "focused": false}),
            json!({"name": "omaportal-1", "focused": true}),
        ];
        assert_eq!(Before::now(&screens, folder.path()), before);
    }

    #[test]
    fn a_place_on_a_screen() {
        let screen = json!({"x": -5000, "y": -10_000, "width": 1872, "height": 1312,
                            "scale": 2.0});
        for (place, is) in [
            ((-5000, -10_000), true),
            ((-4065, -9345), true),
            ((-4064, -9345), false),
            ((-4065, -9344), false),
            ((-5001, -9345), false),
            ((0, 0), false),
        ] {
            assert_eq!(covers(&screen, place), is, "{place:?}");
        }
    }

    #[test]
    fn what_is_in_front() {
        let screen = |name: &str, focused: bool, workspace: i64| {
            json!({"name": name, "focused": focused,
                   "activeWorkspace": {"id": workspace, "name": workspace.to_string()}})
        };
        let is = |screens: &[Value]| front(screens);
        let of = |workspace: &str, screen: &str| (workspace.to_owned(), screen.to_owned());
        let (first, second) = (screen("eDP-1", false, 3), screen("DP-2", true, 12));
        assert_eq!(is(&[first.clone(), second]), of("12", "DP-2"));
        // Someone uses another mirror.
        let other = screen("omaportal-1", true, 21);
        assert_eq!(is(&[other.clone(), first]), of("3", "eDP-1"));
        assert_eq!(is(&[other]), of("1", ""));
    }

    #[test]
    fn text_in_lua() {
        assert_eq!(lua("a\\b\"\n書"), "\"a\\\\b\\\"\\010書\"");
    }

    #[test]
    fn a_workspace_out_of_the_way() {
        let lua = rules("omaportal-12", Size(2400, 1600), (-5000, -10000));
        for part in [
            "workspace=\"9012\",monitor=\"omaportal-12\"",
            "mode=\"2400x1600@60\",position=\"-5000x-10000\",scale=2",
            "match={workspace=\"m[omaportal-12]\",float=false}",
        ] {
            assert!(lua.contains(part), "{part} in {lua}");
        }
    }

    #[test]
    fn screens_keep_their_distance() {
        let screen = |x: i64, y: i64| json!({"x": x, "y": y});
        let mut screens = vec![screen(0, 0), screen(-1920, 0)];
        let mut places = vec![];
        for _ in 0..PLACES * PLACES {
            let (x, y) = free(&screens);
            // X11 counts with 16 bits.
            assert!((-32_768..=-FAR).contains(&x) && (-32_768..=-FAR).contains(&y));
            assert!(!places.contains(&(x, y)));
            screens.push(screen(x, y));
            places.push((x, y));
        }
    }
}
