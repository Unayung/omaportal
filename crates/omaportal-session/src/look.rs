//! What Omaportal looks like. On Omarchy, it follows the theme, the font, the
//! text size and Hyprland's corners, also while it is open. Elsewhere, it is
//! dark. <https://github.com/basecamp/omarchy> calls these tokens the same.
use crate::{hyprland, settings};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

impl Color {
    pub const fn rgb(rgb: u32) -> Self {
        Self {
            red: ((rgb >> 16) & 255) as f32 / 255.,
            green: ((rgb >> 8) & 255) as f32 / 255.,
            blue: (rgb & 255) as f32 / 255.,
            alpha: 1.,
        }
    }

    pub const fn fade(self, by: f32) -> Self {
        Self {
            alpha: self.alpha * by,
            ..self
        }
    }

    /// What it looks like on top of another one.
    pub fn over(self, below: Self) -> Self {
        let alpha = self.alpha + below.alpha * (1. - self.alpha);
        let mix = |top: f32, bottom: f32| {
            (top * self.alpha + bottom * below.alpha * (1. - self.alpha)) / alpha.max(f32::EPSILON)
        };
        Self {
            red: mix(self.red, below.red),
            green: mix(self.green, below.green),
            blue: mix(self.blue, below.blue),
            alpha,
        }
    }

    fn luminance(self) -> f32 {
        let linear = |c: f32| {
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
    }

    /// From 1 for the same color to 21 for black and white.
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Comes closer to the color of text until it can be read on this background.
    /// The yellow of light themes can't, nor can the red of some dark ones.
    fn readable(self, background: Self, text: Self) -> Self {
        let mix = |i: u8| text.fade(f32::from(i) / 10.).over(self);
        let mut mixes = (0..=10).map(mix);
        let enough = mixes.find(|color| color.contrast(background) >= 3.5);
        enough.unwrap_or(self)
    }

    fn parse(text: &str) -> Option<Self> {
        let hex = |digits: &str| {
            let valid = digits.bytes().all(|c| c.is_ascii_hexdigit());
            u32::from_str_radix(digits, 16).ok().filter(|_| valid)
        };
        let faded = |rgb: u32, alpha: u32| Self::rgb(rgb).fade((alpha & 255) as f32 / 255.);
        let digits = |digits: &str| match digits.len() {
            3 => {
                hex(digits).map(|c| Self::rgb(((c >> 8) << 16 | (c >> 4 & 15) << 8 | c & 15) * 17))
            }
            6 => hex(digits).map(Self::rgb),
            8 => hex(digits).map(|c| faded(c >> 8, c)),
            _ => None,
        };
        if let Some(rest) = text.strip_prefix('#') {
            return digits(rest);
        }
        if let Some(rest) = text.strip_prefix("0x").filter(|rest| rest.len() == 8) {
            return hex(rest).map(|c| faded(c, c >> 24));
        }
        let (name, values) = text.strip_suffix(')')?.split_once('(')?;
        let values: Vec<&str> = values.split(',').map(str::trim).collect();
        let byte = |text: &str| text.parse::<f32>().ok().map(|v| v.clamp(0., 255.) / 255.);
        match (name.to_ascii_lowercase().as_str(), values.as_slice()) {
            ("rgb", [rgb]) if rgb.len() == 6 => digits(rgb),
            ("rgba", [rgba]) if rgba.len() == 8 => digits(rgba),
            ("rgb" | "rgba", [red, green, blue, alpha @ ..]) if alpha.len() < 2 => Some(Self {
                red: byte(red)?,
                green: byte(green)?,
                blue: byte(blue)?,
                alpha: match alpha.first() {
                    Some(alpha) => alpha.parse::<f32>().ok()?.clamp(0., 1.),
                    None => 1.,
                },
            }),
            _ => None,
        }
    }
}

/// One color, or several that run into each other as Hyprland draws them.
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    pub colors: Vec<Color>,
    /// In degrees, clockwise from the left to the right.
    pub angle: f32,
    pub width: f32,
}

