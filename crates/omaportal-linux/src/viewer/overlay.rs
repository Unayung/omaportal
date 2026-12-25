use super::{
    fonts::{KEY_SIGNS, family, key_signs},
    keys::{self, Keyboard, Rect},
    menu::VISIBLE,
    typing::Draft,
};
use crate::protocol::Size;
use anyhow::Result;
use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, LineCap, LineJoin};
use std::f64::consts::{FRAC_PI_2 as HALF, PI};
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
const BANNER_W: i32 = 420;
const BANNER_H: i32 = 76;

impl Banner {
    pub fn bounds(Size(w, _): Size) -> Rect {
        Rect(
            (w - BANNER_W) as f64 / 2.,
            10.,
            BANNER_W as f64,
            BANNER_H as f64,
        )
    }
    fn buttons(&self) -> &'static [(BannerAction, &'static str, Rect)] {
        match self.kind {
            BannerKind::SameApp => &[
                (BannerAction::Focus, "Bring forward", Rect(22., 38., 124., 22.)),
                (BannerAction::Admit, "Show window", Rect(154., 38., 124., 22.)),
                (BannerAction::Dismiss, "Dismiss", Rect(286., 38., 112., 22.)),
            ],
            BannerKind::OtherApp => &[
                (BannerAction::Focus, "Bring forward", Rect(76., 38., 136., 22.)),
                (BannerAction::Dismiss, "Dismiss", Rect(220., 38., 124., 22.)),
            ],
            BannerKind::Link => &[
                (BannerAction::OnMac, "Open on the Mac instead", Rect(62., 38., 176., 22.)),
                (BannerAction::Dismiss, "Dismiss", Rect(246., 38., 112., 22.)),
            ],
        }
    }
    fn local(size: Size, x: f64, y: f64) -> (f64, f64) {
        let Rect(bx, by, _, _) = Self::bounds(size);
        (x - bx, y - by)
    }
    pub fn contains(&self, size: Size, x: f64, y: f64) -> bool {
        let (lx, ly) = Self::local(size, x, y);
        (6.0..=414.0).contains(&lx) && (4.0..=68.0).contains(&ly)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<BannerAction> {
        let (lx, ly) = Self::local(size, x, y);
        self.buttons().iter().find_map(|&(action, _, Rect(rx, ry, rw, rh))| {
            ((rx..=rx + rw).contains(&lx) && (ry..=ry + rh).contains(&ly)).then_some(action)
        })
    }
}

