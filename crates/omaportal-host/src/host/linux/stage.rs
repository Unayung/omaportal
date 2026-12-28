//! A screen that only the viewer sees. Every mirror has its own, in the size of the
//! viewer's window. Whoever sits at this computer keeps their own screens as they
//! are, apart from the window that is away. For a whole desktop, there is one more
//! screen next to theirs, or only a note about the one that they have.
use super::{
    super::service,
    capture::GONE,
    desktop, rate,
    screens::{self, Screen},
    windows::{self, Window, action},
};
use crate::protocol::{Scale, Size};
use anyhow::{Context, Result};
use omaportal_session::hyprland;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const NAME: &str = "omaportal-";
/// How the screen of a laptop is called. While the lid is closed, hyprmoncfg turns it off
/// for any other one, and all windows of whoever sits here would come to ours. So ours
/// counts as a part of the laptop, too, unless there is a display next to it. Then
/// hyprmoncfg would turn off both.
const INSIDE: &str = "eDP-";
/// One more screen for the desktop has the same name every time. Omarchy brings its
/// workspaces back to it.
const DESKTOP: &str = "omaportal-desktop";
/// For a session with a screen that was there before.
const GUEST: &str = "omaportal-guest";
/// A screen may have this many pixels less than the viewer asked for.
const ROUNDING: i32 = 32;
/// Screens may not touch each other, or the pointer could wander from one to the
/// next. Hyprland puts new ones of the user's at zero and above.
const FAR: i64 = 5000;
const PLACES: i64 = 6;
/// Until a screen has its new size, or doesn't get it.
const RESIZING: Duration = Duration::from_millis(200);
/// Until a screen that was off is on.
const TURNING_ON: Duration = Duration::from_millis(500);
/// Until Hyprland knows that a program has ended.
const NOTICED: Duration = Duration::from_millis(200);

pub struct Stage {
    pub name: String,
    /// What Hyprland calls it in its lists.
    screen: i64,
    /// What the viewer asked for.
    asked: (Size, Scale),
    /// What it is now. Some dialogs need more.
    now: (Size, Scale),
    place: Place,
    /// The address of the window that fills it.
    window: String,
    /// Where that is. None if the viewer sees every workspace.
    workspace: Option<String>,
    /// What a window here has covered.
    bars: Vec<String>,
    before: Before,
    /// Says what to put back, should this process not be able to. The lock ends
    /// with the process.
    note: File,
    path: PathBuf,
    over: bool,
}

/// The fewest pixels that are whole points at this scale. H.264 wants two at least.
fn step(Scale(scale): Scale) -> i32 {
    let common = (1..=120).rev().find(|n| scale % n == 0 && 120 % n == 0);
    let pixels = scale / common.unwrap_or(1);
    pixels * (1 + pixels % 2)
}

/// The screen that comes closest to this one. H.264 and decoders have their limits, and
/// without whole points Hyprland would choose another scale. There are about as many
/// points in any case, so that everything has the size that it should have.
fn possible((Size(w, h), scale): (Size, Scale)) -> (Size, Scale) {
    let size = rate::possible(w, h);
    let Scale(ideal) = scale.resized(w, size.0);
    let near = (0..ideal).flat_map(|away| [ideal - away, ideal + away].map(Scale));
    let mut near = near.filter(|scale| step(*scale) <= ROUNDING);
    let scale = near.next().unwrap_or(Scale::TWO);
    let whole = |pixels: i32| pixels / step(scale) * step(scale);
    (Size(whole(size.0), whole(size.1)), scale)
}