impl Border {
    /// Where the first and the last color are in a box of this size.
    pub fn line(&self, width: f32, height: f32) -> [(f32, f32); 2] {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let reach = ((width * cos).abs() + (height * sin).abs()) / 2.;
        let end = |sign: f32| {
            let along = sign * reach;
            (width / 2. + along * cos, height / 2. + along * sin)
        };
        [end(-1.), end(1.)]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    pub background: Color,
    pub text: Color,
    pub border: Border,
}

/// A button, a switch or a field in one of its states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Control {
    pub fill: Color,
    pub border: Color,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub foreground: Color,
    pub background: Color,
    pub accent: Color,
    /// Something is wrong.
    pub urgent: Color,
    /// Something needs attention, but can wait.
    pub warning: Color,
    /// Lists to pick from, such as Omarchy's own menu.
    pub menu: Surface,
    pub selected: Color,
    pub selected_text: Color,
    /// Everything that appears above other windows.
    pub popup: Surface,
    /// Where a password belongs.
    pub prompt: Surface,
    pub normal: Control,
    /// Under the pointer or the keyboard's cursor.
    pub hot: Control,
    /// Turned on, or the current one of several.
    pub chosen: Control,
    pub pressed: Color,
    /// The corners of windows. Zero means sharp ones for everything.
    pub radius: f32,
    /// How much larger than usual the text is.
    pub scale: f32,
    pub font: String,
    pub motion: bool,
}

/// `section.key` of a shell.toml, as Omarchy's shell reads it.
type Values = HashMap<String, String>;

fn values(text: &str, into: &mut Values) {
    let name = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    };
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if let Some((title, _)) = line.strip_prefix('[').and_then(|line| line.split_once(']')) {
            section = title;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let quoted = |quote: char| value.strip_prefix(quote)?.split_once(quote);
        let value = match quoted('"').or_else(|| quoted('\'')) {
            Some((inside, _)) => inside,
            None => value.split('#').next().unwrap_or_default().trim(),
        };
        if name(section) && name(key) && !value.is_empty() {
            into.insert(format!("{section}.{key}"), value.into());
        }
    }
}

/// The colors that a colors.toml names.
fn palette(text: &str) -> HashMap<&str, Color> {
    let color = |line| {
        let (key, value) = str::split_once(line, '=')?;
        let value = value.trim_start().trim_start_matches(['"', '\'']);
        // Whatever follows is a quote or a comment.
        Some((key.trim(), Color::parse(value.get(..7)?)?))
    };
    text.lines().filter_map(color).collect()
}

struct Theme<'a> {
    values: &'a Values,
    foreground: Color,
    background: Color,
    accent: Color,
    urgent: Color,
    muted: Color,
}

impl Theme<'_> {
    fn number(&self, key: &str, otherwise: f32) -> f32 {
        let value = self.values.get(key).and_then(|text| {
            let first = text.split_whitespace().next()?;
            first.parse::<f32>().ok().filter(|n| n.is_finite())
        });
        value.unwrap_or(otherwise)
    }

    /// Colors can also be named by their role or by another key.
    fn colors(&self, value: &str) -> (Vec<Color>, f32) {
        let mut value = value.trim();
        for _ in 0..8 {
            match self.values.get(value) {
                Some(next) => value = next.trim(),
                None => break,
            }
        }
        let mut angle = 0.;
        let mut colors = vec![];
        for word in value.split_whitespace() {
            if let Some(degrees) = word.strip_suffix("deg").and_then(|n| n.parse().ok()) {
                angle = degrees;
                continue;
            }
            colors.extend(match word.to_ascii_lowercase().as_str() {
                "foreground" | "text" => Some(self.foreground),
                "background" => Some(self.background),
                "accent" => Some(self.accent),
                "urgent" => Some(self.urgent),
                "muted" => Some(self.muted),
                "transparent" => Some(self.background.fade(0.)),
                _ => Color::parse(word),
            });
        }
        (colors, angle)
    }

    fn border(&self, key: &str, otherwise: Color) -> Border {
        let opacity = self.number(&format!("{key}-alpha"), 1.).clamp(0., 1.);
        let named = self.values.get(key).map(|value| self.colors(value));
        let (mut colors, angle) = named.unwrap_or_default();
        if colors.is_empty() {
            colors.push(otherwise);
        }
        Border {
            colors: colors.iter().map(|c| c.fade(opacity)).collect(),
            angle,
            width: self.number(&format!("{key}-width"), 2.).clamp(0., 8.),
        }
    }

    fn color(&self, key: &str, otherwise: Color, opacity: f32) -> Color {
        let named = self
            .values
            .get(key)
            .and_then(|value| self.colors(value).0.first().copied());
        let opacity = self.number(&format!("{key}-alpha"), opacity).clamp(0., 1.);
        named.unwrap_or(otherwise).fade(opacity)
    }

    fn surface(&self, name: &str, border: Color) -> Surface {
        let key = |key: &str| format!("{name}.{key}");
        Surface {
            background: self.color(&key("background"), self.background, 1.),
            text: self.color(&key("text"), self.foreground, 1.),
            border: self.border(&key("border"), border),
        }
    }

    fn control(&self, state: &str, fill: f32, border: f32, width: f32) -> Control {
        let key = |key: &str| format!("controls.{state}-{key}");
        let color = self.color(&key("color"), self.foreground, 1.);
        Control {
            fill: color.fade(self.number(&key("fill-alpha"), fill).clamp(0., 1.)),
            border: self.color(&key("border"), color, border),
            width: self.number(&key("border-width"), width).clamp(0., 4.),
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::new(None, &Values::new())
    }
}