pub fn banner(banner: Banner) -> Result<ImageSurface> {
    let (surface, c) = canvas(BANNER_W, BANNER_H)?;
    panel(&c, Rect(6., 4., 408., 64.), 14.)?;
    let title = match banner.kind {
        BannerKind::SameApp => "Another window in this app is blocking input",
        BannerKind::OtherApp => "Another Mac window is blocking input",
        BannerKind::Link => "The link is open in your browser on this computer",
    };
    c.set_source_rgb(0.95, 0.96, 1.);
    legend(&c, title, 210., 22., 13.5)?;
    for &(action, label, rect) in banner.buttons() {
        let hovered = banner.hover == Some(action);
        match action {
            BannerAction::Focus | BannerAction::OnMac => {
                c.set_source_rgba(0.24, 0.50, 0.88, if hovered { 0.55 } else { 0.36 });
            }
            BannerAction::Admit => {
                c.set_source_rgba(1., 1., 1., if hovered { 0.24 } else { 0.14 });
            }
            BannerAction::Dismiss => {
                c.set_source_rgba(1., 1., 1., if hovered { 0.18 } else { 0.08 });
            }
        }
        rounded(&c, rect, 6.);
        c.fill()?;
        c.set_source_rgb(0.95, 0.97, 1.);
        legend(
            &c,
            label,
            rect.0 + rect.2 / 2.,
            rect.1 + rect.3 / 2.,
            12.,
        )?;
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
    /// The Mac can list the app's menus.
    pub menu: bool,
    pub expanded: bool,
    pub muted: bool,
    pub keyboard: bool,
    pub full: bool,
    pub hover: Option<Action>,
}
const ROW: f64 = 38.;
const PADDING: f64 = 5.;
const WIDTH: i32 = 256;
const HEIGHT: i32 = 304;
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
    pub fn bounds(Size(w, h): Size) -> Rect {
        Rect(
            (w - WIDTH) as f64,
            (h - HEIGHT) as f64 / 2.,
            WIDTH as f64,
            HEIGHT as f64,
        )
    }
    fn actions(&self) -> impl Iterator<Item = Action> {
        let Self { app, menu, .. } = *self;
        ACTIONS.iter().copied().filter(move |action| match action {
            Refocus => app,
            Menu => menu,
            _ => true,
        })
    }
    fn half_height(&self) -> f64 {
        self.actions().count() as f64 * ROW / 2. + PADDING
    }
    pub fn hit(&self, Size(w, h): Size, x: f64, y: f64) -> Option<Action> {
        let dy = y - h as f64 / 2.;
        let dx = w as f64 - x;
        if !self.expanded {
            return ((0.0..=24.).contains(&dx) && dy.abs() <= 24.).then_some(Fold);
        }
        let half = self.half_height();
        if (dx - 36.).abs() > 24. || dy.abs() > half {
            return None;
        }
        let row = ((dy + half - PADDING) / ROW) as usize;
        self.actions().nth(row).or(Some(Disconnect))
    }

    fn tooltip(&self, action: Action) -> (&'static str, &'static str) {
        match action {
            Refocus => ("Focus on Mac", ""),
            Menu => ("Search menus", "Ctrl + Shift + P"),
            Fullscreen => (
                if self.full {
                    "Exit fullscreen"
                } else {
                    "Enter fullscreen"
                },
                "Ctrl + Shift + Enter",
            ),
            Mute => (
                if self.muted {
                    "Unmute audio"
                } else {
                    "Mute audio"
                },
                "Ctrl + Shift + M",
            ),
            KeyboardToggle => (
                if self.keyboard {
                    "Hide keyboard"
                } else {
                    "Show keyboard"
                },
                "",
            ),
            Disconnect => ("Disconnect", "Ctrl + Shift + Esc"),
            Fold => ("", ""),
        }
    }
}
pub(super) fn canvas(w: i32, h: i32) -> Result<(ImageSurface, Context)> {
    let surface = ImageSurface::create(Format::ARgb32, w * 2, h * 2)?;
    let c = Context::new(&surface)?;
    c.scale(2., 2.);
    c.set_line_join(LineJoin::Round);
    c.set_line_cap(LineCap::Round);
    c.select_font_face("sans", FontSlant::Normal, FontWeight::Normal);
    Ok((surface, c))
}
pub(super) fn rounded(c: &Context, Rect(x, y, w, h): Rect, r: f64) {
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -HALF, 0.);
    c.arc(x + w - r, y + h - r, r, 0., HALF);
    c.arc(x + r, y + h - r, r, HALF, PI);
    c.arc(x + r, y + r, r, PI, PI + HALF);
    c.close_path()
}
fn panel(c: &Context, b: Rect, r: f64) -> Result<()> {
    let Rect(x, y, w, h) = b;
    for i in 1..=6 {
        let d = i as f64;
        rounded(c, Rect(x - d, y + 2. - d, w + 2. * d, h + 2. * d), r + d);
        c.set_source_rgba(0., 0., 0., 0.035);
        c.fill()?;
    }
    rounded(c, b, r);
    c.set_source_rgba(0.075, 0.085, 0.115, 0.96);
    c.fill_preserve()?;
    c.set_line_width(1.);
    c.set_source_rgba(1., 1., 1., 0.2);
    c.stroke()?;
    Ok(())
}
fn legend(c: &Context, s: &str, x: f64, y: f64, size: f64) -> Result<()> {
    c.set_font_size(size);
    let e = c.text_extents(s)?;
    c.move_to(
        x - e.width() / 2. - e.x_bearing(),
        y - e.height() / 2. - e.y_bearing(),
    );
    c.show_text(s)?;
    Ok(())
}
/// A composition as it is drawn, next to text of the given height.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftStyle {
    draft: Draft,
    size: i32,
    // Of the whole text.
    width: i32,
}
pub const DRAFT_SIZE: (i32, i32) = (480, 48);
const DRAFT_PAD: i32 = 6;
impl DraftStyle {
    pub fn new(draft: Draft, line: f64) -> Self {
        let size = (line * 0.8).clamp(13., 28.) as i32;
        let width = canvas(1, 1).and_then(|(_, c)| {
            draft_font(&c, &draft.text, size);
            Ok(c.text_extents(&draft.text)?.x_advance())
        });
        Self {
            draft,
            size,
            width: width.unwrap_or_default().ceil() as i32,
        }
    }
    fn height(&self) -> i32 {
        self.size + 12
    }
    /// Over the caret, but never outside the window.
    pub fn bounds(&self, Rect(x, y, _, line): Rect, Size(w, h): Size) -> Rect {
        let width = (self.width + 2 * DRAFT_PAD).min(DRAFT_SIZE.0);
        let inside = |v: f64, size: i32, limit: i32| v.min(f64::from(limit - size)).max(0.);
        Rect(
            inside(x - f64::from(DRAFT_PAD), width, w).round(),
            inside(y + (line - f64::from(self.height())) / 2., self.height(), h).round(),
            width.into(),
            self.height().into(),
        )
    }
}
fn draft_font(c: &Context, text: &str, size: i32) {
    c.select_font_face(&family(text), FontSlant::Normal, FontWeight::Normal);
    c.set_font_size(size.into());
}
pub fn draft(style: DraftStyle) -> Result<ImageSurface> {
    let (surface, c) = canvas(DRAFT_SIZE.0, DRAFT_SIZE.1)?;
    let DraftStyle { draft, size, width } = &style;
    let (height, pad) = (f64::from(style.height()), f64::from(DRAFT_PAD));
    let shown = f64::from((width + 2 * DRAFT_PAD).min(DRAFT_SIZE.0));
    rounded(&c, Rect(0.5, 0.5, shown - 1., height - 1.), 5.);
    c.set_source_rgba(0.075, 0.085, 0.115, 0.96);
    c.fill_preserve()?;
    c.set_line_width(1.);
    c.set_source_rgba(1., 1., 1., 0.25);
    c.stroke_preserve()?;
    c.clip();
    draft_font(&c, &draft.text, *size);
    let font = c.font_extents()?;
    // The end is where typing goes on.
    let left = pad.min(shown - pad - f64::from(*width));
    let baseline = (height + font.ascent() - font.descent()) / 2.;
    let after = |chars: usize| -> Result<f64> {
        let part: String = draft.text.chars().take(chars).collect();
        Ok(left + c.text_extents(&part)?.x_advance())
    };
    // fcitx5 keeps the cursor in front to align its candidates.
    if let Some((start, length)) = draft.chosen.filter(|chosen| *chosen != (0, 0)) {
        let (from, to) = (after(start)?, after(start + length)?);
        if length > 0 {
            c.set_source_rgba(0.35, 0.6, 1., 0.45);
        } else {
            c.set_source_rgb(0.58, 0.79, 0.99);
        }
        c.rectangle(from, 4., (to - from).max(1.5), height - 8.);
        c.fill()?;
    }
    c.set_source_rgb(1., 1., 1.);
    c.move_to(left, baseline);
    c.show_text(&draft.text)?;
    c.new_path();
    c.set_source_rgba(1., 1., 1., 0.6);
    c.rectangle(left, height - 4.5, f64::from(*width), 1.);
    c.fill()?;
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
const CARD_W: i32 = 460;
const CARD_H: i32 = 210;
const BUTTON: (f64, f64) = (150., 34.);

impl Card {
    /// In the middle, and smaller in a small window.
    pub fn bounds(Size(w, h): Size) -> Rect {
        let (w, h) = (f64::from(w), f64::from(h));
        let (cw, ch) = (f64::from(CARD_W), f64::from(CARD_H));
        let scale = (w / cw).min(h / ch).min(1.);
        let (cw, ch) = (cw * scale, ch * scale);
        Rect(((w - cw) / 2.).round(), ((h - ch) / 2.).round(), cw, ch)
    }
    fn button(&self, index: usize) -> Rect {
        let (w, h) = BUTTON;
        let step = w + 12.;
        let left = (f64::from(CARD_W) - step * self.buttons.len() as f64 + 12.) / 2.;
        Rect(left + step * index as f64, 124., w, h)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<usize> {
        let Rect(left, top, w, _) = Self::bounds(size);
        let scale = w / f64::from(CARD_W);
        let (x, y) = ((x - left) / scale, (y - top) / scale);
        (0..self.buttons.len()).find(|&i| {
            let Rect(bx, by, bw, bh) = self.button(i);
            (bx..=bx + bw).contains(&x) && (by..=by + bh).contains(&y)
        })
    }
    #[cfg(test)]
    pub fn center(&self, size: Size, button: usize) -> (f64, f64) {
        let Rect(left, top, w, _) = Self::bounds(size);
        let scale = w / f64::from(CARD_W);
        let Rect(x, y, w, h) = self.button(button);
        (left + (x + w / 2.) * scale, top + (y + h / 2.) * scale)
    }
}

// Break between words, or anywhere in a text without spaces.
fn wrap(c: &Context, text: &str, width: f64, rows: usize) -> Result<Vec<String>> {
    let fits = |s: &str| -> Result<bool> { Ok(c.text_extents(s)?.x_advance() <= width) };
    let mut lines = vec![];
    let mut rest = text.trim();
    while !rest.is_empty() {
        if fits(rest)? {
            lines.push(rest.to_owned());
            break;
        }
        let last = lines.len() + 1 == rows;
        let (mut end, mut space) = (0, None);
        for (at, ch) in rest.char_indices() {
            let next = at + ch.len_utf8();
            let line = &rest[..next];
            if !(if last {
                fits(&format!("{line}…"))?
            } else {
                fits(line)?
            }) {
                break;
            }
            if ch == ' ' {
                space = Some(at);
            }
            end = next;
        }
        if last {
            lines.push(format!("{}…", rest[..end].trim_end()));
            break;
        }
        // Even a single character may be too wide. Never loop forever.
        let end = space
            .unwrap_or(end)
            .max(rest.chars().next().map_or(0, char::len_utf8));
        lines.push(rest[..end].trim_end().to_owned());
        rest = rest[end..].trim_start();
    }
    Ok(lines)
}

pub fn card(card: Card) -> Result<ImageSurface> {
    let (surface, c) = canvas(CARD_W, CARD_H)?;
    let (w, h) = (f64::from(CARD_W), f64::from(CARD_H));
    panel(&c, Rect(8., 6., w - 16., h - 18.), 18.)?;
    let font = |text: &str, size: f64, weight| {
        c.select_font_face(&family(text), FontSlant::Normal, weight);
        c.set_font_size(size);
    };
    // On one line whether or not a text has letters that reach below it.
    let write = |text: &str, x: f64, y: f64| -> Result<()> {
        let font = c.font_extents()?;
        let left = x - c.text_extents(text)?.x_advance() / 2.;
        c.move_to(left, y + (font.ascent() - font.descent()) / 2.);
        c.show_text(text)?;
        Ok(())
    };
    font(&card.title, 17., FontWeight::Bold);
    let title = wrap(&c, &card.title, w - 60., 1)?;
    c.set_source_rgb(0.96, 0.97, 1.);
    write(title.first().map_or("", String::as_str), w / 2., 42.)?;
    font(&card.hint, 13.5, FontWeight::Normal);
    c.set_source_rgb(0.76, 0.80, 0.88);
    let lines = wrap(&c, &card.hint, w - 60., 2)?;
    // One line sits between title and buttons, like two do.
    let top = if lines.len() == 1 { 82. } else { 73. };
    for (i, line) in lines.iter().enumerate() {
        write(line, w / 2., top + 20. * i as f64)?;
    }
    font("", 13.5, FontWeight::Normal);
    for (i, label) in card.buttons.iter().enumerate() {
        let rect = card.button(i);
        let hovered = card.hover == Some(i);
        // The first one helps, the other gives up.
        if i == 0 && card.buttons.len() > 1 {
            c.set_source_rgba(0.24, 0.50, 0.88, if hovered { 1. } else { 0.85 });
        } else {
            c.set_source_rgba(1., 1., 1., if hovered { 0.22 } else { 0.12 });
        }
        rounded(&c, rect, 9.);
        c.fill()?;
        c.set_source_rgb(0.97, 0.98, 1.);
        write(label, rect.0 + rect.2 / 2., rect.1 + rect.3 / 2.)?;
    }
    c.set_source_rgb(0.56, 0.61, 0.70);
    c.set_font_size(11.5);
    write(&card.note, w / 2., 176.)?;
    Ok(surface)
}

/// A command in a menu of the Mac app.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CommandRow {
    pub title: String,
    pub path: String,
    pub keys: String,
    pub enabled: bool,
    pub marked: bool,
}
/// The search through all of them.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Commands {
    pub query: String,
    pub draft: Draft,
    pub rows: Vec<CommandRow>,
    pub chosen: usize,
    /// There are more before or after these.
    pub above: bool,
    pub below: bool,
    pub note: &'static str,
}
const LIST_W: f64 = 600.;
const LIST_ROW: f64 = 34.;
const FIELD_H: f64 = 50.;
const LIST_EDGE: f64 = 8.;
const LIST_H: f64 = FIELD_H + LIST_ROW * VISIBLE as f64 + 3. * LIST_EDGE;
const FIELD_LEFT: f64 = 52.;

