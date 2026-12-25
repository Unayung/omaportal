// Every command in the menu bar of a Mac app, a few letters away. The bar stays
// on the Mac's screen, so a mirror of a window has nothing else to show it.
use super::{overlay, stream::legible, typing::Draft};
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT, wire::*};
use anyhow::{Context, Result};
use sdl3_sys::everything::*;
use std::cmp::Reverse;

pub const VISIBLE: usize = 9;
const REMEMBERED: usize = 5;
/// The Mac stops before that.
const MOST: i32 = 10_000;

/// A row as the Mac sends it.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    depth: usize,
    state: u8,
    keys: String,
    title: String,
}
/// One record with menus. A long list takes several.
#[derive(Debug, PartialEq, Eq)]
pub struct Part {
    begins: bool,
    ends: bool,
    rows: Vec<Row>,
}
impl Part {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let (&flags, text) = data.split_first().context("Empty menu record")?;
        let rows = std::str::from_utf8(text)?
            .lines()
            .map(|line| {
                let fields: Vec<_> = line.split('\t').collect();
                let [depth, state, modifiers, key, title] = fields.as_slice() else {
                    anyhow::bail!("Invalid menu row");
                };
                Ok(Row {
                    depth: depth.parse()?,
                    state: state.parse()?,
                    keys: keys(modifiers.parse()?, &legible(key)),
                    title: legible(title),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            begins: flags & MENU_BEGIN != 0,
            ends: flags & MENU_END != 0,
            rows,
        })
    }
}

/// A shortcut the way Mac menus write it.
fn keys(modifiers: i32, key: &str) -> String {
    let name = match key.strip_prefix('#').and_then(|code| code.parse().ok()) {
        Some(36) => "↩",
        Some(48) => "⇥",
        Some(49) => "Space",
        Some(51) => "⌫",
        Some(53) => "⎋",
        Some(76) => "⌤",
        Some(115) => "↖",
        Some(116) => "⇞",
        Some(117) => "⌦",
        Some(119) => "↘",
        Some(121) => "⇟",
        Some(123) => "←",
        Some(124) => "→",
        Some(125) => "↓",
        Some(126) => "↑",
        Some(122) => "F1",
        Some(120) => "F2",
        Some(99) => "F3",
        Some(118) => "F4",
        Some(96) => "F5",
        Some(97) => "F6",
        Some(98) => "F7",
        Some(100) => "F8",
        Some(101) => "F9",
        Some(109) => "F10",
        Some(103) => "F11",
        Some(111) => "F12",
        Some(_) => return String::new(),
        None => key,
    };
    if name.is_empty() {
        return String::new();
    }
    [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (COMMAND, "⌘")]
        .into_iter()
        .filter(|(flag, _)| modifiers & flag != 0)
        .map(|(_, sign)| sign)
        .chain([name])
        .collect()
}

struct Item {
    number: i32,
    title: String,
    path: String,
    keys: String,
    enabled: bool,
    marked: bool,
    // What the search looks at.
    folded: (String, String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not for this list.
    Ignored,
    Changed,
    Closed,
    /// The row to choose on the Mac.
    Chosen(i32),
}

#[derive(Default)]
pub struct Menu {
    open: bool,
    // Lists that were asked for and have not begun to arrive.
    awaited: usize,
    complete: bool,
    received: i32,
    above: Vec<String>,
    items: Vec<Item>,
    query: String,
    draft: Draft,
    found: Vec<usize>,
    chosen: usize,
    top: usize,
    // What was scrolled of the next row.
    part: f32,
    pub used: Used,
}
/// Titles and what is above them, the last one first.
pub type Used = Vec<(String, String)>;
impl Menu {
    pub fn new(used: Used) -> Self {
        Self {
            used,
            ..Self::default()
        }
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// The Mac has to be asked for its menus every time. They change.
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            awaited: self.awaited + 1,
            ..Self::new(std::mem::take(&mut self.used))
        };
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    /// Returns whether something visible changed.
    pub fn add(&mut self, part: Part) -> bool {
        if part.begins {
            self.awaited = self.awaited.saturating_sub(1);
        }
        // The rest of a list for an earlier question.
        if self.awaited > 0 || !self.open || self.complete {
            return false;
        }
        for row in part.rows {
            if self.received == MOST {
                break;
            }
            self.received += 1;
            self.above.truncate(row.depth);
            if row.state & MENU_LEADS != 0 {
                self.above.push(row.title);
                continue;
            }
            let path = self.above.join(" › ");
            self.items.push(Item {
                number: self.received,
                folded: (row.title.to_lowercase(), path.to_lowercase()),
                title: row.title,
                path,
                keys: row.keys,
                enabled: row.state & MENU_ENABLED != 0,
                marked: row.state & MENU_MARKED != 0,
            });
        }
        self.complete |= part.ends;
        // Someone who is on a row already stays there.
        let on = self.found.get(self.chosen).copied();
        self.search();
        if self.chosen > 0
            && let Some(at) = self.found.iter().position(|i| Some(*i) == on)
        {
            self.chosen = at;
            self.reveal();
        }
        true
    }
    pub fn insert(&mut self, text: &str) {
        self.draft = Draft::default();
        self.query.extend(text.chars().filter(|c| !c.is_control()));
        self.changed();
    }
    pub fn compose(&mut self, draft: Draft) {
        self.draft = draft;
    }
    fn changed(&mut self) {
        self.chosen = 0;
        self.top = 0;
        self.search();
    }
    fn search(&mut self) {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let mut ranked: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| Some((self.rank(item, &words)?, i)))
            .collect();
        ranked.sort();
        self.found = ranked.into_iter().map(|(_, i)| i).collect();
        self.chosen = self.chosen.min(self.found.len().saturating_sub(1));
        self.top = self.top.min(self.chosen);
    }
    // The lowest comes first. Equal ones stay in the order of the menus.
    fn rank(&self, item: &Item, words: &[&str]) -> Option<(bool, Reverse<usize>, usize)> {
        let (title, path) = &item.folded;
        let mut sum = 0;
        for word in words {
            sum += match title.find(word) {
                Some(0) => 0,
                Some(at) if !title[..at].ends_with(char::is_alphanumeric) => 1,
                Some(_) => 2,
                None if path.contains(word) => 3,
                None => return None,
            };
        }
        let used = |(title, path): &(String, String)| *title == item.title && *path == item.path;
        let recent = self
            .used
            .iter()
            .position(used)
            .map_or(0, |at| REMEMBERED - at);
        Some((
            !item.enabled,
            Reverse(if words.is_empty() { recent } else { 0 }),
            sum,
        ))
    }
    fn reveal(&mut self) {
        self.top = self
            .top
            .clamp((self.chosen + 1).saturating_sub(VISIBLE), self.chosen);
    }
    fn step(&mut self, by: isize) -> Outcome {
        let last = self.found.len().saturating_sub(1);
        // One step past either end goes round.
        self.chosen = match (self.chosen, by) {
            (0, -1) => last,
            (at, 1) if at == last => 0,
            (at, by) => at.saturating_add_signed(by).min(last),
        };
        self.reveal();
        Outcome::Changed
    }
    fn choose(&mut self) -> Outcome {
        let Some(item) = self.found.get(self.chosen).map(|&i| &self.items[i]) else {
            return Outcome::Ignored;
        };
        if !item.enabled {
            return Outcome::Ignored;
        }
        let used = (item.title.clone(), item.path.clone());
        let number = item.number;
        self.used.retain(|other| *other != used);
        self.used.insert(0, used);
        self.used.truncate(REMEMBERED);
        self.close();
        Outcome::Chosen(number)
    }
    /// A key that types no text.
    pub fn press(&mut self, key: SDL_Keycode, held: i32) -> Outcome {
        let page = VISIBLE as isize - 1;
        match (key, held) {
            (SDLK_ESCAPE, 0) => {
                self.close();
                Outcome::Closed
            }
            (SDLK_RETURN | SDLK_KP_ENTER, 0) => self.choose(),
            (SDLK_UP, 0) | (SDLK_P, CONTROL) | (SDLK_TAB, SHIFT) => self.step(-1),
            (SDLK_DOWN, 0) | (SDLK_N, CONTROL) | (SDLK_TAB, 0) => self.step(1),
            (SDLK_PAGEUP, 0) => self.step(-page),
            (SDLK_PAGEDOWN, 0) => self.step(page),
            (SDLK_BACKSPACE, 0) => {
                self.query.pop();
                self.changed();
                Outcome::Changed
            }
            (SDLK_BACKSPACE, _) | (SDLK_W | SDLK_U, CONTROL) => {
                let kept = self.query.trim_end();
                let word = kept.rfind(' ').map_or(0, |at| at + 1);
                self.query.truncate(if key == SDLK_U { 0 } else { word });
                self.changed();
                Outcome::Changed
            }
            _ => Outcome::Ignored,
        }
    }
    /// Fingers on a touchpad move it by parts of a row.
    pub fn scroll(&mut self, rows: f32) -> Outcome {
        self.part += rows;
        let whole = self.part.trunc();
        self.part -= whole;
        let most = self.found.len().saturating_sub(VISIBLE);
        let top = self.top.saturating_add_signed(whole as isize).min(most);
        if top == self.top {
            return Outcome::Ignored;
        }
        self.top = top;
        self.chosen = self.chosen.clamp(top, top + VISIBLE - 1);
        Outcome::Changed
    }
    /// The pointer is on this one of the visible rows.
    pub fn point(&mut self, row: usize) -> Outcome {
        let at = self.top + row;
        if at >= self.found.len() || at == self.chosen {
            return Outcome::Ignored;
        }
        self.chosen = at;
        Outcome::Changed
    }
    pub fn click(&mut self, row: usize) -> Outcome {
        self.point(row);
        if self.top + row == self.chosen {
            self.choose()
        } else {
            Outcome::Ignored
        }
    }
    pub fn view(&self) -> Option<overlay::List> {
        self.open.then(|| overlay::List {
            placeholder: "Search menus…",
            query: self.query.clone(),
            draft: self.draft.clone(),
            rows: self
                .found
                .iter()
                .skip(self.top)
                .take(VISIBLE)
                .map(|&i| {
                    let item = &self.items[i];
                    overlay::Row {
                        title: item.title.clone(),
                        path: item.path.clone(),
                        keys: item.keys.clone(),
                        enabled: item.enabled,
                        marked: item.marked,
                    }
                })
                .collect(),
            chosen: self.chosen - self.top,
            above: self.top > 0,
            below: self.found.len() > self.top + VISIBLE,
            note: match (self.found.is_empty(), self.complete) {
                (false, _) => "",
                (true, false) => "Reading the menus…",
                (true, true) if self.items.is_empty() => "This app doesn’t show its menus",
                (true, true) => "Nothing found",
            },
            place: String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "0\t3\t0\t\tApp\n\
        1\t1\t0\t\t關於 App\n\
        1\t1\t8\t,\t設定…\n\
        0\t3\t0\t\tFile\n\
        1\t1\t8\tN\tNew\n\
        1\t1\t9\tS\tSave As…\n\
        1\t3\t0\t\tOpen Recent\n\
        2\t1\t0\t\tnotes.txt\n\
        1\t0\t8\tP\tPrint…\n\
        0\t3\t0\t\tView\n\
        1\t5\t8\t#126\tShow Saved\n";

    fn part(flags: u8, text: &str) -> Part {
        Part::parse(&[&[flags], text.as_bytes()].concat()).unwrap()
    }
    fn titles(menu: &Menu) -> Vec<&str> {
        let title = |i: &usize| menu.items[*i].title.as_str();
        menu.found.iter().map(title).collect()
    }
    fn opened() -> Menu {
        let mut menu = Menu::default();
        menu.open();
        assert!(menu.add(part(MENU_BEGIN | MENU_END, SAMPLE)));
        menu
    }

    #[test]
    fn records() {
        assert!(Part::parse(b"").is_err());
        assert!(Part::parse(b"\x011\t1\t0\tno title\n").is_err());
        assert!(Part::parse(b"\x011\t1\t0\t\t\xff\n").is_err());
        assert!(Part::parse(b"\x01-1\t1\t0\t\tx\n").is_err());
        assert_eq!(
            part(MENU_END, ""),
            Part {
                begins: false,
                ends: true,
                rows: vec![]
            }
        );
        let odd = &part(0, "1\t1\t8\ta\0\tx\0y\u{1b}z\n").rows[0];
        assert_eq!((odd.keys.as_str(), odd.title.as_str()), ("⌘a ", "x y z"));
        for (modifiers, key, expected) in [
            (COMMAND, "N", "⌘N"),
            (COMMAND | SHIFT | OPTION | CONTROL, "E", "⌃⌥⇧⌘E"),
            (OPTION, "#36", "⌥↩"),
            (0, "#96", "F5"),
            (COMMAND, "#999", ""),
            (0, "", ""),
            (COMMAND, "#", "⌘#"),
        ] {
            assert_eq!(keys(modifiers, key), expected);
        }
    }

    #[test]
    fn a_list_has_an_end() {
        let mut menu = opened();
        let count = menu.items.len();
        assert!(!menu.add(part(0, "1\t1\t0\t\tLate\n")));
        assert_eq!(menu.items.len(), count);
        menu.open();
        assert!(menu.add(part(MENU_BEGIN, "")));
        let many = "1\t1\t0\t\tx\n".repeat(1500);
        for _ in 0..7 {
            menu.add(part(0, &many));
        }
        assert_eq!(menu.items.len(), MOST as usize);
    }

    #[test]
    fn finds_commands() {
        let mut menu = opened();
        // What can't be used right now comes last.
        let all = [
            "關於 App",
            "設定…",
            "New",
            "Save As…",
            "notes.txt",
            "Show Saved",
            "Print…",
        ];
        assert_eq!(titles(&menu), all);
        for (typed, expected) in [
            ("save", &["Save As…", "Show Saved"][..]),
            ("AS sa", &["Save As…"]),
            ("設", &["設定…"]),
            ("recent", &["notes.txt"]),
            ("file n", &["New", "notes.txt", "Print…"]),
            ("  ", &all),
            ("zzz", &[]),
        ] {
            menu.query.clear();
            menu.insert(typed);
            assert_eq!(titles(&menu), expected, "{typed}");
        }
        assert_eq!(menu.view().unwrap().note, "Nothing found");
        assert_eq!(menu.press(SDLK_RETURN, 0), Outcome::Ignored);
        assert!(menu.is_open());
    }

    #[test]
    fn chooses_by_number_and_remembers() {
        let mut menu = opened();
        menu.insert("sho");
        let view = menu.view().unwrap();
        assert_eq!(
            (view.rows[0].path.as_str(), view.rows[0].keys.as_str()),
            ("View", "⌘↑")
        );
        assert!(view.rows[0].marked && view.rows[0].enabled);
        // The last of eleven rows, counting those that lead to others.
        assert_eq!(menu.press(SDLK_RETURN, 0), Outcome::Chosen(11));
        assert!(!menu.is_open() && menu.view().is_none());
        menu.open();
        assert_eq!(menu.view().unwrap().note, "Reading the menus…");
        menu.add(part(MENU_BEGIN | MENU_END, SAMPLE));
        assert_eq!(titles(&menu)[..2], ["Show Saved", "關於 App"]);
        menu.insert("print");
        assert_eq!(menu.press(SDLK_RETURN, 0), Outcome::Ignored);
        assert_eq!(menu.press(SDLK_ESCAPE, 0), Outcome::Closed);
    }

    #[test]
    fn edits_and_moves() {
        let mut menu = opened();
        assert_eq!(menu.press(SDLK_UP, 0), Outcome::Changed);
        assert_eq!(menu.chosen, 6);
        menu.press(SDLK_DOWN, 0);
        assert_eq!(menu.chosen, 0);
        menu.press(SDLK_PAGEDOWN, 0);
        assert_eq!(menu.chosen, 6);
        menu.insert("open the 檔案\u{7}");
        for (key, held, left) in [
            (SDLK_BACKSPACE, 0, "open the 檔"),
            (SDLK_BACKSPACE, CONTROL, "open the "),
            (SDLK_W, CONTROL, "open "),
            (SDLK_U, CONTROL, ""),
            (SDLK_BACKSPACE, 0, ""),
        ] {
            assert_eq!(menu.press(key, held), Outcome::Changed);
            assert_eq!(menu.query, left);
        }
        // Everything else means nothing here, and never reaches the Mac.
        for (key, held) in [(SDLK_Q, COMMAND), (SDLK_LEFT, 0), (SDLK_RETURN, COMMAND)] {
            assert_eq!(menu.press(key, held), Outcome::Ignored);
        }
        assert_eq!(menu.point(3), Outcome::Changed);
        assert_eq!(menu.point(3), Outcome::Ignored);
        assert_eq!(menu.click(8), Outcome::Ignored);
        assert_eq!(menu.click(2), Outcome::Chosen(5));
    }

    #[test]
    fn long_lists_arrive_in_parts() {
        let rows = |from: usize| -> String {
            let row = |i| format!("1\t1\t0\t\tCommand {i}\n");
            (from..from + 10).map(row).collect()
        };
        let mut menu = Menu::default();
        menu.open();
        menu.close();
        menu.open();
        // An answer to the first question, which nobody looks at anymore.
        assert!(!menu.add(part(MENU_BEGIN, "0\t3\t0\t\tOld\n1\t1\t0\t\tOld one\n")));
        assert!(!menu.add(part(MENU_END, "1\t1\t0\t\tOld two\n")));
        assert!(menu.add(part(MENU_BEGIN, &format!("0\t3\t0\t\tMany\n{}", rows(0)))));
        for _ in 0..12 {
            menu.press(SDLK_DOWN, 0);
        }
        assert_eq!((menu.chosen, menu.top), (2, 0));
        menu.press(SDLK_UP, 0);
        menu.press(SDLK_UP, 0);
        menu.press(SDLK_UP, 0);
        assert_eq!((menu.chosen, menu.top), (9, 1));
        assert!(menu.add(part(MENU_END, &rows(10))));
        // The rows below grow, the chosen one stays.
        assert_eq!(menu.items[menu.found[menu.chosen]].title, "Command 9");
        assert_eq!(
            (menu.view().unwrap().above, menu.view().unwrap().below),
            (true, true)
        );
        assert_eq!(menu.items[15].path, "Many");
        // Slow fingers and those that move sideways.
        for (rows, moved) in [
            (0.5, false),
            (0.4, false),
            (0., false),
            (0.2, true),
            (0.8, false),
        ] {
            assert_eq!(menu.scroll(rows) == Outcome::Changed, moved, "{rows}");
        }
        assert_eq!((menu.top, menu.chosen), (2, 9));
        menu.scroll(4.5);
        assert_eq!(menu.top, 7);
        for _ in 0..30 {
            menu.scroll(1.);
        }
        assert_eq!((menu.top, menu.chosen), (11, 11));
        assert_eq!(menu.scroll(1.), Outcome::Ignored);
        assert_eq!(menu.click(VISIBLE - 1), Outcome::Chosen(21));
        assert!(!menu.add(part(MENU_BEGIN, SAMPLE)));
    }
}