impl Look {
    fn new(colors: Option<&str>, values: &Values) -> Self {
        let named = palette(colors.unwrap_or_default());
        // What Omarchy uses for a color that a theme leaves out, and what we do without it.
        let color = |names: &[&str], omarchy: u32, ours: u32| {
            let named = names.iter().find_map(|name| named.get(name).copied());
            named.unwrap_or(Color::rgb(if colors.is_some() { omarchy } else { ours }))
        };
        let foreground = color(&["foreground", "color7"], 0xcacccc, 0xc0caf5);
        let theme = Theme {
            values,
            foreground,
            background: color(&["background", "color0"], 0x101315, 0x1a1b26),
            accent: color(&["accent", "color4"], 0xcacccc, 0x7aa2f7),
            urgent: color(&["red", "color1"], 0xa55555, 0xf7768e),
            muted: color(&["muted", "color8"], 0x707880, 0x565f89),
        };
        Self {
            foreground,
            background: theme.background,
            accent: theme.accent,
            urgent: theme.urgent.readable(theme.background, foreground),
            warning: color(&["yellow", "color3"], 0xc4a35a, 0xe0af68)
                .readable(theme.background, foreground),
            menu: theme.surface("menu", foreground),
            selected: theme.color("menu.selected-background", foreground, 0.08),
            selected_text: theme.color("menu.selected-text", theme.accent, 1.),
            popup: theme.surface("popups", theme.accent),
            prompt: theme.surface("polkit", theme.accent),
            normal: theme.control("normal", 0.04, 0.4, 1.),
            hot: theme.control("hover-cursor", 0.08, 0.25, 1.),
            chosen: theme.control("selected", 0.18, 1., 0.),
            pressed: foreground.fade(
                theme
                    .number("controls.pressed-fill-alpha", 0.22)
                    .clamp(0., 1.),
            ),
            radius: 10.,
            // The size of ordinary text in pixels, which everything else follows.
            scale: (theme.number("font.base-size", 12.) / 12.).clamp(0.75, 2.5),
            font: String::new(),
            motion: true,
        }
    }

    pub fn load() -> Self {
        let read = |path: PathBuf| fs::read_to_string(path).ok();
        let colors = read(theme().join("colors.toml"));
        let mut tokens = Values::new();
        // What the user sets counts for every theme.
        for file in [theme().join("shell.toml"), overrides().join("shell.toml")] {
            values(&read(file).unwrap_or_default(), &mut tokens);
        }
        let mut look = Self::new(colors.as_deref(), &tokens);
        look.font = family(match colors {
            Some(_) => "monospace",
            None => "Adwaita Sans,sans-serif",
        });
        if let Some(rounding) = hyprland::option("decoration:rounding") {
            look.radius = rounding["int"].as_f64().unwrap_or_default() as f32;
        }
        if let Some(animations) = hyprland::option("animations:enabled") {
            look.motion = animations["bool"] != false && animations["int"] != 0;
        }
        look
    }

    /// The corners of something small inside of a window.
    pub fn corner(&self, size: f32) -> f32 {
        self.radius.min(size)
    }

    /// For words and symbols that should stand out among others.
    pub fn strong(&self) -> Color {
        self.vivid(self.accent)
    }

    /// For words and symbols about something bad.
    pub fn alarm(&self) -> Color {
        self.vivid(self.urgent)
    }

    // The gray of some themes would make them stand back instead.
    fn vivid(&self, color: Color) -> Color {
        let Color {
            red, green, blue, ..
        } = color;
        let colorful = red.max(green).max(blue) - red.min(green).min(blue);
        if colorful < 0.1 {
            self.foreground
        } else {
            color
        }
    }