impl Commands {
    pub fn bounds(Size(w, h): Size) -> Rect {
        let (w, h) = (f64::from(w), f64::from(h));
        let scale = (w / LIST_W).min(h / LIST_H).min(1.);
        let (lw, lh) = (LIST_W * scale, LIST_H * scale);
        // A little above the middle, so that the first rows are where one looks.
        Rect(((w - lw) / 2.).round(), ((h - lh) * 0.3).round(), lw, lh)
    }
    fn local(size: Size, x: f64, y: f64) -> (f64, f64) {
        let Rect(left, top, w, _) = Self::bounds(size);
        let scale = w / LIST_W;
        ((x - left) / scale, (y - top) / scale)
    }
    fn height(&self) -> f64 {
        let rows = self.rows.len().max(1) as f64;
        FIELD_H + rows * LIST_ROW + LIST_EDGE
    }
    pub fn contains(&self, size: Size, x: f64, y: f64) -> bool {
        let (x, y) = Self::local(size, x, y);
        (LIST_EDGE..=LIST_W - LIST_EDGE).contains(&x)
            && (LIST_EDGE..=LIST_EDGE + self.height()).contains(&y)
    }
    pub fn hit(&self, size: Size, x: f64, y: f64) -> Option<usize> {
        let (_, inside) = Self::local(size, x, y);
        let row = (inside - LIST_EDGE - FIELD_H) / LIST_ROW;
        (self.contains(size, x, y) && row >= 0.)
            .then_some(row as usize)
            .filter(|row| *row < self.rows.len())
    }
    /// Where typing goes on, for the input method's candidates.
    pub fn caret(&self, size: Size) -> Rect {
        let Rect(left, top, w, _) = Self::bounds(size);
        let scale = w / LIST_W;
        let typed = canvas(1, 1).and_then(|(_, c)| {
            c.select_font_face(&family(&self.query), FontSlant::Normal, FontWeight::Normal);
            c.set_font_size(FIELD_SIZE);
            Ok(c.text_extents(&self.query)?.x_advance())
        });
        let x = FIELD_LEFT + typed.unwrap_or_default().min(LIST_W - FIELD_LEFT - 40.);
        Rect(
            left + x * scale,
            top + (LIST_EDGE + 14.) * scale,
            1.,
            22. * scale,
        )
    }
}
const FIELD_SIZE: f64 = 16.;