/// A screen that has room for these dialogs. It keeps the proportions that the viewer
/// asked for. So the picture still fills the window over there, only smaller.
fn room(asked: (Size, Scale), dialogs: &[Window]) -> (Size, Scale) {
    let (Size(w, h), scale) = asked;
    let part = |points: i64, pixels: i32| points as f64 * scale.pixels() / f64::from(pixels);
    let needs = |dialog: &Window| part(dialog.size.0, w).max(part(dialog.size.1, h));
    let most = dialogs.iter().map(needs).fold(1., f64::max);
    if most == 1. {
        return possible(asked);
    }
    // Not a pixel less.
    let grown = |pixels: i32| (f64::from(pixels) * most).ceil() as i32 + step(scale) - 1;
    possible((Size(grown(w), grown(h)), scale))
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
    fn now(screens: &[Screen], folder: &Path) -> Self {
        // Another viewer is at it. That one knows how it was before.
        let other = |s: &&Screen| s.focused && !own(s);
        for screen in screens.iter().filter(other) {
            let notes = fs::read_to_string(folder.join(&screen.name));
            if let Some(before) = notes.ok().and_then(|n| Self::read(n.lines().next()?)) {
                return before;
            }
        }
        Self {
            focus: active(),
            pointer: pointer(),
            place: front(screens).map_or_else(
                || ("1".into(), String::new()),
                |s| (s.workspace.clone().unwrap_or("1".into()), s.name.clone()),
            ),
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
    fn of(window: &Window, screens: &[Screen]) -> Self {
        let screen = screens.iter().find(|s| s.id == window.screen);
        Self {
            address: window.address.clone(),
            workspace: window.workspace.clone(),
            screen: screen.map_or(String::new(), |s| s.name.clone()),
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
    /// Lua that brings a window to this place.
    fn bring(&self, address: &str) -> String {
        bring(address, &self.workspace, &self.screen)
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

/// Where bars are, by the number of the layer. What is above that covers every window.
const TOP: &str = "2";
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

/// What makes this screen different from others of ours. None if it isn't ours.
fn ours(name: &str) -> Option<&str> {
    let name = name.strip_prefix(INSIDE).unwrap_or(name);
    name.strip_prefix(NAME)
}

/// The number of a stage for a single window. None for all other screens.
fn number(name: &str) -> Option<&str> {
    ours(name).filter(|number| number.parse::<u32>().is_ok())
}

/// Whether this one is built into a laptop. Everybody tells by the connector.
fn inside(name: &str) -> bool {
    let connectors = [INSIDE, "LVDS-", "DSI-"];
    connectors.iter().any(|c| name.starts_with(c))
}

/// Whether a screen of ours has to count as a part of a laptop, next to these. Some of
/// them may be off.
fn within(known: &[(String, bool)]) -> bool {
    let mut own = known.iter().filter(|(name, _)| ours(name).is_none());
    let laptop = own.clone().any(|(name, _)| inside(name));
    laptop && own.all(|(name, on)| inside(name) || !on)
}

/// Whether this is a laptop that shows nothing.
pub fn dark(known: &[(String, bool)]) -> bool {
    let shows = |(name, on): &(String, bool)| *on && ours(name).is_none();
    within(known) && !known.iter().any(shows)
}

/// The workspace of a stage needs a number, or Omarchy can't cope with it. A large one is
/// out of the way, but Omarchy may still choose another.
fn workspace(name: &str) -> Option<String> {
    Some(format!("9{:0>3}", number(name)?))
}

/// The workspaces on this screen that came from another one. Special ones only visit.
fn strangers<'a>(screen: i64, ours: Option<&str>, all: &'a [Window]) -> BTreeSet<&'a str> {
    let here = all.iter().filter(|w| w.screen == screen);
    let others = here.map(|w| w.workspace.as_str());
    others
        .filter(|name| ours.is_some_and(|ours| ours != *name) && !name.starts_with("special"))
        .collect()
}

/// Lua that moves a workspace to a screen.
fn send(workspace: &str, screen: &str) -> String {
    let (workspace, screen) = (lua(workspace), lua(screen));
    format!("hl.dispatch(hl.dsp.workspace.move({{workspace={workspace},monitor={screen}}})) ")
}

/// Lua that brings a window to this workspace. Hyprland only keeps those with a window,
/// and a new one may be on any screen. Without a name, it stays there.
fn bring(address: &str, workspace: &str, screen: &str) -> String {
    let there = format!("workspace={},follow=false,", lua(workspace));
    let all = action("window.move", address, &there);
    if screen.is_empty() {
        return all;
    }
    all + &format!(
        "do local w,m=hl.get_workspace({}),hl.get_monitor({}) \
         if w and m and w.monitor and w.monitor.name~=m.name then {}end end ",
        lua(workspace),
        lua(screen),
        send(workspace, screen)
    )
}

/// Where the picture for the viewer comes from.
enum Place {
    /// A screen of its own, where the pointer of whoever sits here never gets.
    Far(i64, i64),
    /// One behind all others. They would move if this had to be at a certain place.
    Beside,
    /// One that was there before.
    Of(String),
}

/// Some apps don't want to be in pictures of the screen, but whoever controls it has
/// to see them.
fn visible(name: &str, screen: &str, yes: bool) -> String {
    let (rule, here) = (
        lua(&format!("{name}-visible")),
        lua(&format!("m[{screen}]")),
    );
    format!(
        "hl.window_rule({{name={rule},match={{workspace={here}}},\
         no_screen_share=false,enabled={yes}}})"
    )
}

/// Everything about this screen that Hyprland has to know before it is there, and
/// again whenever it reads its configuration.
///
/// New windows open behind the first, so that they get a mirror of their own. Dialogs
/// stay in front.
fn rules(name: &str, (Size(w, h), scale): (Size, Scale), place: &Place) -> String {
    let position = match place {
        Place::Far(x, y) => format!("{x}x{y}"),
        Place::Beside => "auto-right".into(),
        Place::Of(screen) => return visible(name, screen, true),
    };
    let scale = scale.pixels();
    let screen = format!(
        "hl.monitor({{output=\"{name}\",mode=\"{w}x{h}@60\",position=\"{position}\",\
         scale={scale},cm=\"srgb\",disabled=false}}) {}",
        visible(name, name, true)
    );
    let Some(workspace) = workspace(name) else {
        return screen;
    };
    let here = format!("workspace=\"m[{name}]\"");
    format!(
        "hl.workspace_rule({{workspace=\"{workspace}\",monitor=\"{name}\",default=true}}) \
         {screen} \
         hl.window_rule({{name=\"{name}\",match={{{here}}},\
         no_anim=true,idle_inhibit=\"always\",sync_fullscreen=false}}) \
         hl.window_rule({{name=\"{name}-behind\",match={{{here},float=false}},\
         no_initial_focus=true}})"
    )
}

/// The first place that no other screen has.
fn free(screens: &[Screen]) -> Place {
    let taken = |(x, y): (i64, i64)| {
        let near = |s: &Screen| (s.at.0 - x).abs() < FAR && (s.at.1 - y).abs() < FAR;
        screens.iter().any(near)
    };
    let place = |i: i64| (-FAR * (i % PLACES + 1), -FAR * (i / PLACES + 1));
    let mut all = (0..PLACES * PLACES).map(place);
    let (x, y) = all.find(|place| !taken(*place)).unwrap_or(place(0));
    Place::Far(x, y)
}

/// Holds up others that begin or end at the same moment.
fn alone(folder: &Path) -> Result<File> {
    let gate = File::create(folder.join("stages"))?;
    gate.lock()?;
    Ok(gate)
}

/// Whether this one belongs to whoever sits here.
pub fn own(screen: &Screen) -> bool {
    ours(&screen.name).is_none()
}

/// The screen that whoever sits here looks at.
pub fn front(screens: &[Screen]) -> Option<&Screen> {
    let mut all = screens.iter().filter(|s| own(s));
    let first = all.clone().next();
    all.find(|s| s.focused).or(first)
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
    /// For a single window.
    pub fn raise(size: Size) -> Result<Self> {
        Self::new(size, |i| format!("{NAME}{i}"), free)
    }

    /// One more screen for the desktop.
    pub fn add(size: Size) -> Result<Self> {
        let name = |i| match i {
            1 => DESKTOP.into(),
            _ => format!("{DESKTOP}-{i}"),
        };
        Self::new(size, name, |_| Place::Beside)
    }

    /// The viewer uses a screen that was there before.
    pub fn share(screen: &Screen) -> Result<Self> {
        let place = |_: &[Screen]| Place::Of(screen.name.clone());
        Self::new(Size(0, 0), |i| format!("{GUEST}-{i}"), place)
    }

    fn new(
        size: Size,
        name: impl Fn(u32) -> String,
        place: impl Fn(&[Screen]) -> Place,
    ) -> Result<Self> {
        let folder = service::folder()?;
        screens::settle();
        let _alone = alone(&folder)?;
        clear(&folder);
        let others = screens::all();
        let before = Before::now(&others, &folder);
        let place = place(&others);
        let known = |name: &str| others.iter().any(|s| s.name == name);
        let free = |name: &str| !known(name) && !folder.join(name).exists();
        let mut name = (1..)
            .map(name)
            .find(|name| free(name) && free(&format!("{INSIDE}{name}")))
            .context("Too many mirrors")?;
        if !matches!(place, Place::Of(_)) && within(&screens::known()) {
            name.insert_str(0, INSIDE);
        }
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
            workspace: workspace(&name),
            window: String::new(),
            name,
            screen: -1,
            asked: (size, Scale::TWO),
            now: (size, Scale::TWO),
            place,
            bars: vec![],
            before,
            note,
            path,
            over: false,
        };
        stage.rule()?;
        if let Place::Of(_) = stage.place {
            return Ok(stage);
        }
        hyprland::request(&format!("/output create headless {}", stage.name));
        let there = stage.screen();
        stage.screen = there.context("Hyprland can't make another screen")?.id;
        // Omarchy looks at every new screen, and leaves the pointer elsewhere.
        point(stage.before.pointer);
        Ok(stage)
    }

    /// How it is now.
    pub fn screen(&self) -> Option<Screen> {
        screens::all().into_iter().find(|s| s.name == self.name)
    }

    /// Whether it still has the right name. That can't change, so there has to be another
    /// one when a display comes or goes.
    pub fn fits(&self) -> bool {
        let known = screens::known();
        let any = matches!(self.place, Place::Of(_)) || known.is_empty();
        any || inside(&self.name) == within(&known)
    }

    /// Tells Hyprland about it. After a new configuration, it has forgotten.
    pub fn rule(&self) -> Result<()> {
        windows::run(&rules(&self.name, self.now, &self.place))
    }

    /// The viewer goes on with another screen that was there before.
    pub fn turn(&mut self, screen: &Screen) -> Result<()> {
        self.place = Place::Of(screen.name.clone());
        self.rule()
    }

    pub fn resize(&mut self, size: Size, scale: Scale) -> Result<()> {
        self.asked = (size, scale);
        self.settle(None)
    }

    /// Makes room for all dialogs, and puts this one in the middle.
    fn settle(&mut self, new: Option<&Window>) -> Result<()> {
        let all = windows::all()?;
        let mut dialogs = all.clone();
        dialogs.retain(|w| w.floating && w.fullscreen.0 == 0 && self.shows(w, &all));
        let wanted = match self.place {
            Place::Far(..) => room(self.asked, &dialogs),
            _ => possible(self.asked),
        };
        if wanted == self.now {
            dialogs.retain(|w| new.is_some_and(|new| new.address == w.address));
        } else {
            self.now = wanted;
            self.rule()?;
        }
        if dialogs.is_empty() {
            return Ok(());
        }
        // They stay where they are, and that may be nowhere now.
        let begin = Instant::now();
        let (size, scale) = wanted;
        let other =
            |s: Screen| s.pixels != (size.0.into(), size.1.into()) || Scale::new(s.scale) != scale;
        while self.screen().is_some_and(other) && begin.elapsed() < RESIZING {
            thread::sleep(Duration::from_millis(4));
        }
        let center = |dialog: &Window| action("window.center", &dialog.address, "");
        windows::run(&dialogs.iter().map(center).collect::<String>())
    }

    /// A window has closed. If it was a dialog, nothing needs its room any more.
    pub fn less(&mut self) -> Result<()> {
        if self.now == possible(self.asked) {
            return Ok(());
        }
        self.settle(None)
    }

    /// Brings a window and its dialogs here, and lets it fill the screen.
    pub fn take(&mut self, address: &str) -> Result<()> {
        // Hyprland may have read its configuration while an app took its time.
        self.rule()?;
        // It is somewhere else if this has just cleared away another stage.
        let windows = windows::all()?;
        let window = windows.iter().find(|w| w.address == address);
        let window = window.context(GONE)?;
        self.remember(window)?;
        let mut all = String::new();
        if window.pinned {
            all += &action("window.pin", address, "action=\"off\",");
        }
        if window.fullscreen != (0, 0) {
            all += &action("window.fullscreen_state", address, NORMAL);
        }
        self.window = address.to_owned();
        all += &self.fetch(address);
        all += &self.present();
        all += &action("window.fullscreen_state", address, WHOLE);
        for other in windows.iter().filter(|w| *w != window) {
            let dialog = windows::parent(other, &windows) == Some(window);
            // An app may have opened more than one here.
            if dialog || self.has(other) && other.pid == window.pid {
                self.remember(other)?;
                all += &self.fetch(&other.address);
            }
            if dialog {
                all += &action("window.center", &other.address, "");
            }
        }
        windows::run(&all)?;
        self.settle(None)
    }

    /// Notes where a window was.
    fn remember(&mut self, window: &Window) -> Result<()> {
        let mut home = Home::of(window, &screens::all());
        // Another mirror may have it, such as the one before a connection broke.
        // Only that one knows where it was. If it opened there or here, it never
        // was anywhere else.
        if number(&home.screen).is_some() {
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
        Ok(())
    }

    /// Lua that brings a window here.
    fn fetch(&self, address: &str) -> String {
        let workspace = self.workspace.as_deref().unwrap_or_default();
        bring(address, workspace, &self.name)
    }

    /// Lua that has the workspace of the window in front, wherever the focus is.
    fn present(&self) -> String {
        let (name, workspace) = (lua(&self.name), self.workspace.as_deref().map(lua));
        workspace.map_or(String::new(), |workspace| {
            format!("hl.get_monitor({name}):set_workspace({workspace}) ")
        })
    }

    /// When the last screen of whoever sits here goes away, everything that was on it comes
    /// to this one, and maybe to its front. The viewer still only sees the window that it
    /// asked for. As soon as there is another screen, and `calm`, the rest goes there.
    pub fn hold(&mut self, calm: bool) -> Result<()> {
        let screens = screens::all();
        let all = windows::all()?;
        let Some(here) = screens.iter().find(|s| s.name == self.name) else {
            return Ok(());
        };
        if let Some(window) = all.iter().find(|w| self.filled_by(w)) {
            self.workspace = Some(window.workspace.clone());
        }
        let mut lua = String::new();
        if here.workspace != self.workspace {
            lua += &self.present();
        }
        if let Some(front) = front(&screens).filter(|_| calm) {
            for workspace in strangers(here.id, self.workspace.as_deref(), &all) {
                lua += &send(workspace, &front.name);
            }
        }
        if lua.is_empty() {
            return Ok(());
        }
        windows::run(&lua)
    }

    fn filled_by(&self, window: &Window) -> bool {
        window.address == self.window && self.has(window)
    }

    /// A dialog has just opened, here or somewhere else.
    pub fn join(&mut self, dialog: &Window, all: &[Window]) -> Result<()> {
        if !self.shows(dialog, all) {
            windows::run(&self.fetch(&dialog.address))?;
        } else if room(self.now, std::slice::from_ref(dialog)) == self.now {
            // The app may have a reason for its place.
            return Ok(());
        }
        self.settle(Some(dialog))
    }

    /// Another window takes the place of one that closed.
    pub fn follow(&mut self, next: &Window) -> Result<()> {
        self.remember(next)?;
        self.window = next.address.clone();
        self.fill()
    }

    /// The window has the whole screen again.
    pub fn fill(&self) -> Result<()> {
        windows::run(&action("window.fullscreen_state", &self.window, WHOLE))
    }

    /// Hyprland makes it smaller when somebody drags it by a title bar of its own.
    pub fn refill(&self) -> Result<()> {
        let less = |w: &Window| self.filled_by(w) && w.fullscreen.0 != 2;
        if windows::all()?.iter().any(less) {
            self.fill()?;
        }
        Ok(())
    }

    /// Every screen gets a bar, but often a moment after its window. Then it stays in
    /// front, until the window fills the screen once more.
    pub fn cover(&mut self) -> Result<()> {
        let layers = hyprland::ask("j/layers").context("Hyprland doesn't answer")?;
        let all = layers[&self.name]["levels"][TOP].as_array();
        let bars = all
            .into_iter()
            .flatten()
            .map(|bar| bar["address"].to_string());
        let bars: Vec<_> = bars.collect();
        let known = bars.iter().all(|bar| self.bars.contains(bar));
        self.bars = bars;
        if known {
            return Ok(());
        }
        let less = action("window.fullscreen_state", &self.window, NORMAL);
        windows::run(&(less + &action("window.fullscreen_state", &self.window, WHOLE)))
    }

    /// Whether this window is on this screen.
    pub fn has(&self, window: &Window) -> bool {
        window.screen == self.screen
    }

    /// Whether somebody took this window away. In the end, this gives it back by itself.
    pub fn lost(&self, window: &Window) -> bool {
        !self.over && !self.has(window)
    }

    /// Whether the viewer sees this one of all windows.
    pub fn shows(&self, window: &Window, all: &[Window]) -> bool {
        // Its workspace may have got another number since the last look.
        let now = all.iter().find(|w| self.filled_by(w));
        let workspace = now.map(|w| &w.workspace).or(self.workspace.as_ref());
        self.has(window) && workspace.is_none_or(|here| window.workspace == *here)
    }

    /// In pixels, and in points.
    pub fn size(&self) -> (Size, Size) {
        let (size, scale) = self.now;
        let points = |pixels: i32| (f64::from(pixels) / scale.pixels()).round() as i32;
        (size, Size(points(size.0), points(size.1)))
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

/// The windows that a stage has to give back, and where each of them was. The others there
/// belong to whoever sits here, and Hyprland moves them with their workspaces.
fn guests<'a>(
    stage: Option<&Screen>,
    screens: &[Screen],
    windows: &'a [Window],
    homes: &'a [Home],
) -> Vec<(&'a Window, Option<&'a Home>)> {
    let home = |window: &Window| homes.iter().find(|home| home.address == window.address);
    let here = |window: &Window| match stage {
        Some(stage) => stage.id == window.screen,
        // Something has turned it off, and Hyprland had to put them somewhere.
        None => {
            let now = screens.iter().find(|s| s.id == window.screen);
            now.is_none_or(own) && home(window).is_some()
        }
    };
    let here = windows.iter().filter(|w| here(w)).map(|w| (w, home(w)));
    let known = here.clone().filter(|(_, home)| home.is_some());
    let places: BTreeSet<_> = known.map(|(w, _)| &w.workspace).collect();
    here.filter(|(w, _)| places.contains(&w.workspace))
        .collect()
}

/// Everything goes back to where it was. Windows that opened here meanwhile follow
/// the one that they belong to. If there is none, they stay together, and Hyprland
/// finds another place for them.
fn remove(name: &str, notes: &str) {
    let _ = windows::run(&visible(name, name, false));
    if name.starts_with(GUEST) {
        return;
    }
    let (before, homes) = read(notes);
    let screens = screens::all();
    let windows = windows::all().unwrap_or_default();
    let screen = screens.iter().find(|s| s.name == name);
    let here = |window: &Window| screen.is_some_and(|s| s.id == window.screen);
    // Whoever sits here may use something else in the meantime.
    let (focus, place) = (active(), pointer());
    let borrowed = place.is_none_or(|place| screen.is_some_and(|s| s.covers(place)));
    let away = match &focus {
        Some(focus) => windows.iter().any(|w| w.address == *focus && here(w)),
        None => borrowed,
    };
    for (window, home) in guests(screen, &screens, &windows, &homes) {
        let lua = match (home, homes.first()) {
            (Some(home), _) => home.restore(),
            (None, Some(first)) => first.bring(&window.address),
            (None, None) => continue,
        };
        let _ = windows::run(&lua);
    }
    let gone = || {
        let answer = hyprland::request(&format!("/output remove {name}"));
        answer.is_some_and(|answer| answer.trim_ascii() == b"ok")
    };
    let off = screens::known().contains(&(name.to_owned(), false));
    if off {
        // Hyprland only removes those that are on. This one would come back some day.
        let (size, place) = (Size(800, 600), Place::Far(-FAR, -FAR));
        let _ = windows::run(&rules(name, (size, Scale::TWO), &place));
    }
    let begin = Instant::now();
    while !gone() && off && begin.elapsed() < TURNING_ON {
        thread::sleep(Duration::from_millis(10));
    }
    if let Some(focus) = if away { before.focus } else { focus } {
        let _ = windows::focus(&focus);
    }
    point(if borrowed { before.pointer } else { place });
}

/// Removes what others left behind when they ended all of a sudden.
fn clear(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| ours(name).is_some()) else {
            continue;
        };
        let Ok(mut note) = File::open(entry.path()) else {
            continue;
        };
        if note.try_lock().is_ok() {
            let mut notes = String::new();
            let _ = note.read_to_string(&mut notes);
            // It may still have filmed this screen just now.
            thread::sleep(NOTICED);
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

    fn screen(name: &str) -> Screen {
        Screen {
            name: name.into(),
            scale: 1.,
            ..Screen::default()
        }
    }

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
            "hl.dsp.workspace.move({workspace=\"name:it's \\\"mine\\\"\",monitor=\"eDP-1\"})",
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
    fn dialogs_have_room() {
        let dialog = |w, h| Window {
            size: (w, h),
            ..Window::default()
        };
        let two = |w, h| (Size(w, h), Scale::TWO);
        let asked = two(1200, 800);
        assert_eq!(room(asked, &[]), asked);
        assert_eq!(room(asked, &[dialog(600, 400), dialog(300, 90)]), asked);
        // One is too wide, and the other one too high.
        assert_eq!(room(asked, &[dialog(900, 90)]), two(1800, 1200));
        let both = [dialog(900, 90), dialog(300, 800)];
        assert_eq!(room(asked, &both), two(2400, 1600));
        assert_eq!(room(two(1238, 758), &[dialog(875, 600)]), two(1960, 1200));
        // With another scale, too. It doesn't grow again after that.
        let asked = (Size(1000, 500), Scale(150));
        let grown = room(asked, &[dialog(875, 300)]);
        assert_eq!(grown, (Size(1100, 550), Scale(150)));
        assert_eq!(room(grown, &[dialog(875, 300)]), grown);
        // A decoder has its limits.
        let (Size(w, h), scale) = room(two(4000, 600), &[dialog(900, 900)]);
        assert!(w <= 4096 && h > 600 && scale.0 < 240);
    }

    #[test]
    fn screens_have_whole_points() {
        for (size, scale, wanted) in [
            (Size(1250, 875), 150, (Size(1250, 870), 150)),
            (Size(1919, 1079), 120, (Size(1918, 1078), 120)),
            (Size(1601, 901), 160, (Size(1600, 900), 160)),
            (Size(2000, 1000), 225, (Size(1980, 990), 225)),
            // Hyprland would have to throw away too much.
            (Size(1600, 900), 204, (Size(1600, 900), 200)),
            // As many points in fewer pixels.
            (Size(5120, 2880), 240, (Size(4096, 2304), 192)),
        ] {
            let (size, Scale(scale)) = possible((size, Scale(scale)));
            assert_eq!((size, scale), wanted);
            assert_eq!(possible((size, Scale(scale))), (size, Scale(scale)));
        }
        for scale in 30..=1200 {
            let (Size(w, h), scale) = possible((Size(1501, 903), Scale(scale)));
            let whole = |pixels: i32| pixels % 2 == 0 && pixels * 120 % scale.0 == 0;
            assert!(whole(w) && whole(h), "{w}x{h} at {scale:?}");
            assert!(w > 1501 - 34 && h > 903 - 34, "{w}x{h} at {scale:?}");
        }
    }

    #[test]
    fn knows_the_screen_of_a_window() {
        let window = Window {
            screen: 3,
            workspace: "4".into(),
            ..Window::default()
        };
        let screens = [(0, "eDP-1"), (3, "DP-2")].map(|(id, name)| Screen { id, ..screen(name) });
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
        let focused = Screen {
            focused: true,
            ..screen("omaportal-1")
        };
        let screens = [screen("DP-2"), focused];
        assert_eq!(Before::now(&screens, folder.path()), before);
    }

    #[test]
    fn what_is_in_front() {
        let is = |screens: &[Screen]| front(screens).map(|s| s.name.clone());
        let focused = |name: &str| Screen {
            focused: true,
            ..screen(name)
        };
        let first = screen("eDP-1");
        assert_eq!(is(&[first.clone(), focused("DP-2")]).unwrap(), "DP-2");
        // Someone uses another mirror.
        let others = [focused("omaportal-1"), screen("omaportal-desktop"), first];
        assert_eq!(is(&others).unwrap(), "eDP-1");
        assert_eq!(is(&others[..2]), None);
    }

    #[test]
    fn text_in_lua() {
        assert_eq!(lua("a\\b\"\n書"), "\"a\\\\b\\\"\\010書\"");
    }

    #[test]
    fn a_workspace_out_of_the_way() {
        let place = Place::Far(-5000, -10_000);
        let lua = rules("omaportal-12", (Size(2400, 1600), Scale(150)), &place);
        for part in [
            "workspace=\"9012\",monitor=\"omaportal-12\"",
            "mode=\"2400x1600@60\",position=\"-5000x-10000\",scale=1.25,cm=\"srgb\",disabled=false}",
            "match={workspace=\"m[omaportal-12]\",float=false}",
            "match={workspace=\"m[omaportal-12]\"},no_screen_share=false,enabled=true",
        ] {
            assert!(lua.contains(part), "{part} in {lua}");
        }
    }

    #[test]
    fn screens_for_a_desktop() {
        let lua = rules(DESKTOP, (Size(2400, 1600), Scale::TWO), &Place::Beside);
        assert!(lua.contains("mode=\"2400x1600@60\",position=\"auto-right\",scale=2"));
        assert!(!lua.contains("workspace_rule") && !lua.contains("no_anim"));
        // This one belongs to someone else.
        let none = (Size(0, 0), Scale::TWO);
        let lua = rules("omaportal-guest-1", none, &Place::Of("eDP-1".into()));
        assert_eq!(
            lua,
            "hl.window_rule({name=\"omaportal-guest-1-visible\",match={workspace=\"m[eDP-1]\"},\
             no_screen_share=false,enabled=true})"
        );
        assert_eq!(number("omaportal-12"), Some("12"));
        assert_eq!(workspace("eDP-omaportal-3").as_deref(), Some("9003"));
        for name in ["omaportal-", DESKTOP, "omaportal-guest-1", "DP-1", "eDP-1"] {
            assert_eq!(number(name), None);
            assert_eq!(workspace(name), None);
        }
    }

    #[test]
    fn whose_a_screen_is() {
        for name in [
            "omaportal-1",
            "eDP-omaportal-1",
            "eDP-omaportal-desktop",
            "omaportal-guest-2",
        ] {
            assert!(!own(&screen(name)), "{name}");
        }
        for (name, is) in [
            ("eDP-1", true),
            ("DSI-1", true),
            ("DP-1", false),
            ("HEADLESS-2", false),
        ] {
            assert!(own(&screen(name)), "{name}");
            assert_eq!(inside(name), is, "{name}");
        }
    }

    #[test]
    fn a_part_of_the_laptop() {
        for (on, off, is, nothing) in [
            // Its own screen, with the lid open or closed.
            (&["eDP-1"] as &[_], &[] as &[_], true, false),
            // At a desk, or with a display next to it.
            (&["DP-1"], &["eDP-1"], false, false),
            (&["eDP-1", "DP-1"], &[], false, false),
            // The display is gone, and its own screen isn't back yet.
            (&[], &["eDP-1"], true, true),
            // Those of other viewers don't matter.
            (&["eDP-1", "eDP-omaportal-1"], &[], true, false),
            (&["omaportal-1"], &["eDP-1", "DP-1"], true, true),
            // This isn't a laptop.
            (&["DP-1"], &[], false, false),
            (&["eDP-omaportal-1"], &["DP-1"], false, false),
            (&[], &[], false, false),
        ] {
            let of = |names: &[&str], on| -> Vec<_> {
                names.iter().map(|name| (name.to_string(), on)).collect()
            };
            let all = [of(on, true), of(off, false)].concat();
            assert_eq!(within(&all), is, "{all:?}");
            assert_eq!(dark(&all), nothing, "{all:?}");
        }
    }

    fn window(address: &str, screen: i64, workspace: &str) -> Window {
        Window {
            address: address.into(),
            screen,
            workspace: workspace.into(),
            ..Window::default()
        }
    }

    /// A stage with window 0x1, the number 7 and a file that nobody needs.
    fn stage() -> Stage {
        Stage {
            name: "omaportal-1".into(),
            screen: 7,
            asked: (Size(2, 2), Scale::TWO),
            now: (Size(2, 2), Scale::TWO),
            place: Place::Beside,
            window: "0x1".into(),
            workspace: workspace("omaportal-1"),
            bars: vec![],
            before: Before::default(),
            note: tempfile::tempfile().unwrap(),
            path: PathBuf::new(),
            over: true,
        }
    }

    #[test]
    fn others_may_come_to_the_same_screen() {
        let mut stage = stage();
        let shown = |stage: &Stage, all: &[Window]| -> Vec<String> {
            let mut shown = all.to_vec();
            shown.retain(|w| stage.shows(w, all));
            shown.into_iter().map(|w| w.address).collect()
        };
        // Omarchy has given everything another number.
        let all = [
            window("0x4", 7, "32"),
            window("0x1", 7, "31"),
            window("0x2", 7, "31"),
            window("0x3", 0, "31"),
        ];
        assert_eq!(shown(&stage, &all), ["0x1", "0x2"]);
        assert!(stage.has(&all[0]) && !stage.has(&all[3]));
        // The window has closed. Those next to it are still the ones that count.
        stage.workspace = Some("31".into());
        assert_eq!(shown(&stage, &[all[0].clone(), all[2].clone()]), ["0x2"]);
        // A whole desktop has more than one workspace.
        (stage.window, stage.workspace) = (String::new(), None);
        assert_eq!(shown(&stage, &all), ["0x4", "0x1", "0x2"]);
        let there = |ours| strangers(7, ours, &all).into_iter().collect::<Vec<_>>();
        assert_eq!(there(Some("31")), ["32"]);
        assert_eq!(there(None), [""; 0]);
        let visits = [window("0x5", 7, "special:magic")];
        assert!(strangers(7, Some("31"), &visits).is_empty());
    }

    #[test]
    fn only_guests_leave() {
        let homes = ["0x1", "0x2"].map(|address| Home {
            address: address.into(),
            ..home()
        });
        let all = [
            window("0x1", 7, "31"),
            window("0x2", 0, "5"),
            window("0x3", 7, "31"),
            window("0x4", 7, "32"),
        ];
        let screens = [(0, "eDP-1"), (7, "omaportal-1"), (8, "omaportal-2")];
        let screens = screens.map(|(id, name)| Screen { id, ..screen(name) });
        let left = |stage: Option<&Screen>, screens: &[Screen], all: &[Window]| {
            let left = guests(stage, screens, all, &homes).into_iter();
            left.map(|(w, home)| (w.address.clone(), home.is_some()))
                .collect::<Vec<_>>()
        };
        let is = |address: &str, known| (address.to_owned(), known);
        // One that somebody took away stays there, and so does one that came by itself.
        let gone = [is("0x1", true), is("0x3", false)];
        assert_eq!(left(Some(&screens[1]), &screens, &all), gone);
        // Without the screen, they are where Hyprland put them. Another viewer has one.
        let all = [
            window("0x1", 0, "31"),
            window("0x2", 8, "9002"),
            window("0x3", 0, "31"),
        ];
        assert_eq!(left(None, &screens[..1], &all[..1]), [is("0x1", true)]);
        assert_eq!(
            left(None, &[screens[0].clone(), screens[2].clone()], &all),
            [is("0x1", true)]
        );
    }

    #[test]
    fn screens_keep_their_distance() {
        let screen = |x: i64, y: i64| Screen {
            at: (x, y),
            ..screen("")
        };
        let mut screens = vec![screen(0, 0), screen(-1920, 0)];
        let mut places = vec![];
        for _ in 0..PLACES * PLACES {
            let Place::Far(x, y) = free(&screens) else {
                panic!()
            };
            // X11 counts with 16 bits.
            assert!((-32_768..=-FAR).contains(&x) && (-32_768..=-FAR).contains(&y));
            assert!(!places.contains(&(x, y)));
            screens.push(screen(x, y));
            places.push((x, y));
        }
    }
}