    /// The button that most people want, and the color of its text.
    pub fn main(&self, hot: bool) -> (Control, Color) {
        let light = self.foreground.fade(if hot { 0.2 } else { 0. });
        let fill = light.over(self.accent);
        let button = Control {
            fill,
            border: fill,
            width: 1.,
        };
        (button, self.text_on(fill))
    }

    /// Text that can be read on a color of the theme.
    pub fn text_on(&self, fill: Color) -> Color {
        let fill = fill.over(self.background);
        if fill.contrast(self.background) >= fill.contrast(self.foreground) {
            self.background
        } else {
            self.foreground
        }
    }
}

fn theme() -> PathBuf {
    state().join("theme")
}

fn state() -> PathBuf {
    settings::home().join(".local/state/omarchy/current")
}

fn overrides() -> PathBuf {
    settings::home().join(".config/omarchy")
}

/// GPUI knows fonts only by their own names.
fn family(pattern: &str) -> String {
    let answer = Command::new("fc-match")
        .args(["-f", "%{family[0]}", pattern])
        .output();
    let name = answer
        .ok()
        .and_then(|answer| String::from_utf8(answer.stdout).ok());
    let name = name.unwrap_or_default().trim().to_owned();
    if name.is_empty() {
        pattern.into()
    } else {
        name
    }
}

/// Tells how everything should look, first now and then whenever that changes.
/// Ends when it returns false, because nobody is interested anymore.
pub fn follow(mut tell: impl FnMut(Look) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        // Nothing that happens while it loads gets lost.
        let mut watch = Watch::new(Look::default());
        watch.current = Look::load();
        while tell(watch.current.clone()) && watch.changed().is_some() {}
    });
}

/// Tells when something else than before should be shown.
pub struct Watch {
    folders: Option<fs::File>,
    hyprland: Option<UnixStream>,
    heard: Vec<u8>,
    current: Look,
    load: fn() -> Look,
}

impl Watch {
    pub fn new(current: Look) -> Self {
        let fonts = settings::home().join(".config/fontconfig");
        Self {
            folders: watch(&[state(), overrides(), fonts]),
            hyprland: hyprland::events(),
            heard: vec![],
            current,
            load: Look::load,
        }
    }

    /// Waits, usually for hours. None means that nothing here ever changes.
    pub fn changed(&mut self) -> Option<Look> {
        loop {
            self.wait()?;
            let look = (self.load)();
            if look != self.current {
                self.current = look.clone();
                return Some(look);
            }
        }
    }

    /// Changing the theme takes several steps. Returns after the last one.
    fn wait(&mut self) -> Option<()> {
        const QUIET: Duration = Duration::from_millis(60);
        let mut until: Option<Instant> = None;
        loop {
            if self.folders.is_none() && self.hyprland.is_none() {
                return None;
            }
            let fd = |fd: Option<i32>| libc::pollfd {
                fd: fd.unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            };
            let mut fds = [
                fd(self.folders.as_ref().map(AsRawFd::as_raw_fd)),
                fd(self.hyprland.as_ref().map(AsRawFd::as_raw_fd)),
            ];
            let patience = until.map_or(-1, |until| {
                let left = until.saturating_duration_since(Instant::now());
                left.as_micros().div_ceil(1000) as i32
            });
            // SAFETY: The array outlives the call, and its length is right.
            match unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, patience) } {
                0 => return Some(()),
                1.. => {}
                _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                    continue;
                }
                _ => return None,
            }
            let mut news = [0; 4096];
            if fds[0].revents != 0 {
                match self.folders.as_mut().map(|folders| folders.read(&mut news)) {
                    Some(Ok(1..)) => until = Some(Instant::now() + QUIET),
                    _ => self.folders = None,
                }
            }
            if fds[1].revents != 0 {
                match self.hyprland.as_mut().map(|socket| socket.read(&mut news)) {
                    Some(Ok(count @ 1..)) => self.heard.extend(&news[..count]),
                    _ => self.hyprland = None,
                }
                while let Some(end) = self.heard.iter().position(|c| *c == b'\n') {
                    let line: Vec<u8> = self.heard.drain(..=end).collect();
                    if line.starts_with(b"configreloaded>>") {
                        until = Some(Instant::now() + QUIET);
                    }
                }
            }
        }
    }
}

