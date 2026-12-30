use super::{
    keys::{self, Keyboard, Rect},
    menu::VISIBLE,
    style::{Pen, inside, scale},
    system::{
        NAMES,
        canvas::{Image, key_signs},
    },
    typing::Draft,
};
use crate::protocol::Size;
use anyhow::Result;
use omaportal_session::look::{Color, Control};
use std::f64::consts::{FRAC_PI_2 as HALF, PI};

/// In the middle of a window from left to right, and as far down as this says.
fn centered(size: Size, (w, h): (f64, f64), top: impl FnOnce(f64, f64) -> f64) -> Rect {
    let scale = scale(size, (w, h));
    let (w, h) = (w * scale, h * scale);
    let left = (f64::from(size.0) - w) / 2.;
    Rect(left.round(), top(scale, h).round(), w, h)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerKind {
    /// Something on the Mac keeps input from getting there.
    SameApp,
    OtherApp,
    /// A link of the app is open in the browser here.
    Link,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerAction {
    Focus,
    Admit,
    OnMac,
    Dismiss,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Banner {
    pub kind: BannerKind,
    pub hover: Option<BannerAction>,
}
const BANNER_TITLE: f64 = 38.;
const BANNER_ROW: f64 = 34.;

impl Banner {
    fn title(&self) -> &'static str {
        match self.kind {
            BannerKind::SameApp => "Another window in this app is blocking input",
            BannerKind::OtherApp => "Another window over there is blocking input",
            BannerKind::Link => "The link is open in your browser on this computer",
        }
    }
    fn actions(&self) -> &'static [(BannerAction, &'static str)] {
        use BannerAction::*;
        match self.kind {
            BannerKind::SameApp => &[
                (Focus, "Bring forward"),
                (Admit, "Show window"),
                (Dismiss, "Dismiss"),
            ],
            BannerKind::OtherApp => &[(Focus, "Bring forward"), (Dismiss, "Dismiss")],
            BannerKind::Link => &[(OnMac, "Open over there instead"), (Dismiss, "Dismiss")],
        }
    }
    fn size(&self) -> (f64, f64) {
        let width = || {
            let pen = Pen::ruler()?;
            pen.font(12., true);
            let title = pen.width(self.title())? + 36.;
            pen.font(12., false);
            let mut widest: f64 = 0.;
            for (_, label) in self.actions() {
                widest = widest.max(pen.width(label)? + 24.);
            }
            anyhow::Ok(title.max(widest * self.actions().len() as f64))
        };
        let width = width().unwrap_or(400.);
        (width.max(360.).ceil(), BANNER_TITLE + BANNER_ROW)
    }
    /// Its parts share the width, as those of a notification do.
    fn part(&self, width: f64, index: usize) -> Rect {
        let each = width / self.actions().len() as f64;
        Rect(each * index as f64, BANNER_TITLE, each, BANNER_ROW)
    }
    pub fn bounds(&self, size: Size) -> Rect {
        centered(size, self.size(), |scale, _| 10. * scale)
    }
    pub fn contains(&self, size: Size, x: f64, y: f64) -> bool {
        self.bounds(size).contains(x, y)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<BannerAction> {
        let width = self.size().0;
        let (x, y) = inside(self.bounds(size), width, x, y);
        let mut actions = self.actions().iter().enumerate();
        actions.find_map(|(i, (action, _))| self.part(width, i).contains(x, y).then_some(*action))
    }
    #[cfg(test)]
    pub fn center(&self, size: Size, action: BannerAction) -> (f64, f64) {
        let Rect(left, top, w, _) = self.bounds(size);
        let width = self.size().0;
        let index = self.actions().iter().position(|(a, _)| *a == action);
        let Rect(x, y, pw, ph) = self.part(width, index.unwrap());
        let scale = w / width;
        (left + (x + pw / 2.) * scale, top + (y + ph / 2.) * scale)
    }
}

pub fn banner(banner: Banner) -> Result<Image> {
    let (w, h) = banner.size();
    let (surface, pen) = Pen::new(w, h)?;
    let look = pen.look();
    let text = look.popup.text;
    pen.panel(Rect(0., 0., w, h), &look.popup)?;
    pen.font(12., true);
    pen.ink(text);
    pen.write(banner.title(), 18., BANNER_TITLE / 2. + 1.)?;
    pen.font(12., false);
    let edge = f64::from(look.popup.border.width);
    let rule = text.fade(0.18);
    pen.fill(Rect(edge, BANNER_TITLE, w - 2. * edge, 1.), 0., rule)?;
    // Whatever is filled ends where the corners of the panel are.
    pen.outline(
        Rect(edge, edge, w - 2. * edge, h - 2. * edge),
        pen.corner() - edge,
    );
    pen.c.clip();
    for (i, (action, label)) in banner.actions().iter().enumerate() {
        let Rect(x, y, pw, ph) = banner.part(w, i);
        let hot = banner.hover == Some(*action);
        if hot {
            pen.fill(Rect(x, y + 1., pw, ph), 0., look.hot.fill)?;
        }
        if i > 0 {
            pen.fill(Rect(x, y, 1., ph), 0., rule)?;
        }
        // The first one helps, the last one only hides this.
        pen.ink(match i {
            0 => look.strong(),
            _ if hot => text,
            _ => text.fade(0.75),
        });
        pen.center(label, x + pw / 2., y + ph / 2.)?;
    }
    Ok(surface)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Fullscreen,
    Refocus,
    Menu,
    Mute,
    KeyboardToggle,
    Fold,
    Disconnect,
}
use Action::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub app: bool,
    /// It has no sound here, and nothing could be in front of what it shows.
    pub phone: bool,
    /// The Mac can list the app's menus.
    pub menu: bool,
    pub expanded: bool,
    /// The pointer is on its way there. Nothing is in the way of the app else.
    pub near: bool,
    pub muted: bool,
    pub keyboard: bool,
    pub full: bool,
    pub hover: Option<Action>,
}
const ROW: f64 = 38.;
const PADDING: f64 = 5.;
/// With room for a tooltip.
const WIDTH: f64 = 256.;
const HEIGHT: f64 = 304.;
/// From the right edge to the middle of the buttons.
const MIDDLE: f64 = 36.;
const REACH: f64 = 90.;
const ACTIONS: &[Action] = &[
    Refocus,
    Menu,
    Fullscreen,
    Mute,
    KeyboardToggle,
    Fold,
    Disconnect,
];