pub fn commands(list: Commands) -> Result<ImageSurface> {
    let (surface, c) = canvas(LIST_W as i32, LIST_H as i32)?;
    let w = LIST_W - 2. * LIST_EDGE;
    let font = |text: &str, size: f64| {
        c.select_font_face(&family(text), FontSlant::Normal, FontWeight::Normal);
        c.set_font_size(size);
    };
    // Returns where the text ends.
    let write = |text: &str, x: f64, middle: f64| -> Result<f64> {
        let font = c.font_extents()?;
        c.move_to(x, middle + (font.ascent() - font.descent()) / 2.);
        c.show_text(text)?;
        c.new_path();
        Ok(x + c.text_extents(text)?.x_advance())
    };
    let fit = |text: &str, width: f64| -> Result<String> {
        Ok(wrap(&c, text, width, 1)?.pop().unwrap_or_default())
    };
    panel(&c, Rect(LIST_EDGE, LIST_EDGE, w, list.height()), 14.)?;
    c.rectangle(LIST_EDGE, LIST_EDGE, w, list.height());
    c.clip();
    let line = LIST_EDGE + FIELD_H / 2.;
    c.save()?;
    c.translate(32., line);
    c.set_source_rgb(0.62, 0.68, 0.78);
    c.set_line_width(1.8);
    c.new_sub_path();
    c.arc(-1.5, -1.5, 6., 0., 2. * PI);
    c.move_to(3., 3.);
    c.line_to(8., 8.);
    c.stroke()?;
    c.restore()?;
    c.set_source_rgba(1., 1., 1., 0.12);
    c.rectangle(LIST_EDGE, LIST_EDGE + FIELD_H - 4., w, 1.);
    c.fill()?;

    // The end of a long text is where typing goes on.
    let text = format!("{}{}", list.query, list.draft.text);
    font(&text, FIELD_SIZE);
    let room = LIST_W - FIELD_LEFT - 32.;
    let width = c.text_extents(&text)?.x_advance();
    let left = FIELD_LEFT + (room - width).min(0.);
    c.save()?;
    c.rectangle(FIELD_LEFT - 2., LIST_EDGE, room + 4., FIELD_H);
    c.clip();
    if text.is_empty() {
        c.set_source_rgb(0.50, 0.55, 0.64);
        write("Search menus", FIELD_LEFT + 4., line - 2.)?;
    } else {
        c.set_source_rgb(0.97, 0.98, 1.);
        write(&text, left, line - 2.)?;
    }
    let before = |chars: usize| -> Result<f64> {
        let part: String = list.draft.text.chars().take(chars).collect();
        Ok(left + c.text_extents(&(list.query.clone() + &part))?.x_advance())
    };
    let drafted = list.draft.text.chars().count();
    if drafted > 0 {
        let from = before(0)?;
        c.set_source_rgba(1., 1., 1., 0.6);
        c.rectangle(from, line + 10., before(drafted)? - from, 1.);
        c.fill()?;
    }
    let at = match list.draft.chosen {
        Some((start, length)) if length > 0 => {
            let from = before(start)?;
            c.set_source_rgba(0.35, 0.6, 1., 0.35);
            c.rectangle(from, line - 13., before(start + length)? - from, 22.);
            c.fill()?;
            start + length
        }
        _ => drafted,
    };
    c.set_source_rgb(0.42, 0.68, 1.);
    c.rectangle(before(at)? + 1., line - 12., 1.6, 21.);
    c.fill()?;
    c.restore()?;

    let first = LIST_EDGE + FIELD_H;
    if !list.note.is_empty() {
        c.set_source_rgb(0.62, 0.67, 0.76);
        font(list.note, 13.5);
        write(list.note, 24., first + LIST_ROW / 2.)?;
    }
    let signs = key_signs();
    for (i, row) in list.rows.iter().enumerate() {
        let top = first + LIST_ROW * i as f64;
        let middle = top + LIST_ROW / 2.;
        let chosen = i == list.chosen;
        if chosen {
            rounded(&c, Rect(14., top + 1., LIST_W - 28., LIST_ROW - 2.), 8.);
            c.set_source_rgba(0.24, 0.50, 0.88, if row.enabled { 0.9 } else { 0.35 });
            c.fill()?;
        }
        let shade = |bright: f64| {
            let dim = if row.enabled { 1. } else { 0.5 };
            c.set_source_rgba(0.96, 0.97, 1., bright * dim);
        };
        // From the right: how to do this without looking for it.
        let mut right = LIST_W - 26.;
        shade(if chosen { 0.95 } else { 0.62 });
        for part in key_parts(&row.keys, signs.is_some()).iter().rev() {
            match &signs {
                Some(signs) if part.chars().all(|c| KEY_SIGNS.contains(c)) => {
                    c.select_font_face(signs, FontSlant::Normal, FontWeight::Normal);
                    c.set_font_size(13.);
                }
                _ => font(part, 13.),
            }
            right -= c.text_extents(part)?.x_advance();
            write(part, right, middle)?;
        }
        shade(1.);
        if row.marked {
            c.set_line_width(1.6);
            c.move_to(20., middle);
            c.line_to(22.5, middle + 3.);
            c.line_to(27., middle - 3.5);
            c.stroke()?;
        }
        font(&row.title, 14.);
        let title = fit(&row.title, (right - 48.).max(60.))?;
        let end = write(&title, 32., middle)? + 14.;
        if right - end > 70. {
            shade(if chosen { 0.8 } else { 0.5 });
            font(&row.path, 12.);
            write(&fit(&row.path, right - end - 16.)?, end, middle)?;
        }
    }
    // Something half hidden tells that there is more.
    for (more, y) in [
        (list.above, first),
        (list.below, first + LIST_ROW * list.rows.len() as f64 - 1.),
    ] {
        if more {
            c.set_source_rgba(1., 1., 1., 0.28);
            rounded(&c, Rect(LIST_W / 2. - 14., y, 28., 2.), 1.);
            c.fill()?;
        }
    }
    Ok(surface)
}

