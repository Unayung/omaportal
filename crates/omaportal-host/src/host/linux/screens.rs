//! The screens of this computer, as Hyprland describes them.
use super::{stage, windows};
use omaportal_session::hyprland;
use serde_json::Value;
use std::{
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub name: String,
    /// What Hyprland calls it in its lists.
    pub id: i64,
    pub at: (i64, i64),
    /// The way that it is turned.
    pub pixels: (i64, i64),
    /// Pixels for every point.
    pub scale: f64,
    pub focused: bool,
    /// Nothing shows but the program that locked this computer.
    pub locked: bool,
    /// How to call the workspace in front.
    pub workspace: Option<String>,
}

impl Screen {
    fn parse(of: &Value) -> Option<Self> {
        let number = |name: &str| of[name].as_i64();
        let (mut pixels, turns) = ((number("width")?, number("height")?), number("transform"));
        if turns.is_some_and(|turns| turns % 2 != 0) {
            pixels = (pixels.1, pixels.0);
        }
        let mut reasons = of["solitaryBlockedBy"].as_array().into_iter().flatten();
        Some(Self {
            name: of["name"].as_str()?.to_owned(),
            id: number("id")?,
            at: (number("x")?, number("y")?),
            pixels,
            scale: of["scale"].as_f64().filter(|scale| *scale > 0.)?,
            focused: of["focused"] == true,
            locked: reasons.any(|reason| reason == "LOCK"),
            workspace: windows::workspace(&of["activeWorkspace"]),
        })
    }

    /// In points.
    pub fn size(&self) -> (f64, f64) {
        let points = |pixels: i64| pixels as f64 / self.scale;
        (points(self.pixels.0), points(self.pixels.1))
    }

    /// Whether this place is on it.
    pub fn covers(&self, (x, y): (i64, i64)) -> bool {
        let within = |at: i64, length: f64| (0. ..length).contains(&(at as f64));
        let (w, h) = self.size();
        within(x - self.at.0, w) && within(y - self.at.1, h)
    }
}

/// What Hyprland says that it has while there is no screen.
const NOTHING: &str = "FALLBACK";
/// Until a laptop shows something again after its display was unplugged.
const TURNING_ON: Duration = Duration::from_secs(3);

/// Those that show something.
pub fn all() -> Vec<Screen> {
    let list = hyprland::ask("j/monitors").unwrap_or_default();
    let all = list.as_array().into_iter().flatten();
    let all = all.filter_map(Screen::parse);
    all.filter(|screen| screen.name != NOTHING).collect()
}

/// The names of all that Hyprland knows, and whether they are on.
pub fn known() -> Vec<(String, bool)> {
    let list = hyprland::ask("j/monitors all").unwrap_or_default();
    let all = list.as_array().into_iter().flatten();
    let all = all.filter_map(|s| Some((s["name"].as_str()?.to_owned(), s["disabled"] != true)));
    all.filter(|(name, _)| name != NOTHING).collect()
}

/// While the lid is closed, a laptop only turns its own screen on once there is no other.
/// One of ours would keep it from that.
pub fn settle() {
    let begin = Instant::now();
    while stage::dark(&known()) && begin.elapsed() < TURNING_ON {
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn locked() -> bool {
    all().iter().any(|screen| screen.locked)
}

/// Some displays only show something after this.
pub fn wake(name: &str) {
    let name = stage::lua(name);
    let lua = format!("hl.dispatch(hl.dsp.dpms({{action=\"on\",monitor={name}}}))");
    let _ = windows::run(&lua);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn screens_as_hyprland_lists_them() {
        let mut one = json!({
            "id": 2, "name": "DP-1", "width": 2560, "height": 1440, "x": 1512, "y": -20,
            "activeWorkspace": {"id": 12, "name": "12"}, "scale": 1.25, "transform": 3,
            "focused": true, "solitaryBlockedBy": ["LOCK", "WINDOWED"],
        });
        let screen = Screen::parse(&one).unwrap();
        assert_eq!(screen.pixels, (1440, 2560));
        assert_eq!(screen.size(), (1152., 2048.));
        assert_eq!(screen.workspace.as_deref(), Some("12"));
        assert!(screen.focused && screen.locked);
        one["solitaryBlockedBy"] = Value::Null;
        assert!(!Screen::parse(&one).unwrap().locked);
        one["scale"] = json!(0);
        assert!(Screen::parse(&one).is_none());
    }

    #[test]
    fn a_place_on_a_screen() {
        let screen = Screen {
            at: (-5000, -10_000),
            pixels: (1872, 1312),
            scale: 2.,
            ..Screen::default()
        };
        for (place, is) in [
            ((-5000, -10_000), true),
            ((-4065, -9345), true),
            ((-4064, -9345), false),
            ((-4065, -9344), false),
            ((-5001, -9345), false),
            ((0, 0), false),
        ] {
            assert_eq!(screen.covers(place), is, "{place:?}");
        }
    }
}