impl Bar {
    pub fn bounds(size: Size) -> Rect {
        let scale = scale(size, (2. * MIDDLE, HEIGHT));
        let (w, h) = (WIDTH * scale, HEIGHT * scale);
        let top = (f64::from(size.1) - h) / 2.;
        Rect(f64::from(size.0) - w, top, w, h)
    }
    fn actions(&self) -> impl Iterator<Item = Action> {
        let Self {
            app, phone, menu, ..
        } = *self;
        ACTIONS.iter().copied().filter(move |action| match action {
            Refocus => app && !phone,
            Mute => !phone,
            Menu => menu,
            _ => true,
        })
    }
    fn half_height(&self) -> f64 {
        self.actions().count() as f64 * ROW / 2. + PADDING
    }
    /// From the middle of the right edge.
    fn local(size: Size, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = inside(Self::bounds(size), WIDTH, x, y);
        (WIDTH - x, y - HEIGHT / 2.)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<Action> {
        let (dx, dy) = Self::local(size, x, y);
        if !self.expanded {
            return ((0.0..=24.).contains(&dx) && dy.abs() <= 24.).then_some(Fold);
        }
        let half = self.half_height();
        if (dx - MIDDLE).abs() > 24. || dy.abs() > half {
            return None;
        }
        let row = ((dy + half - PADDING) / ROW) as usize;
        self.actions().nth(row).or(Some(Disconnect))
    }
    /// Whether somebody may be looking for it.
    pub fn reached(size: Size, x: f64, y: f64) -> bool {
        let (dx, dy) = Self::local(size, x, y);
        (0.0..=REACH).contains(&dx) && dy.abs() <= REACH
    }
    pub fn visible(&self) -> bool {
        self.expanded || self.near
    }
    fn on(&self, action: Action) -> bool {
        match action {
            Mute => self.muted,
            KeyboardToggle => self.keyboard,
            _ => false,
        }
    }

    fn tooltip(&self, action: Action) -> (&'static str, &'static str) {
        match action {
            Refocus => ("Bring to the front over there", ""),
            Menu => ("Search menus", "Ctrl+Shift+P"),
            Fullscreen => (
                if self.full {
                    "Exit fullscreen"
                } else {
                    "Enter fullscreen"
                },
                "Ctrl+Shift+Enter",
            ),
            Mute => (
                if self.muted {
                    "Unmute audio"
                } else {
                    "Mute audio"
                },
                "Ctrl+Shift+M",
            ),
            KeyboardToggle => (
                if self.keyboard {
                    "Hide keyboard"
                } else {
                    "Show keyboard"
                },
                "",
            ),
            Disconnect => ("Disconnect", "Ctrl+Shift+Esc"),
            Fold => ("Hide this", ""),
        }
    }
}

/// A composition as it is drawn, next to text of the given height.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftStyle {
    draft: Draft,
    size: i32,
    // Of the whole text.
    width: i32,
}
const DRAFT_MOST: i32 = 480;
const DRAFT_PAD: i32 = 6;
impl DraftStyle {
    pub fn new(draft: Draft, line: f64) -> Self {
        let size = (line * 0.8).clamp(13., 28.) as i32;
        let width = Pen::ruler().and_then(|pen| {
            pen.font(size.into(), false);
            pen.width(&draft.text)
        });
        Self {
            draft,
            size,
            width: width.unwrap_or_default().ceil() as i32,
        }
    }
    fn shown(&self) -> (i32, i32) {
        let width = (self.width + 2 * DRAFT_PAD).min(DRAFT_MOST);
        (width, self.size + 12)
    }
    /// Over the caret, but never outside the window.
    pub fn bounds(&self, Rect(x, y, _, line): Rect, Size(w, h): Size) -> Rect {
        let (width, height) = self.shown();
        let inside = |v: f64, size: i32, limit: i32| v.min(f64::from(limit - size)).max(0.);
        Rect(
            inside(x - f64::from(DRAFT_PAD), width, w).round(),
            inside(y + (line - f64::from(height)) / 2., height, h).round(),
            width.into(),
            height.into(),
        )
    }
}
pub fn draft(style: DraftStyle) -> Result<Image> {
    let (shown, height) = style.shown();
    let (shown, height) = (f64::from(shown), f64::from(height));
    // As large as the text of the app, whatever the size of ours is.
    let (surface, pen) = Pen::unscaled(shown, height)?;
    let DraftStyle { draft, size, width } = &style;
    let (look, pad) = (pen.look(), f64::from(DRAFT_PAD));
    let all = Rect(0., 0., shown, height);
    pen.control(
        all,
        &Control {
            fill: look.background,
            border: look.foreground.fade(0.3).over(look.background),
            width: 1.,
        },
    )?;
    pen.outline(Rect(1., 1., shown - 2., height - 2.), 0.);
    pen.c.clip();
    pen.font((*size).into(), false);
    // The end is where typing goes on.
    let left = pad.min(shown - pad - f64::from(*width));
    let after = |chars: usize| -> Result<f64> {
        let part: String = draft.text.chars().take(chars).collect();
        Ok(left + pen.width(&part)?)
    };
    // fcitx5 keeps the cursor in front to align its candidates.
    if let Some((start, length)) = draft.chosen.filter(|chosen| *chosen != (0, 0)) {
        let (from, to) = (after(start)?, after(start + length)?);
        let color = look.accent.fade(if length > 0 { 0.35 } else { 1. });
        let at = Rect(from, 4., (to - from).max(1.5), height - 8.);
        pen.fill(at, 0., color)?;
    }
    pen.ink(look.foreground);
    pen.write(&draft.text, left, height / 2.)?;
    let line = Rect(left, height - 4.5, f64::from(*width), 1.);
    pen.fill(line, 0., look.accent)?;
    Ok(surface)
}