/// Reports whatever appears in these folders, also when it replaces something.
fn watch(folders: &[PathBuf]) -> Option<fs::File> {
    // SAFETY: Creates a descriptor that nothing else owns yet.
    let notify = unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        (fd >= 0).then(|| fs::File::from_raw_fd(fd))?
    };
    let news = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_DELETE;
    let mut any = false;
    for folder in folders {
        let path = Path::new(folder).as_os_str().as_bytes();
        let Ok(path) = std::ffi::CString::new(path) else {
            continue;
        };
        // SAFETY: Both the descriptor and the string are valid during the call.
        any |= unsafe { libc::inotify_add_watch(notify.as_raw_fd(), path.as_ptr(), news) } >= 0;
    }
    any.then_some(notify)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn look(colors: &str, shell: &[&str]) -> Look {
        let mut tokens = Values::new();
        for text in shell {
            values(text, &mut tokens);
        }
        Look::new(Some(colors), &tokens)
    }

    #[test]
    fn reads_every_way_to_write_a_color() {
        let solid = Color::rgb(0x112233);
        for text in [
            "#123",
            "#112233",
            "#112233ff",
            "rgb(112233)",
            "RGBA(112233FF)",
            "0xff112233",
        ] {
            assert_eq!(Color::parse(text), Some(solid), "{text}");
        }
        for text in ["rgb(17, 34, 51)", "rgba(17,34,51,1)"] {
            assert_eq!(Color::parse(text), Some(solid), "{text}");
        }
        assert_eq!(
            Color::parse("rgba(1122337f)"),
            Some(solid.fade(127. / 255.))
        );
        assert_eq!(Color::parse("0x7f112233"), Some(solid.fade(127. / 255.)));
        assert_eq!(Color::parse("rgba(17,34,51,.5)"), Some(solid.fade(0.5)));
        for text in [
            "",
            "#",
            "#12",
            "#+12345",
            "#12345g",
            "112233",
            "rgb()",
            "rgb(1,2)",
            "rgba(1,2,3,4,5)",
            "rgb(112233ff)",
            "0x112233",
            "#一二",
            "rgb(一",
            "hsl(1,2,3)",
        ] {
            assert_eq!(Color::parse(text), None, "{text}");
        }
    }

    #[test]
    fn follows_a_theme() {
        let colors = "mode = \"dark\"\naccent = \"#82FB9C\" # green\nbackground = #0B0C16\n\
                      foreground = '#ddf7ff'\nred = \"#50f872\"\nyellow = nothing\n";
        let theme = r##"
[hyprland]
active-border = "rgba(26a269ee) rgba(2ec27eee) 45deg" # two
again = "hyprland.active-border"
loop = "hyprland.loop"
[menu]
background-alpha = 0.5
border = "hyprland.again"
border-alpha = 0.5
selected-text = accent
[popups]
border = "hyprland.loop"
border-width = 1 2
text = "#123456"
[controls]
normal-border = 'urgent'
normal-border-alpha = 1
[font]
base-size = 12
"##;
        let l = look(
            colors,
            &[theme, "[font]\nbase-size = 18\n[menu]\ntext = muted\n"],
        );
        assert_eq!(l.accent, Color::rgb(0x82fb9c));
        assert_eq!(l.background, Color::rgb(0x0b0c16));
        assert_eq!(l.foreground, Color::rgb(0xddf7ff));
        assert_eq!(l.warning, Color::rgb(0xc4a35a));
        let light = "background = \"#eff1f5\"\nforeground = \"#4c4f69\"\nyellow = \"#df8e1d\"";
        let light = look(light, &[]);
        assert!(light.warning.contrast(light.background) >= 3.5);
        assert!(light.warning.red > light.warning.blue);
        assert_eq!(l.menu.background, l.background.fade(0.5));
        let stop = |rgb| Color::rgb(rgb).fade(0xee as f32 / 255.).fade(0.5);
        assert_eq!(l.menu.border.colors, [stop(0x26a269), stop(0x2ec27e)]);
        assert_eq!((l.menu.border.angle, l.menu.border.width), (45., 2.));
        assert_eq!(l.menu.text, Color::rgb(0x707880));
        assert_eq!(l.selected, l.foreground.fade(0.08));
        assert_eq!(l.selected_text, l.accent);
        assert_eq!(l.popup.border.colors, [l.accent]);
        assert_eq!(
            (l.popup.border.width, l.popup.text),
            (1., Color::rgb(0x123456))
        );
        assert_eq!((l.normal.border, l.normal.width), (l.urgent, 1.));
        assert_eq!(l.normal.fill, l.foreground.fade(0.04));
        assert_eq!(l.scale, 1.5);
        assert_eq!(look(colors, &["[font]\nbase-size = 900"]).scale, 2.5);
        assert_eq!(look(colors, &["[font]\nbase-size = nan"]).scale, 1.);
    }

    #[test]
    fn has_colors_without_a_theme() {
        let (without, broken) = (
            Look::default(),
            look("accent = 12\n[[", &["= 1\n[menu\nx = 1"]),
        );
        assert_eq!(without.background, Color::rgb(0x1a1b26));
        assert_eq!(broken.background, Color::rgb(0x101315));
        for l in [without, broken] {
            assert!(l.foreground.contrast(l.background) > 7.);
        }
    }

    #[test]
    fn writes_readable_text_on_any_theme() {
        for (accent, background, foreground) in [
            ("82fb9c", "0b0c16", "ddf7ff"),
            ("1e66f5", "eff1f5", "4c4f69"),
            ("6e6e6e", "ffffff", "000000"),
            ("8d8d8d", "0d0d0d", "ffffff"),
        ] {
            let colors = format!(
                "accent = \"#{accent}\"\nbackground = \"#{background}\"\nforeground = \"#{foreground}\""
            );
            let l = look(&colors, &[]);
            assert!(l.text_on(l.accent).contrast(l.accent) > 4., "{accent}");
            for hot in [false, true] {
                let (button, text) = l.main(hot);
                assert!(text.contrast(button.fill) > 3.5, "{accent}");
                assert!(button.fill.contrast(l.background) > 3.5, "{accent}");
            }
            // A gray accent looks like something that can't be used.
            let gray = accent[..2] == accent[2..4];
            assert_eq!(l.strong(), if gray { l.foreground } else { l.accent });
            assert_eq!(l.text_on(l.selected), l.foreground);
        }
    }

    #[test]
    fn draws_a_border_as_hyprland_does() {
        let border = |angle| Border {
            colors: vec![],
            angle,
            width: 2.,
        };
        let near = |a: [(f32, f32); 2], b: [(f32, f32); 2]| {
            let far = |a: f32, b: f32| (a - b).abs() > 0.01;
            !a.iter()
                .zip(&b)
                .any(|(a, b)| far(a.0, b.0) || far(a.1, b.1))
        };
        assert!(near(border(0.).line(200., 100.), [(0., 50.), (200., 50.)]));
        assert!(near(
            border(90.).line(200., 100.),
            [(100., 0.), (100., 100.)]
        ));
        assert!(near(border(45.).line(100., 100.), [(0., 0.), (100., 100.)]));
        assert!(near(
            border(180.).line(200., 100.),
            [(200., 50.), (0., 50.)]
        ));
    }

    #[test]
    fn notices_a_new_theme_once() -> anyhow::Result<()> {
        use std::{sync::atomic::*, thread};
        static LOADED: AtomicU32 = AtomicU32::new(0);
        fn load() -> Look {
            LOADED.fetch_add(1, Ordering::SeqCst);
            Look {
                radius: 3.,
                ..Look::default()
            }
        }
        let root = tempfile::tempdir()?;
        let (mut hyprland, events) = UnixStream::pair()?;
        let mut watching = Watch {
            folders: watch(&[root.path().join("missing"), root.path().into()]),
            hyprland: Some(events),
            heard: vec![],
            current: Look::default(),
            load,
        };
        let next = root.path().join("next");
        fs::create_dir(&next)?;
        fs::write(next.join("colors.toml"), "")?;
        fs::rename(&next, root.path().join("theme"))?;
        fs::write(root.path().join("theme.name"), "other")?;
        assert_eq!(watching.changed().map(|l| l.radius), Some(3.));
        assert_eq!(LOADED.load(Ordering::SeqCst), 1);

        // Hyprland talks about everything. Nothing else matters here.
        watching.current.radius = 0.;
        let talk = thread::spawn(move || {
            for part in ["activewindow>>a,b\nconfigre", "loaded>>\nworkspace>>2\n"] {
                hyprland.write_all(part.as_bytes()).unwrap();
                thread::sleep(Duration::from_millis(5));
            }
        });
        assert_eq!(watching.changed().map(|l| l.radius), Some(3.));
        assert_eq!(LOADED.load(Ordering::SeqCst), 2);
        talk.join().unwrap();
        watching.folders = None;
        assert!(watching.changed().is_none());
        Ok(())
    }
}