// The signs come from a font of their own. Without one, words have to do.
fn key_parts(keys: &str, signs: bool) -> Vec<String> {
    let mut rest = keys;
    let mut before = String::new();
    while let Some(sign) = rest
        .chars()
        .next()
        .filter(|c| "⌃⌥⇧⌘".contains(*c) && rest.chars().count() > 1)
    {
        before.push_str(match sign {
            _ if signs => &rest[..sign.len_utf8()],
            '⌃' => "Ctrl+",
            '⌥' => "Alt+",
            '⇧' => "Shift+",
            _ => "Super+",
        });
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
    vec![before, key.into()]
}

pub const NOTICE_SIZE: (i32, i32) = (308, 84);

pub fn notice(notice: &'static str) -> Result<ImageSurface> {
    let (surface, c) = canvas(NOTICE_SIZE.0, NOTICE_SIZE.1)?;
    panel(&c, Rect(7., 6., 294., 68.), 16.)?;
    c.set_source_rgb(0.94, 0.95, 1.);
    legend(&c, notice, 154., 29., 16.)?;
    c.set_source_rgb(0.70, 0.76, 0.86);
    legend(&c, "Ctrl + Shift + Esc to disconnect", 154., 52., 13.)?;
    Ok(surface)
}
pub fn keyboard(k: Keyboard) -> Result<ImageSurface> {
    let (s, c) = canvas(780, 310)?;
    rounded(&c, Rect(0., 0., 780., 310.), 18.);
    c.set_source_rgb(0.085, 0.095, 0.125);
    c.fill()?;
    c.set_source_rgb(0.81, 0.85, 0.93);
    legend(&c, "US keyboard", 70., 25., 15.)?;
    for key in keys::layout() {
        let hover = k.hover == Some(key.cap);
        let text = if k.shifted(key.cap) {
            &key.shifted
        } else {
            &key.normal
        };
        let Rect(x, y, w, h) = key.rect;
        let single = text.chars().count() == 1;
        if k.active(key.cap) || (hover && k.pressed == k.hover) {
            c.set_source_rgb(0.20, 0.45, 0.78)
        } else if hover {
            c.set_source_rgb(0.35, 0.39, 0.47)
        } else if single {
            c.set_source_rgb(0.25, 0.27, 0.32)
        } else {
            c.set_source_rgb(0.18, 0.20, 0.25)
        }
        rounded(&c, key.rect, 8.);
        c.fill()?;
        c.set_source_rgb(0.96, 0.97, 1.);
        let (x, y) = (x + w / 2., y + h / 2.);
        let angle = match text.as_str() {
            "↑" => -HALF,
            "↓" => HALF,
            "←" => PI,
            "→" => 0.,
            _ => {
                legend(&c, text, x, y, if single { 19. } else { 14. })?;
                continue;
            }
        };
        c.save()?;
        c.translate(x, y);
        c.rotate(angle);
        c.set_line_width(1.8);
        c.move_to(-7., 0.);
        c.line_to(7., 0.);
        c.move_to(1., -6.);
        c.line_to(7., 0.);
        c.line_to(1., 6.);
        c.stroke()?;
        c.restore()?;
    }
    Ok(s)
}
pub fn toolbar(bar: Bar) -> Result<ImageSurface> {
    let (surface, c) = canvas(WIDTH, HEIGHT)?;
    c.translate(WIDTH as f64 - 36., HEIGHT as f64 / 2.);
    if !bar.expanded {
        c.translate(24., 0.);
        panel(&c, Rect(-12., -24., 40., 48.), 14.)?;
        c.scale(-1., 1.);
        icon(&c, bar, Fold)?;
        return Ok(surface);
    }
    let half = bar.half_height();
    panel(&c, Rect(-24., -half, 48., 2. * half), 24.)?;
    c.translate(0., -half + PADDING + ROW / 2.);
    for action in bar.actions() {
        c.save()?;
        if action != Disconnect {
            c.set_source_rgba(1., 1., 1., 0.15);
            c.rectangle(-12., ROW / 2. - 0.5, 24., 1.);
            c.fill()?;
        }
        if bar.hover == Some(action) && action != Fold {
            tooltip(&c, bar, action)?;
        }
        icon(&c, bar, action)?;
        c.restore()?;
        c.translate(0., ROW);
    }
    Ok(surface)
}

fn tooltip(c: &Context, bar: Bar, action: Action) -> Result<()> {
    let (label, shortcut) = bar.tooltip(action);
    c.arc(0., 0., 18., 0., 2. * PI);
    if action == Disconnect {
        c.set_source_rgba(1., 0.25, 0.28, 0.22)
    } else {
        c.set_source_rgba(1., 1., 1., 0.14)
    }
    c.fill()?;
    panel(c, Rect(-186., -23., 152., 46.), 12.)?;
    c.select_font_face("sans", FontSlant::Normal, FontWeight::Bold);
    c.set_font_size(13.);
    c.set_source_rgb(1., 1., 1.);
    c.move_to(-173., if shortcut.is_empty() { 5. } else { -3. });
    c.show_text(label)?;
    c.select_font_face("sans", FontSlant::Normal, FontWeight::Normal);
    c.set_font_size(11.5);
    c.set_source_rgb(0.73, 0.76, 0.82);
    c.move_to(-173., 13.);
    c.show_text(shortcut)?;
    c.new_path();
    Ok(())
}

fn icon(c: &Context, bar: Bar, action: Action) -> Result<()> {
    c.new_path();
    c.set_line_width(1.9);
    c.set_source_rgb(0.96, 0.97, 1.);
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
            rounded(c, Rect(-9., -7., 18., 14.), 2.);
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
            if bar.keyboard {
                c.set_source_rgb(0.45, 0.78, 1.)
            }
            rounded(c, Rect(-10., -7., 20., 14.), 3.);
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
            c.set_source_rgb(1., 0.45, 0.45);
            c.new_sub_path();
            c.arc(0., 0., 8., -0.87, PI + 0.87);
            c.move_to(0., -9.);
            c.line_to(0., -1.);
            c.stroke()?;
        }
        Fold => {
            if bar.hover == Some(Fold) {
                c.set_source_rgb(1., 1., 1.)
            } else {
                c.set_source_rgb(0.74, 0.79, 0.88)
            }
            c.set_line_width(2.);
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
pub fn dragged(label: &str, ready: bool) -> Result<ImageSurface> {
    // Beside the pointer, not under it.
    const LEFT: f64 = 16.;
    const TOP: f64 = 12.;
    const SIZE: f64 = 13.;
    let font = |c: &Context| {
        c.select_font_face(&family(label), FontSlant::Normal, FontWeight::Normal);
        c.set_font_size(SIZE);
    };
    let (_, c) = canvas(1, 1)?;
    font(&c);
    let label = wrap(&c, label, 260., 1)?.pop().unwrap_or_default();
    let width = c.text_extents(&label)?.x_advance().ceil();
    let (w, h) = (width + 44., 30.);
    let (surface, c) = canvas((LEFT + w + 8.) as i32, (TOP + h + 10.) as i32)?;
    panel(&c, Rect(LEFT, TOP, w, h), 8.)?;
    let middle = TOP + h / 2.;
    let bright = if ready { 1. } else { 0.45 };
    // A sheet of paper with a folded corner.
    c.set_source_rgba(0.58, 0.79, 0.99, bright);
    c.set_line_width(1.4);
    c.new_path();
    c.move_to(LEFT + 17., middle - 6.5);
    c.line_to(LEFT + 12., middle - 6.5);
    c.line_to(LEFT + 12., middle + 6.5);
    c.line_to(LEFT + 22., middle + 6.5);
    c.line_to(LEFT + 22., middle - 1.5);
    c.line_to(LEFT + 17., middle - 6.5);
    c.line_to(LEFT + 17., middle - 1.5);
    c.line_to(LEFT + 22., middle - 1.5);
    c.stroke()?;
    c.set_source_rgba(0.95, 0.97, 1., bright);
    font(&c);
    let font = c.font_extents()?;
    c.move_to(LEFT + 32., middle + (font.ascent() - font.descent()) / 2.);
    c.show_text(&label)?;
    Ok(surface)
}

#[test]
fn toolbar_rows() {
    let size = Size(1200, 800);
    for (app, menu, top, rows) in [
        (
            false,
            false,
            300,
            &[Fullscreen, Mute, KeyboardToggle, Fold, Disconnect][..],
        ),
        (false, true, 281, &ACTIONS[1..]),
        (true, true, 262, ACTIONS),
    ] {
        let bar = Bar {
            app,
            menu,
            expanded: true,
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
fn banner_hits_and_renders() {
    let size = Size(1200, 800);
    let Rect(bx, by, _, _) = Banner::bounds(size);
    let same = Banner {
        kind: BannerKind::SameApp,
        hover: None,
    };
    assert!(same.contains(size, bx + 50., by + 20.));
    assert!(!same.contains(size, bx - 5., by + 20.));
    assert_eq!(same.hit(size, bx + 80., by + 48.), Some(BannerAction::Focus));
    assert_eq!(same.hit(size, bx + 210., by + 48.), Some(BannerAction::Admit));
    assert_eq!(
        same.hit(size, bx + 340., by + 48.),
        Some(BannerAction::Dismiss)
    );
    let other = Banner {
        kind: BannerKind::OtherApp,
        hover: Some(BannerAction::Focus),
    };
    assert_eq!(
        other.hit(size, bx + 140., by + 48.),
        Some(BannerAction::Focus)
    );
    assert_eq!(
        other.hit(size, bx + 280., by + 48.),
        Some(BannerAction::Dismiss)
    );
    let s1 = banner(same).unwrap();
    let s2 = banner(other).unwrap();
    assert_eq!((s1.width(), s1.height()), (s2.width(), s2.height()));
}

#[test]
fn commands_fit_their_window() -> Result<()> {
    let row = |title: &str| CommandRow {
        title: title.into(),
        path: "檔案 › 輸出".into(),
        keys: "⇧⌘S".into(),
        enabled: true,
        marked: true,
    };
    let mut list = Commands {
        query: "存".into(),
        rows: vec![row("儲存為…"), row(&"Very long ".repeat(40)), row("")],
        ..Commands::default()
    };
    for size in [Size(1200, 800), Size(300, 200)] {
        let Rect(x, y, w, h) = Commands::bounds(size);
        assert!(x >= 0. && y >= 0. && x + w <= size.0 as f64 && y + h <= size.1 as f64);
        let scale = w / LIST_W;
        let at = |inside: f64| y + (LIST_EDGE + inside) * scale;
        let middle = x + w / 2.;
        assert_eq!(list.hit(size, middle, at(20.)), None);
        assert_eq!(list.hit(size, middle, at(FIELD_H + 2.)), Some(0));
        assert_eq!(
            list.hit(size, middle, at(FIELD_H + 2.5 * LIST_ROW)),
            Some(2)
        );
        assert_eq!(list.hit(size, middle, at(FIELD_H + 3.5 * LIST_ROW)), None);
        assert!(list.contains(size, middle, at(20.)));
        assert!(!list.contains(size, middle, at(FIELD_H + 3.5 * LIST_ROW)));
        assert_eq!(list.hit(size, x + 1., at(FIELD_H + 2.)), None);
        let caret = list.caret(size);
        assert!(caret.0 > x + FIELD_LEFT * scale && caret.0 < x + w);
    }
    let caret = |list: &Commands| list.caret(Size(1200, 800)).0;
    let short = caret(&list);
    list.query = "a long search ".repeat(20);
    assert!(caret(&list) > short && caret(&list) < 900.);
    list.draft.text = "嘸蝦米".into();
    for chosen in [None, Some((0, 0)), Some((1, 1)), Some((9, 9))] {
        list.draft.chosen = chosen;
        assert_eq!(commands(list.clone())?.width(), 2 * LIST_W as i32);
    }
    assert_eq!(key_parts("⌃⌥⇧⌘E", false).concat(), "Ctrl+Alt+Shift+Super+E");
    assert_eq!(key_parts("⌥↩", false), ["Alt+", "Enter"]);
    assert_eq!(key_parts("⇧⌘S", true), ["⇧⌘", "S"]);
    assert_eq!(key_parts("⌘", true), ["", "⌘"]);
    assert_eq!(key_parts("", true), ["", ""]);
    Ok(())
}

#[test]
fn card_fits_its_window_and_its_text() -> Result<()> {
    let mut c = Card {
        title: "M5 doesn’t answer".into(),
        hint: "It may be asleep, off or in another network.".into(),
        buttons: vec!["Try again", "Close"],
        ..Card::default()
    };
    for size in [Size(1200, 800), Size(230, 400), Size(900, 100)] {
        let Rect(x, y, w, h) = Card::bounds(size);
        assert!(x >= 0. && y >= 0. && x + w <= size.0 as f64 + 1. && y + h <= size.1 as f64 + 1.);
        for button in 0..2 {
            let (x, y) = c.center(size, button);
            assert_eq!(c.hit(size, x, y), Some(button));
        }
        assert_eq!(c.hit(size, x + 1., y + 1.), None);
    }
    c.buttons.pop();
    let (x, _) = c.center(Size(1200, 800), 0);
    assert_eq!(x, 600.);

    let (_, context) = canvas(1, 1)?;
    context.set_font_size(13.5);
    let wrapped = |text: &str, rows| wrap(&context, text, 120., rows).unwrap();
    assert_eq!(wrapped("short", 2), ["short"]);
    assert_eq!(wrapped("", 2).len(), 0);
    let words = "Turn on Remote Login in the settings of the Mac";
    assert_eq!(wrapped(words, 9).join(" "), words);
    let cut = wrapped(words, 2);
    assert!(cut.len() == 2 && cut[1].ends_with('…'));
    let dense = "a".repeat(80);
    assert_eq!(wrapped(&dense, 20).concat(), dense);
    assert_eq!(card(c)?.width(), 2 * CARD_W);
    Ok(())
}