/// Something to tell while there is no picture, and what can be done about it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Card {
    pub title: String,
    pub hint: String,
    pub note: String,
    pub buttons: Vec<&'static str>,
    pub hover: Option<usize>,
}
const CARD_W: f64 = 480.;
const CARD_EDGE: f64 = 20.;
const CARD_LINE: f64 = 19.;
const BUTTON_H: f64 = 34.;

/// Where everything on a card is.
struct Plan {
    height: f64,
    title: String,
    hint: Vec<String>,
    /// The line in the middle of the note.
    note: f64,
    buttons: Vec<Rect>,
}

impl Card {
    fn plan(&self) -> Result<Plan> {
        let pen = Pen::ruler()?;
        let room = CARD_W - 2. * CARD_EDGE;
        pen.font(14., true);
        let title = pen.fitted(&self.title, room)?;
        pen.font(12., false);
        let hint = pen.wrap(&self.hint, room, 5)?;
        let mut top = CARD_EDGE + 32. + CARD_LINE * hint.len() as f64;
        // From the right, the last one first.
        let mut buttons = vec![];
        let mut right = CARD_W - CARD_EDGE;
        for label in self.buttons.iter().rev() {
            let width = (pen.width(label)? + 28.).max(88.).ceil();
            buttons.push((right - width, width));
            right -= width + 10.;
        }
        buttons.reverse();
        // Next to them, if there is room.
        pen.font(11., false);
        let beside = pen.width(&self.note)? <= right - CARD_EDGE;
        let note = if beside {
            top + 14. + BUTTON_H / 2.
        } else {
            top += CARD_LINE + 4.;
            top - CARD_LINE / 2.
        };
        top += 14.;
        let button = |(x, width)| Rect(x, top, width, BUTTON_H);
        Ok(Plan {
            height: top + BUTTON_H + CARD_EDGE,
            title,
            hint,
            note,
            buttons: buttons.into_iter().map(button).collect(),
        })
    }
    fn place(size: Size, plan: &Plan) -> Rect {
        let middle = |_, h| (f64::from(size.1) - h) / 2.;
        centered(size, (CARD_W, plan.height), middle)
    }
    /// In the middle, and smaller in a small window.
    pub fn bounds(&self, size: Size) -> Result<Rect> {
        Ok(Self::place(size, &self.plan()?))
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<usize> {
        let plan = self.plan().ok()?;
        let (x, y) = inside(Self::place(size, &plan), CARD_W, x, y);
        plan.buttons.iter().position(|button| button.contains(x, y))
    }
    #[cfg(test)]
    pub fn center(&self, size: Size, button: usize) -> (f64, f64) {
        let plan = self.plan().unwrap();
        let Rect(left, top, w, _) = Self::place(size, &plan);
        let Rect(x, y, bw, bh) = plan.buttons[button];
        let scale = w / CARD_W;
        (left + (x + bw / 2.) * scale, top + (y + bh / 2.) * scale)
    }
}

pub fn card(card: Card) -> Result<Image> {
    let plan = card.plan()?;
    let (surface, pen) = Pen::new(CARD_W, plan.height)?;
    let look = pen.look();
    let text = look.popup.text;
    pen.panel(Rect(0., 0., CARD_W, plan.height), &look.popup)?;
    pen.font(14., true);
    pen.ink(text);
    pen.write(&plan.title, CARD_EDGE, CARD_EDGE + 9.)?;
    pen.font(12., false);
    pen.ink(text.fade(0.75));
    for (i, line) in plan.hint.iter().enumerate() {
        let middle = CARD_EDGE + 34. + CARD_LINE * i as f64;
        pen.write(line, CARD_EDGE, middle)?;
    }
    for (i, (label, rect)) in card.buttons.iter().zip(&plan.buttons).enumerate() {
        // The first one helps, the other gives up. Enter is for the first.
        let helps = i == 0 && card.buttons.len() > 1;
        let hot = card.hover == Some(i);
        let (button, text) = match (helps, hot) {
            (true, _) => look.main(hot),
            (false, true) => (look.hot, text),
            (false, false) => (look.normal, text),
        };
        pen.control(*rect, &button)?;
        pen.ink(text);
        pen.center(label, rect.0 + rect.2 / 2., rect.1 + rect.3 / 2.)?;
    }
    pen.font(11., false);
    pen.ink(text.fade(0.55));
    pen.write(&card.note, CARD_EDGE, plan.note)?;
    Ok(surface)
}

/// A command in a menu of the Mac app, or a window to pick.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Row {
    pub title: String,
    /// The menus that lead there, or the app.
    pub path: String,
    pub keys: String,
    pub enabled: bool,
    pub marked: bool,
}
/// The search through all of them.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct List {
    pub placeholder: &'static str,
    pub query: String,
    pub draft: Draft,
    pub rows: Vec<Row>,
    pub chosen: usize,
    /// There are more before or after these.
    pub above: bool,
    pub below: bool,
    pub note: &'static str,
    /// Where all of this is.
    pub place: String,
}
pub const LIST_W: f64 = 640.;
const LIST_ROW: f64 = 34.;
const FIELD_H: f64 = 50.;
const LIST_EDGE: f64 = 8.;
const LIST_H: f64 = list_height(VISIBLE);
const FIELD_LEFT: f64 = 20.;
const FIELD_SIZE: f64 = 16.;

pub const fn list_height(rows: usize) -> f64 {
    let rows = if rows == 0 { 1 } else { rows };
    FIELD_H + rows as f64 * LIST_ROW + LIST_EDGE
}

impl List {
    pub fn bounds(size: Size) -> Rect {
        // A little above the middle, so that the first rows are where one looks.
        let top = |_, h| (f64::from(size.1) - h) * 0.3;
        centered(size, (LIST_W, LIST_H), top)
    }
    pub fn contains(&self, size: Size, x: f64, y: f64) -> bool {
        let (x, y) = inside(Self::bounds(size), LIST_W, x, y);
        Rect(0., 0., LIST_W, list_height(self.rows.len())).contains(x, y)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<usize> {
        let (x, y) = inside(Self::bounds(size), LIST_W, x, y);
        self.row_at(x, y)
    }
    /// In its own units.
    pub fn row_at(&self, x: f64, y: f64) -> Option<usize> {
        let row = (y - FIELD_H) / LIST_ROW;
        ((0.0..LIST_W).contains(&x) && row >= 0.)
            .then_some(row as usize)
            .filter(|row| *row < self.rows.len())
    }
    fn typed(&self, pen: &Pen, text: &str) -> Result<f64> {
        pen.font(FIELD_SIZE, false);
        pen.width(text)
    }
    fn room(&self, pen: &Pen) -> Result<f64> {
        pen.font(11., false);
        let place = pen.width(&self.place)?;
        let taken = if place > 0. { place + 20. } else { 0. };
        Ok(LIST_W - 2. * FIELD_LEFT - taken)
    }
    /// Where typing goes on, for the input method's candidates.
    pub fn caret(&self, bounds: Rect) -> Rect {
        let scale = bounds.2 / LIST_W;
        let at = Pen::ruler().and_then(|pen| {
            let room = self.room(&pen)?;
            Ok(self.typed(&pen, &self.query)?.min(room))
        });
        Rect(
            bounds.0 + (FIELD_LEFT + at.unwrap_or_default()) * scale,
            bounds.1 + (FIELD_H / 2. - 11.) * scale,
            1.,
            22. * scale,
        )
    }
    fn draw_field(&self, pen: &Pen) -> Result<()> {
        let (look, middle) = (pen.look(), FIELD_H / 2. + 1.);
        let text = look.menu.text;
        let room = self.room(pen)?;
        pen.font(11., false);
        pen.ink(text.fade(0.5));
        let place = LIST_W - FIELD_LEFT - pen.width(&self.place)?;
        pen.write(&self.place, place, middle)?;

        // The end of a long text is where typing goes on.
        let all = format!("{}{}", self.query, self.draft.text);
        let left = FIELD_LEFT + (room - self.typed(pen, &all)?).min(0.);
        pen.c.save()?;
        pen.outline(Rect(FIELD_LEFT - 2., 0., room + 4., FIELD_H), 0.);
        pen.c.clip();
        let before = |chars: usize| -> Result<f64> {
            let part: String = self.draft.text.chars().take(chars).collect();
            Ok(left + self.typed(pen, &(self.query.clone() + &part))?)
        };
        let drafted = self.draft.text.chars().count();
        let at = match self.draft.chosen {
            Some((start, length)) if length > 0 => {
                let (from, to) = (before(start)?, before(start + length)?);
                let chosen = Rect(from, middle - 11., to - from, 22.);
                pen.fill(chosen, 0., look.accent.fade(0.35))?;
                start + length
            }
            _ => drafted,
        };
        pen.font(FIELD_SIZE, false);
        if all.is_empty() {
            pen.ink(text.fade(0.55));
            pen.write(self.placeholder, FIELD_LEFT + 4., middle)?;
        } else {
            pen.ink(text);
            pen.write(&all, left, middle)?;
        }
        if drafted > 0 {
            let from = before(0)?;
            let line = Rect(from, middle + 11., before(drafted)? - from, 1.);
            pen.fill(line, 0., look.accent)?;
        }
        let caret = Rect(before(at)?, middle - 11., 2., 22.);
        pen.fill(caret, 0., look.accent)?;
        pen.c.restore()?;
        Ok(())
    }
    fn draw_row(&self, pen: &Pen, row: &Row, top: f64, chosen: bool) -> Result<()> {
        let (look, middle) = (pen.look(), top + LIST_ROW / 2.);
        let dim = if row.enabled { 1. } else { 0.5 };
        let text = |bright: f32| pen.ink(look.menu.text.fade(bright * dim));
        if chosen {
            let at = Rect(LIST_EDGE, top, LIST_W - 2. * LIST_EDGE, LIST_ROW);
            pen.fill(at, look.corner(6.).into(), look.selected.fade(dim))?;
        }
        // From the right: how to do this without looking for it.
        pen.font(12., false);
        text(if chosen { 0.9 } else { 0.6 });
        let mut right = LIST_W - FIELD_LEFT;
        let signs = key_signs(&look.font);
        for part in key_parts(&row.keys, signs).iter().rev() {
            right -= pen.width(part)?;
            pen.write(part, right, middle)?;
            // Some fonts draw signs wider than they say.
            right -= if signs { 3. } else { 0. };
        }
        if !row.keys.is_empty() {
            right -= 13.;
        }
        pen.font(13., false);
        if chosen {
            pen.ink(look.selected_text.fade(dim));
        } else {
            text(1.);
        }
        let room = right - FIELD_LEFT - if row.marked { 20. } else { 0. };
        let title = pen.fitted(&row.title, room.max(60.))?;
        let mut end = pen.write(&title, FIELD_LEFT, middle)?;
        if row.marked {
            pen.ink(look.accent.fade(dim));
            pen.c.set_line_width(1.6);
            pen.c.move_to(end + 9., middle);
            pen.c.line_to(end + 12.5, middle + 3.5);
            pen.c.line_to(end + 18.5, middle - 4.);
            pen.c.stroke()?;
            end += 20.;
        }
        end += 14.;
        if right - end > 60. {
            text(if chosen { 0.7 } else { 0.5 });
            pen.font(11., false);
            pen.write(&pen.fitted(&row.path, right - end)?, end, middle)?;
        }
        Ok(())
    }
    fn draw(&self, pen: &Pen) -> Result<()> {
        self.draw_field(pen)?;
        let text = pen.look().menu.text;
        if !self.note.is_empty() {
            pen.ink(text.fade(0.6));
            pen.font(12., false);
            pen.write(self.note, FIELD_LEFT, FIELD_H + LIST_ROW / 2.)?;
        }
        for (i, row) in self.rows.iter().enumerate() {
            let top = FIELD_H + LIST_ROW * i as f64;
            self.draw_row(pen, row, top, i == self.chosen)?;
        }
        // Something half hidden tells that there is more.
        let end = FIELD_H + LIST_ROW * self.rows.len() as f64;
        for (more, y) in [(self.above, FIELD_H - 4.), (self.below, end + 2.)] {
            if more {
                let at = Rect(LIST_W / 2. - 14., y, 28., 2.);
                pen.fill(at, 1., text.fade(0.3))?;
            }
        }
        Ok(())
    }
}

/// Over the picture of an app.
pub fn list(list: List) -> Result<Image> {
    let (surface, pen) = Pen::new(LIST_W, LIST_H)?;
    let shown = Rect(0., 0., LIST_W, list_height(list.rows.len()));
    pen.panel(shown, &pen.look().menu)?;
    list.draw(&pen)?;
    Ok(surface)
}
/// In a window of its own, which the desktop has given a border.
pub fn full_list(list: &List, height: f64) -> Result<Image> {
    let (surface, pen) = Pen::new(LIST_W, height)?;
    pen.ink(Color {
        alpha: 1.,
        ..pen.look().menu.background
    });
    pen.c.paint()?;
    list.draw(&pen)?;
    Ok(surface)
}

// The signs come from a font that has them all. Without one, words have to do.
fn key_parts(keys: &str, signs: bool) -> Vec<String> {
    let mut rest = keys;
    let mut parts = vec![];
    while let Some(sign) = rest
        .chars()
        .next()
        .filter(|c| "⌃⌥⇧⌘".contains(*c) && rest.chars().count() > 1)
    {
        let [control, option, shift, command] = NAMES;
        let name = match sign {
            '⌃' => control,
            '⌥' => option,
            '⇧' => shift,
            _ => command,
        };
        parts.push(if signs { sign.into() } else { name.into() });
        rest = &rest[sign.len_utf8()..];
    }
    let key = match rest {
        "↩" | "⌤" if !signs => "Enter",
        "⇥" if !signs => "Tab",
        "⌫" if !signs => "Backspace",
        "⌦" if !signs => "Delete",
        "⎋" if !signs => "Esc",
        "⇞" if !signs => "PgUp",
        "⇟" if !signs => "PgDn",
        "↖" if !signs => "Home",
        "↘" if !signs => "End",
        key => key,
    };
    parts.push(key.into());
    parts
}

const NOTICE_HINT: &str = "Ctrl+Shift+Esc to disconnect";
const NOTICE_H: f64 = 58.;

fn notice_width(notice: &str) -> f64 {
    let width = || {
        let pen = Pen::ruler()?;
        pen.font(13., true);
        let first = pen.width(notice)?;
        pen.font(11., false);
        anyhow::Ok(first.max(pen.width(NOTICE_HINT)?))
    };
    (width().unwrap_or(260.) + 40.).ceil()
}
pub fn notice_bounds(notice: &str, size: Size) -> Rect {
    centered(size, (notice_width(notice), NOTICE_H), |scale, _| {
        10. * scale
    })
}
pub fn notice(notice: &'static str) -> Result<Image> {
    let width = notice_width(notice);
    let (surface, pen) = Pen::new(width, NOTICE_H)?;
    let popup = &pen.look().popup;
    pen.panel(Rect(0., 0., width, NOTICE_H), popup)?;
    pen.font(13., true);
    pen.ink(popup.text);
    pen.center(notice, width / 2., 21.)?;
    pen.font(11., false);
    pen.ink(popup.text.fade(0.6));
    pen.center(NOTICE_HINT, width / 2., 40.)?;
    Ok(surface)
}

pub fn keyboard(k: Keyboard) -> Result<Image> {
    let (surface, pen) = Pen::new(keys::WIDTH, keys::HEIGHT)?;
    let look = pen.look();
    let text = look.popup.text;
    pen.panel(Rect(0., 0., keys::WIDTH, keys::HEIGHT), &look.popup)?;
    pen.font(12., false);
    pen.ink(text.fade(0.6));
    pen.write("US keyboard", 20., 25.)?;
    for key in keys::layout() {
        let hover = k.hover == Some(key.cap);
        let label = k.label(key);
        let Rect(x, y, w, h) = key.rect;
        let single = label.chars().count() == 1;
        let down = k.active(key.cap) || (hover && k.pressed == k.hover);
        let fill = match () {
            _ if down => look.accent,
            _ if hover => text.fade(0.2),
            _ if single => text.fade(0.1),
            _ => text.fade(0.05),
        };
        pen.fill(key.rect, look.corner(6.).into(), fill)?;
        pen.ink(if down {
            look.text_on(look.accent)
        } else {
            text
        });
        let (x, y) = (x + w / 2., y + h / 2.);
        let angle = match label {
            "↑" => -HALF,
            "↓" => HALF,
            "←" => PI,
            "→" => 0.,
            _ => {
                pen.font(if single { 17. } else { 12. }, false);
                pen.center(label, x, y)?;
                continue;
            }
        };
        let c = &pen.c;
        c.save()?;
        c.translate(x, y);
        c.rotate(angle);
        c.set_line_width(1.6);
        c.move_to(-6., 0.);
        c.line_to(6., 0.);
        c.move_to(1., -5.);
        c.line_to(6., 0.);
        c.line_to(1., 5.);
        c.stroke()?;
        c.restore()?;
    }
    Ok(surface)
}

pub fn toolbar(bar: Bar) -> Result<Image> {
    let (surface, pen) = Pen::new(WIDTH, HEIGHT)?;
    let (c, look) = (&pen.c, pen.look());
    if !bar.expanded {
        // The rest of it is outside of the window.
        pen.panel(Rect(WIDTH - 20., HEIGHT / 2. - 22., 60., 44.), &look.popup)?;
        c.translate(WIDTH - 9., HEIGHT / 2.);
        c.scale(-1., 1.);
        icon(&pen, bar, Fold)?;
        return Ok(surface);
    }
    let half = bar.half_height();
    let (left, top) = (WIDTH - MIDDLE - 24., HEIGHT / 2. - half);
    pen.panel(Rect(left, top, 48., 2. * half), &look.popup)?;
    for (i, action) in bar.actions().enumerate() {
        let middle = top + PADDING + ROW * (i as f64 + 0.5);
        // What is about this window, and what is about the connection.
        if action == Fold {
            let line = Rect(left + 12., middle - ROW / 2. - 0.5, 24., 1.);
            pen.fill(line, 0., look.popup.text.fade(0.18))?;
        }
        let at = Rect(left + 7., middle - 16., 34., 32.);
        if bar.on(action) {
            pen.control(at, &look.chosen)?;
        }
        if bar.hover == Some(action) {
            pen.control(at, &hovered(&pen, action))?;
            tooltip(&pen, bar, action, left - 8., middle)?;
        }
        c.save()?;
        c.translate(WIDTH - MIDDLE, middle);
        icon(&pen, bar, action)?;
        c.restore()?;
    }
    Ok(surface)
}

fn hovered(pen: &Pen, action: Action) -> Control {
    let look = pen.look();
    if action != Disconnect {
        return look.hot;
    }
    Control {
        fill: look.alarm().fade(0.16),
        border: look.alarm().fade(0.5),
        width: look.hot.width,
    }
}

fn tooltip(pen: &Pen, bar: Bar, action: Action, right: f64, middle: f64) -> Result<()> {
    let (label, shortcut) = bar.tooltip(action);
    let text = pen.look().popup.text;
    pen.font(11., false);
    let below = pen.width(shortcut)?;
    pen.font(12., false);
    let width = pen.width(label)?.max(below) + 24.;
    let height = if shortcut.is_empty() { 30. } else { 46. };
    // The first and the last one have less room.
    let top = (middle - height / 2.).clamp(0., HEIGHT - height);
    let left = right - width;
    pen.panel(Rect(left, top, width, height), &pen.look().popup)?;
    pen.ink(text);
    pen.write(label, left + 12., top + 15.)?;
    pen.font(11., false);
    pen.ink(text.fade(0.6));
    pen.write(shortcut, left + 12., top + 31.)?;
    Ok(())
}

fn icon(pen: &Pen, bar: Bar, action: Action) -> Result<()> {
    let (c, look) = (&pen.c, pen.look());
    let hover = bar.hover == Some(action);
    c.new_path();
    c.set_line_width(1.7);
    pen.ink(match action {
        Disconnect if hover => look.alarm(),
        _ if bar.on(action) => look.strong(),
        _ if hover => look.popup.text,
        _ => look.popup.text.fade(0.8),
    });
    match action {
        Fullscreen => {
            for _ in 0..4 {
                let n = if bar.full { 3. } else { 8. };
                c.move_to(8., 3.);
                c.line_to(n, n);
                c.line_to(3., 8.);
                c.rotate(HALF);
            }
            c.stroke()?;
        }
        Refocus => {
            pen.outline(Rect(-9., -7., 18., 14.), look.corner(2.).into());
            c.stroke()?;
            c.move_to(-9., -3.);
            c.line_to(9., -3.);
            c.stroke()?;
        }
        Menu => {
            c.new_sub_path();
            c.arc(-1.5, -1.5, 6., 0., 2. * PI);
            c.move_to(3., 3.);
            c.line_to(8.5, 8.5);
            c.stroke()?;
        }
        Mute => {
            c.move_to(-9., -3.);
            for (x, y) in [(-5., -3.), (0., -7.5), (0., 7.5), (-5., 3.), (-9., 3.)] {
                c.line_to(x, y)
            }
            c.close_path();
            c.stroke()?;
            if bar.muted {
                c.move_to(4., -3.);
                c.line_to(10., 3.);
                c.move_to(10., -3.);
                c.line_to(4., 3.);
            } else {
                for r in [5., 9.] {
                    c.new_sub_path();
                    c.arc(0., 0., r, -0.75, 0.75);
                }
            }
            c.stroke()?;
        }
        KeyboardToggle => {
            pen.outline(Rect(-10., -7., 20., 14.), look.corner(3.).into());
            c.stroke()?;
            for y in [-4., 0.] {
                for x in [-6., -2., 2., 6.] {
                    c.rectangle(x - 1., y, 2., 2.);
                }
            }
            c.rectangle(-5., 3., 10., 1.5);
            c.fill()?;
        }
        Disconnect => {
            c.new_sub_path();
            c.arc(0., 0., 8., -0.87, PI + 0.87);
            c.move_to(0., -9.);
            c.line_to(0., -1.);
            c.stroke()?;
        }
        Fold => {
            c.move_to(-2.5, -5.);
            c.line_to(2.5, 0.);
            c.line_to(-2.5, 5.);
            c.stroke()?;
        }
    }
    Ok(())
}

/// What hangs on the pointer while files are dragged out of the window. Pale
/// until they are here.
pub fn dragged(label: &str, ready: bool) -> Result<Image> {
    // Beside the pointer, not under it.
    const LEFT: f64 = 16.;
    const TOP: f64 = 12.;
    const HIGH: f64 = 32.;
    let pen = Pen::ruler()?;
    pen.font(12., false);
    let label = pen.fitted(label, 280.)?;
    let width = pen.width(&label)?.ceil() + 46.;
    let (surface, pen) = Pen::doubled(LEFT + width, TOP + HIGH)?;
    let look = pen.look();
    pen.panel(Rect(LEFT, TOP, width, HIGH), &look.popup)?;
    let middle = TOP + HIGH / 2.;
    let bright = if ready { 1. } else { 0.45 };
    // A sheet of paper with a folded corner.
    pen.ink(look.accent.fade(bright));
    let c = &pen.c;
    c.set_line_width(1.4);
    c.new_path();
    c.move_to(LEFT + 18., middle - 6.5);
    c.line_to(LEFT + 13., middle - 6.5);
    c.line_to(LEFT + 13., middle + 6.5);
    c.line_to(LEFT + 23., middle + 6.5);
    c.line_to(LEFT + 23., middle - 1.5);
    c.line_to(LEFT + 18., middle - 6.5);
    c.line_to(LEFT + 18., middle - 1.5);
    c.line_to(LEFT + 23., middle - 1.5);
    c.stroke()?;
    pen.ink(look.popup.text.fade(bright));
    pen.font(12., false);
    pen.write(&label, LEFT + 32., middle)?;
    Ok(surface)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::style::wear;
    use omaportal_session::look::Look;

    /// Ordinary text, and larger one.
    fn at_each_size(check: impl Fn(f64) -> Result<()>) -> Result<()> {
        for scale in [1., 1.5] {
            wear(Look {
                scale: scale as f32,
                ..Look::default()
            });
            check(scale)?;
        }
        Ok(())
    }
    fn fits(Rect(x, y, w, h): Rect, size: Size) -> bool {
        // Whole units, so that half of one may be missing.
        x >= -0.5 && y >= -0.5 && x + w <= size.0 as f64 + 1. && y + h <= size.1 as f64 + 1.
    }

    #[test]
    fn toolbar_rows() {
        let size = Size(1200, 800);
        let phone = [Fullscreen, KeyboardToggle, Fold, Disconnect];
        for (app, phone, menu, top, rows) in [
            (
                false,
                false,
                false,
                300,
                &[Fullscreen, Mute, KeyboardToggle, Fold, Disconnect][..],
            ),
            (false, false, true, 281, &ACTIONS[1..]),
            (true, false, true, 262, ACTIONS),
            (true, true, false, 319, &phone),
        ] {
            let bar = Bar {
                app,
                phone,
                menu,
                expanded: true,
                near: false,
                muted: false,
                keyboard: false,
                full: false,
                hover: None,
            };
            for y in 0..800 {
                let expected = if (top..=800 - top).contains(&y) {
                    let row = ((y - top - 5) / 38) as usize;
                    Some(rows[row.min(rows.len() - 1)])
                } else {
                    None
                };
                assert_eq!(bar.hit(size, 1164., y as f64), expected);
            }
        }
    }

    #[test]
    fn toolbar_waits_for_the_pointer() -> Result<()> {
        let size = Size(1200, 800);
        let mut bar = Bar {
            app: true,
            phone: false,
            menu: true,
            expanded: false,
            near: false,
            muted: true,
            keyboard: true,
            full: true,
            hover: None,
        };
        assert!(!bar.visible());
        at_each_size(|scale| {
            // It appears before a click could hit it.
            for (dx, dy) in [(1., 0.), (24., 24.), (24., -24.)] {
                let (x, y) = (1200. - dx * scale, 400. + dy * scale);
                assert_eq!(bar.hit(size, x, y), Some(Fold));
                assert!(Bar::reached(size, x, y));
            }
            assert!(Bar::reached(size, 1200. - 80. * scale, 400.));
            assert!(!Bar::reached(size, 1200. - 100. * scale, 400.));
            assert!(!Bar::reached(size, 1190., 400. - 100. * scale));
            assert_eq!(bar.hit(size, 1190., 400. - 40. * scale), None);
            Ok(())
        })?;
        bar.near = true;
        assert!(bar.visible());
        bar.expanded = true;
        for action in ACTIONS {
            bar.hover = Some(*action);
            assert_eq!(toolbar(bar)?.width(), 2 * 384);
        }
        // All of it is in a small window, too.
        let small = Size(300, 200);
        assert!(fits(Bar::bounds(small), small));
        assert_eq!(bar.hit(small, 276., 100.), Some(Mute));
        Ok(())
    }

    #[test]
    fn banner_hits_and_renders() -> Result<()> {
        use BannerAction::*;
        at_each_size(|_| {
            for (kind, actions) in [
                (BannerKind::SameApp, &[Focus, Admit, Dismiss][..]),
                (BannerKind::OtherApp, &[Focus, Dismiss]),
                (BannerKind::Link, &[OnMac, Dismiss]),
            ] {
                for size in [Size(1200, 800), Size(320, 200)] {
                    let mut shown = Banner { kind, hover: None };
                    let Rect(x, y, w, _) = shown.bounds(size);
                    assert!(fits(shown.bounds(size), size));
                    assert!(shown.contains(size, x + 9., y + 9.));
                    assert!(!shown.contains(size, x - 2., y + 9.));
                    assert_eq!(shown.hit(size, x + w / 2., y + 4.), None);
                    for action in actions {
                        let (x, y) = shown.center(size, *action);
                        assert_eq!(shown.hit(size, x, y), Some(*action));
                        shown.hover = Some(*action);
                        assert!(banner(shown)?.width() > 700);
                    }
                }
            }
            Ok(())
        })
    }

    #[test]
    fn a_list_fits_its_window() -> Result<()> {
        let row = |title: &str| Row {
            title: title.into(),
            path: "檔案 › 輸出".into(),
            keys: "⇧⌘S".into(),
            enabled: true,
            marked: true,
        };
        at_each_size(|_| {
            let mut shown = List {
                query: "存".into(),
                rows: vec![row("儲存為…"), row(&"Very long ".repeat(40)), row("")],
                above: true,
                below: true,
                note: "note",
                ..List::default()
            };
            for size in [Size(1200, 800), Size(300, 200)] {
                let bounds = List::bounds(size);
                assert!(fits(bounds, size));
                let Rect(x, y, w, _) = bounds;
                let scale = w / LIST_W;
                let at = |inside: f64| y + inside * scale;
                let middle = x + w / 2.;
                assert_eq!(shown.hit(size, middle, at(20.)), None);
                assert_eq!(shown.hit(size, middle, at(FIELD_H + 2.)), Some(0));
                let third = at(FIELD_H + 2.5 * LIST_ROW);
                assert_eq!(shown.hit(size, middle, third), Some(2));
                let after = at(FIELD_H + 3.5 * LIST_ROW);
                assert_eq!(shown.hit(size, middle, after), None);
                assert!(shown.contains(size, middle, at(20.)));
                assert!(!shown.contains(size, middle, after));
                assert_eq!(shown.hit(size, x - 1., at(FIELD_H + 2.)), None);
                let caret = shown.caret(bounds);
                assert!(caret.0 > x + FIELD_LEFT * scale && caret.0 < x + w);
            }
            let bounds = List::bounds(Size(1200, 800));
            let short = shown.caret(bounds).0;
            shown.query = "a long search ".repeat(20);
            let long = shown.caret(bounds).0;
            assert!(long > short && long < bounds.0 + bounds.2);
            shown.place = "studio".into();
            assert!(shown.caret(bounds).0 < long);
            shown.draft.text = "嘸蝦米".into();
            for chosen in [None, Some((0, 0)), Some((1, 1)), Some((9, 9))] {
                shown.draft.chosen = chosen;
                assert!(list(shown.clone())?.width() >= 2 * LIST_W as i32);
                full_list(&shown, 300.)?;
            }
            Ok(())
        })?;
        let names = NAMES.concat() + "E";
        assert_eq!(key_parts("⌃⌥⇧⌘E", false).concat(), names);
        assert_eq!(key_parts("⌥↩", false), ["Alt+", "Enter"]);
        assert_eq!(key_parts("⇧⌘S", true), ["⇧", "⌘", "S"]);
        assert_eq!(key_parts("⌘", true), ["⌘"]);
        assert_eq!(key_parts("", true), [""]);
        Ok(())
    }

    #[test]
    fn a_card_fits_its_window_and_its_text() -> Result<()> {
        at_each_size(|scale| {
            let mut shown = Card {
                title: "M5 doesn’t answer".into(),
                hint: "It may be asleep, off or in another network.".into(),
                buttons: vec!["Try again", "Close"],
                note: "Trying again in 5 s".into(),
                ..Card::default()
            };
            let short = card(shown.clone())?.height();
            for size in [Size(1200, 800), Size(230, 400), Size(900, 100)] {
                let bounds = shown.bounds(size)?;
                assert!(fits(bounds, size));
                for button in 0..2 {
                    let (x, y) = shown.center(size, button);
                    assert_eq!(shown.hit(size, x, y), Some(button));
                }
                assert_eq!(shown.hit(size, bounds.0 + 1., bounds.1 + 1.), None);
            }
            // The last button stays where it is, whatever the others say.
            let size = Size(1200, 800);
            let close = shown.center(size, 1);
            shown.buttons[0] = "Do something about it";
            assert_eq!(shown.center(size, 1), close);
            // A long note or hint gets a place of its own.
            shown.note = "Continues by itself after all of that.".into();
            shown.buttons[0] = "Do everything that helps with it";
            assert!(card(shown.clone())?.height() > short);
            shown.hint = "Something long about it. ".repeat(30);
            let tall = shown.bounds(size)?;
            assert!(fits(tall, size) && tall.3 > 200. * scale);
            for hover in [None, Some(0), Some(1)] {
                shown.hover = hover;
                card(shown.clone())?;
            }
            Ok(())
        })
    }

    #[test]
    fn small_things_fit_their_text() -> Result<()> {
        at_each_size(|scale| {
            let size = Size(1200, 800);
            for text in ["Captured", "The desktop keeps some of its shortcuts"] {
                let Rect(x, _, w, _) = notice_bounds(text, size);
                assert!((x + w / 2. - 600.).abs() < 1. && w > 150. * scale);
                assert_eq!(notice(text)?.width(), (w * 2.).ceil() as i32);
            }
            let short = dragged("a.txt", true)?.width();
            let long = dragged(&"備忘錄 ".repeat(40), false)?;
            assert!(long.width() > short && long.width() < (700. * scale) as i32);
            // Text of the app doesn't grow with ours.
            let typed = |text: &str| Draft {
                text: text.into(),
                chosen: Some((0, 1)),
            };
            let style = DraftStyle::new(typed("嘸蝦米"), 20.);
            let at = style.bounds(Rect(1190., 790., 1., 20.), size);
            assert!(fits(at, size) && at.2 < 80.);
            assert_eq!(draft(style)?.height(), 2 * at.3 as i32);
            let style = DraftStyle::new(typed(&"嘸蝦米".repeat(30)), 20.);
            assert_eq!(draft(style)?.width(), 2 * DRAFT_MOST);
            Ok(())
        })
    }
}
