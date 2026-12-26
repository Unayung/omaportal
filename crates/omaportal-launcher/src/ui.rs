//! Draws the launcher the way Omarchy's own menus look.
use crate::{
    connection::destination,
    palette::Palette,
    preferences::{self, Value},
    rows::{Action, Heading, Place, Row},
    settings::Machine,
};
use gpui::{prelude::*, *};
use omaportal_session::{
    look::{Color, Look},
    pins::MENU,
};
use std::sync::Arc;

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 560.;
/// Beside the list, and around everything.
const PANE: f32 = 292.;
const EDGE: f32 = 20.;
const INSET: f32 = 12.;
const FADE: f32 = 28.;

/// How Hyprland recognizes the window.
pub const CLASS: &str = "^omaportal-launcher$";

/// Less on a small screen, where something stays visible around it.
pub fn size(look: &Look, cx: &App) -> Size<Pixels> {
    let size = gpui::size(px(WIDTH * look.scale), px(HEIGHT * look.scale));
    cx.primary_display().map_or(size, |screen| {
        let room = screen.bounds().size;
        size.min(&gpui::size(room.width - px(64.), room.height - px(128.)))
    })
}

/// Above everything, like Spotlight. Hyprland knows it by its name.
pub const KIND: WindowKind = if cfg!(target_os = "linux") {
    WindowKind::Normal
} else {
    WindowKind::PopUp
};

/// Whatever is open for a moment only needs no icon there. GPUI doesn't know that.
pub fn stay_out_of_the_dock() {
    #[cfg(target_os = "macos")]
    unsafe {
        use cocoa::appkit::{NSApp, NSApplication, NSApplicationActivationPolicyAccessory};
        NSApp().setActivationPolicy_(NSApplicationActivationPolicyAccessory);
    }
}

/// Themes may let the desktop shine through.
pub fn backdrop(look: &Look) -> WindowBackgroundAppearance {
    if look.menu.background.alpha < 1. {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

/// Hyprland draws the border and has shortcuts to close windows.
fn framed() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

/// Whether the desktop draws the border.
#[cfg(not(windows))]
pub fn has_border(_: &Window) -> bool {
    framed()
}
/// Windows 11 does, with round corners, if somebody asks for that.
#[cfg(windows)]
pub fn has_border(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute},
    };
    let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
    let Ok(RawWindowHandle::Win32(handle)) = handle else {
        return false;
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let round = DWMWCP_ROUND;
    let len = size_of_val(&round) as u32;
    let round = (&raw const round).cast();
    // SAFETY: The window exists, and Windows only reads how its corners shall be.
    unsafe { DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, round, len) }.is_ok()
}

fn ink(color: Color) -> Rgba {
    Rgba {
        r: color.red,
        g: color.green,
        b: color.blue,
        a: color.alpha,
    }
}

const DISPLAY: &str = "M3 4h18v13H3zM12 17v4M8 21h8";
const WINDOW: &str = "M3 5h18v14H3zM3 9h18";
const LAPTOP: &str = "M5 5h14v10H5zM2 19h20";
const GRID: &str = "M4 4h5v5H4zM15 4h5v5h-5zM4 15h5v5H4zM15 15h5v5h-5z";
const STAR: &str = "M12 2l3.1 6.3L22 9.4l-5 4.8 1.2 6.8-6.2-3.2L5.8 21 7 14.2 2 9.4l6.9-1.1z";
const SLIDERS: &str =
    "M3 7h5m4 0h9M3 17h9m4 0h5M12 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0M16 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0";
const SIGNAL: &str = "M4 19v-3m5 3v-7m5 7V8m5 11V4";
const WARNING: &str = "M12 3L2 20h20zM12 10v4M12 17v.2";
const ADD: &str = "M4 12h16M12 4v16";
const CHECK: &str = "M4 12l5 5L20 6";
const CLOSE: &str = "M6 6l12 12M6 18L18 6";
const REFRESH: &str = "M21 10a9 9 0 1 0-2 8M21 4v6h-6";
const PENCIL: &str = "M4 20l1-5L16 4l4 4L9 19z";
const TRASH: &str = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13";
// Reaches the end of its space, so that it lines up with switches.
const NEXT: &str = "M15 5l7 7-7 7";
const BACK: &str = "M15 5l-7 7 7 7";

/// What the drawing helpers need, small enough to be copied into closures.
#[derive(Clone, Copy)]
struct Pen {
    scale: f32,
    radius: f32,
    text: Color,
    accent: Color,
    /// For words and symbols.
    strong: Color,
}

impl Pen {
    fn px(self, size: f32) -> Pixels {
        px(size * self.scale)
    }

    fn label(self, text: impl Into<SharedString>, size: f32, color: Color) -> Div {
        div()
            .text_size(self.px(size))
            .text_color(ink(color))
            .truncate()
            .child(text.into())
    }

    fn symbol(self, path: &str, size: f32, color: Color, filled: bool) -> Img {
        let part = |value: f32| (value * 255.).round() as u32;
        // GPUI 0.2 rasterizes SVGs in RGBA but the Linux atlas reads BGRA.
        let hex = part(color.blue) << 16 | part(color.green) << 8 | part(color.red);
        let fill = if filled {
            format!("#{hex:06x}")
        } else {
            "none".into()
        };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="192" height="192" viewBox="0 0 24 24"><path d="{path}" fill="{fill}" stroke="#{hex:06x}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
        );
        let image = Image::from_bytes(ImageFormat::Svg, svg.into_bytes());
        img(Arc::new(image))
            .size(self.px(size))
            .flex_none()
            .opacity(color.alpha)
    }
}

fn line() -> Div {
    div().flex().items_center()
}

fn column() -> Div {
    div().flex().flex_col()
}

fn glyph(action: &Action) -> &'static str {
    match action {
        Action::App { .. } | Action::Window => WINDOW,
        Action::Desktop { .. } => DISPLAY,
        Action::Go(place) => match place {
            Place::Apps => GRID,
            Place::Windows { .. } => WINDOW,
            Place::Settings(_) => SLIDERS,
            Place::Address(None) => ADD,
            Place::Address(_) => PENCIL,
            Place::Remove(_) => TRASH,
            Place::Home | Place::Computers | Place::Computer(_) => LAPTOP,
        },
        Action::Preference(_) | Action::NextComputer => SLIDERS,
        Action::Wait => SIGNAL,
        Action::Trouble => WARNING,
        Action::Test => REFRESH,
        Action::Share => DISPLAY,
        Action::Save(_) => ADD,
        Action::MakeDefault => CHECK,
        Action::Forget => TRASH,
        Action::Back => BACK,
    }
}

const KEYS: [(&str, &str); 14] = [
    ("Enter", "Open or change what is selected"),
    ("Shift Enter", "Open a desktop on a virtual display"),
    ("Tab", "Next computer or group"),
    ("Left, Right", "Change a value, go in or back"),
    ("Esc", "Clear, go back or close"),
    ("Ctrl P", "Pin to your app menu"),
    ("Ctrl D", "Keep as a favorite"),
    ("Ctrl R", "Ask all computers again"),
    ("Ctrl ,", "Settings"),
    ("Ctrl I", "Computers"),
    ("Ctrl U", "Clear what is typed"),
    ("Page Up, Down", "Move by a page"),
    ("Home, End", "First and last"),
    ("F1", "This list"),
];

impl Palette {
    fn pen(&self) -> Pen {
        Pen {
            scale: self.look.scale,
            radius: self.look.radius,
            text: self.look.menu.text,
            accent: self.look.accent,
            strong: self.look.strong(),
        }
    }

    fn placeholder(&self) -> String {
        let name = |id: &str| self.saved.by_id(id).map_or("", Machine::name);
        match &self.place {
            Place::Home => "Open…".into(),
            Place::Apps => "All apps…".into(),
            Place::Windows { machine, bundle } => {
                let app = machine
                    .as_ref()
                    .zip(bundle.as_ref())
                    .and_then(|(id, bundle)| {
                        Some(self.states.get(id)?.catalog.apps.get(bundle)?.name.as_str())
                    });
                let machine = machine.as_deref().map(name);
                match (app, machine) {
                    (Some(app), Some(machine)) => format!("Windows of {app} on {machine}…"),
                    (None, Some(machine)) => format!("Windows on {machine}…"),
                    _ => "Windows…".into(),
                }
            }
            Place::Settings(id) => format!("Settings for {}…", name(id)),
            Place::Computers => "Computers…".into(),
            Place::Computer(id) => format!("{}…", name(id)),
            Place::Address(None) => "Name of the computer, or user@name…".into(),
            Place::Address(Some(id)) => format!("New address of {}…", name(id)),
            Place::Remove(id) => format!("Remove {}?", name(id)),
        }
    }

    /// The typed text, where the next letter goes, and what is being composed.
    fn typed_line(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let (entity, focus) = (cx.entity(), self.focus.clone());
        let empty = self.field.is_empty();
        let text: SharedString = if empty {
            self.placeholder().into()
        } else {
            self.field.text().to_owned().into()
        };
        let color = Hsla::from(ink(pen.text.fade(if empty { 0.55 } else { 1. })));
        let accent = Hsla::from(ink(pen.accent));
        let (head, selection) = (self.field.head(), self.field.selection());
        let composing = self.field.composing().unwrap_or_default();
        let font_size = pen.px(16.);
        let gap = if empty { pen.px(4.) } else { px(0.) };
        canvas(
            move |bounds, window, _| {
                let run = |len, underline| TextRun {
                    len,
                    font: window.text_style().font(),
                    color,
                    background_color: None,
                    underline,
                    strikethrough: None,
                };
                let marked = UnderlineStyle {
                    color: Some(accent),
                    thickness: px(1.),
                    wavy: false,
                };
                let runs: Vec<_> = [
                    run(composing.start, None),
                    run(composing.len(), Some(marked)),
                    run(text.len() - composing.end, None),
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect();
                let line = window
                    .text_system()
                    .shape_line(text, font_size, &runs, None);
                let at = |i| if empty { px(0.) } else { line.x_for_index(i) };
                let (from, to, head) = (at(selection.start), at(selection.end), at(head));
                // A long text moves so that the end of it stays visible.
                let hidden = (head + px(4.) - bounds.size.width).max(px(0.));
                (line, hidden, from, to, head)
            },
            move |bounds, (line, hidden, from, to, head), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                let height = font_size * 1.4;
                let origin = point(
                    bounds.left() - hidden,
                    bounds.top() + (bounds.size.height - height) / 2.,
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    let block = |x: Pixels, width: Pixels, color| {
                        let corner = point(origin.x + x, origin.y);
                        fill(Bounds::new(corner, gpui::size(width, height)), color)
                    };
                    if to > from {
                        window.paint_quad(block(from, to - from, accent.opacity(0.35)));
                    }
                    let _ = line.paint(point(origin.x + gap, origin.y), height, window, cx);
                    if focus.is_focused(window) && window.is_window_active() {
                        window.paint_quad(block(head, px(2.), accent));
                    }
                });
                entity.update(cx, |s, _| s.line = Some((line, origin)));
            },
        )
        .flex_1()
        .h_full()
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        line()
            .h(pen.px(36.))
            .flex_none()
            .px(pen.px(INSET))
            .gap(pen.px(8.))
            .when(self.can_go_back(), |d| {
                d.child(
                    div()
                        .id("back")
                        .cursor_pointer()
                        .on_click(cx.listener(|s, _, _, cx| s.back(cx)))
                        .child(pen.symbol(BACK, 16., pen.text.fade(0.55), false)),
                )
            })
            .child(
                div()
                    .id("field")
                    .flex_1()
                    .h_full()
                    .flex()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, e: &MouseDownEvent, _, cx| {
                            if let Some((line, origin)) = &s.line {
                                let i = line.closest_index_for_x(e.position.x - origin.x);
                                s.field.put(i, e.modifiers.shift);
                                cx.notify();
                            }
                        }),
                    )
                    .child(self.typed_line(cx)),
            )
    }

    fn heading(&self, heading: &Heading) -> Div {
        let pen = self.pen();
        let note = if heading.bad {
            self.look.warning
        } else {
            pen.text.fade(0.5)
        };
        line()
            .h(pen.px(30.))
            .px(pen.px(INSET))
            .pb(pen.px(6.))
            .items_end()
            .justify_between()
            .gap(pen.px(12.))
            .child(
                pen.label(heading.name.clone(), 11., pen.text.fade(0.72))
                    .font_weight(FontWeight::BOLD),
            )
            .child(pen.label(heading.note.clone(), 11., note).flex_none())
    }

    fn switch(&self, on: bool) -> Div {
        let pen = self.pen();
        let state = if on {
            self.look.chosen
        } else {
            self.look.normal
        };
        let (height, width) = (18., 34.);
        let round = if pen.radius > 0. { height / 2. } else { 0. };
        let knob = height - 6.;
        line()
            .flex_none()
            .w(pen.px(width))
            .h(pen.px(height))
            .px(pen.px(2.))
            .rounded(pen.px(round))
            .border_1()
            .border_color(ink(if on { pen.accent } else { state.border }))
            .bg(ink(if on {
                pen.accent.fade(0.25)
            } else {
                state.fill
            }))
            .when(on, |d| d.justify_end())
            .child(
                div()
                    .size(pen.px(knob))
                    .rounded(pen.px(if round > 0. { knob / 2. } else { 0. }))
                    .bg(ink(if on { pen.accent } else { pen.text.fade(0.5) })),
            )
    }

    /// What is at the right end of a row.
    fn tail(&self, row: &Row, active: bool) -> Div {
        let pen = self.pen();
        let dim = pen.text.fade(0.5);
        let end = line().flex_none().gap(pen.px(8.));
        // Values can be stepped through once they are selected.
        let value = |value: String| {
            let color = if active { pen.strong } else { dim };
            let arrow = |path, faint| {
                let show = if active { 0.6 } else { faint };
                pen.symbol(path, 11., pen.text.fade(show), false)
            };
            line()
                .flex_none()
                .gap(pen.px(6.))
                .child(arrow(BACK, 0.))
                .child(pen.label(value, 12., color))
                .child(arrow(NEXT, 0.25))
        };
        match &row.action {
            Action::Preference(index) => {
                let settings = row.machine.map(|i| &self.saved.machines[i].settings);
                match settings.map(preferences::ALL[*index].value) {
                    Some(Value::Switch(on)) => end.child(self.switch(on)),
                    Some(Value::Choice(choice)) => end.child(value(choice)),
                    None => end,
                }
            }
            Action::NextComputer => end.child(value(row.note.clone())),
            Action::Go(_) => end
                .child(pen.label(row.note.clone(), 11., dim))
                .child(pen.symbol(NEXT, 12., pen.text.fade(0.36), false)),
            Action::Trouble if matches!(self.place, Place::Computer(_)) => {
                end.child(pen.label(row.note.clone(), 11., dim))
            }
            Action::Trouble => end.child(pen.label(row.note.clone(), 12., pen.strong)),
            _ => {
                let running = matches!(row.action, Action::App { windows: 0 })
                    && row.machine.is_some_and(|i| {
                        let apps = &self.state(i).catalog.apps;
                        apps.get(&row.bundle).is_some_and(|app| app.running)
                    });
                end.when(running, |d| {
                    d.child(div().size(pen.px(5.)).rounded_full().bg(ink(dim)))
                })
                .when(
                    matches!(row.action, Action::App { .. }) && self.is_favorite(row),
                    |d| d.child(pen.symbol(STAR, 12., dim, true)),
                )
            }
        }
    }

    fn row(&self, i: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let active = i == self.selection;
        let color = if active {
            self.look.selected_text
        } else {
            pen.text
        };
        let icon = row.machine.and_then(|m| {
            let app = self.state(m).catalog.apps.get(&row.bundle)?;
            app.icon.clone()
        });
        let slot = match (icon, &row.action) {
            (Some(icon), _) => Some(img(icon).size(pen.px(26.)).flex_none().into_any_element()),
            // Their names say it all.
            (None, Action::Preference(_) | Action::NextComputer) => None,
            (None, action) => {
                let color = match action {
                    Action::Trouble => self.look.warning,
                    Action::Wait => pen.text.fade(0.5),
                    _ => color,
                };
                let symbol = pen.symbol(glyph(action), 18., color, false);
                let slot = line().size(pen.px(26.)).flex_none().justify_center();
                Some(slot.child(symbol).into_any_element())
            }
        };
        let beside = !matches!(
            row.action,
            Action::Go(_)
                | Action::Share
                | Action::Preference(_)
                | Action::NextComputer
                | Action::Trouble
        );
        let entry = line()
            .id(("row", i))
            .h(pen.px(46.))
            .rounded(px(pen.radius.min(23.)))
            .px(pen.px(INSET))
            .gap(pen.px(INSET))
            .cursor_pointer()
            .when(active, |d| d.bg(ink(self.look.selected)))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                s.point(i, e.position, cx);
            }))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.selection != i {
                    s.select(i, cx);
                }
                s.activate(cx);
            }))
            .children(slot)
            .child(
                pen.label(row.name.clone(), 15., color)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_shrink()
                    .min_w_0(),
            )
            .when(beside && !row.note.is_empty(), |d| {
                d.child(
                    pen.label(row.note.clone(), 11., pen.text.fade(0.5))
                        .flex_none()
                        .max_w(relative(0.45)),
                )
            })
            .child(div().flex_1())
            .child(self.tail(row, active));
        column()
            .flex_none()
            .when(row.line, |d| {
                d.child(
                    div()
                        .h(px(1.))
                        .mx(pen.px(INSET))
                        .my(pen.px(6.))
                        .bg(ink(pen.text.fade(0.14))),
                )
            })
            .children(row.heading.as_ref().map(|heading| self.heading(heading)))
            .child(entry)
    }

    fn list(&self, rows: &[Row], cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        if rows.is_empty() {
            return column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(pen.px(12.))
                .pb(pen.px(60.))
                .child(pen.symbol(self.nothing().0, 28., pen.strong, false))
                .child(
                    div()
                        .max_w(pen.px(320.))
                        .text_size(pen.px(14.))
                        .text_center()
                        .text_color(ink(pen.text.fade(0.7)))
                        .child(self.nothing().1),
                )
                .into_any_element();
        }
        let mut entries = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            entries.push(self.row(i, row, cx).into_any_element());
        }
        // Rows fade where there are more of them. How many there are is only
        // known once the list is laid out.
        let fade = |up: bool| {
            let (list, solid) = (self.list.clone(), ink(self.look.menu.background));
            let fade = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let hidden = -list.offset().y;
                    let more = if up {
                        hidden
                    } else {
                        list.max_offset().height - hidden
                    };
                    if more > px(1.) {
                        let ends = [Rgba { a: 0., ..solid }, solid];
                        let [from, to] = if up { ends } else { [ends[1], ends[0]] };
                        let (from, to) = (linear_color_stop(from, 0.), linear_color_stop(to, 1.));
                        window.paint_quad(fill(bounds, linear_gradient(0., from, to)));
                    }
                },
            );
            fade.absolute().left_0().right_0()
        };
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                column()
                    .id("rows")
                    .size_full()
                    .gap(pen.px(2.))
                    .overflow_y_scroll()
                    .track_scroll(&self.list)
                    .children(entries)
                    .child(div().flex_none().h(pen.px(EDGE))),
            )
            .child(fade(true).top_0().h(pen.px(FADE / 2.)))
            .child(fade(false).bottom_0().h(pen.px(FADE)))
            .into_any_element()
    }

    /// Why the list is empty.
    fn nothing(&self) -> (&'static str, String) {
        let typed = self.query.trim();
        match &self.place {
            Place::Address(_) if typed.is_empty() => {
                (LAPTOP, "Type the name that you would use with ssh.".into())
            }
            Place::Address(_) if !destination(typed) => (
                LAPTOP,
                "This isn’t an address. Use a name such as studio.local or sam@studio.local."
                    .into(),
            ),
            Place::Address(Some(id))
                if self
                    .saved
                    .machines
                    .iter()
                    .any(|m| m.id == *id && m.host == typed) =>
            {
                (LAPTOP, "Type its new address.".into())
            }
            Place::Address(_) => (LAPTOP, "This computer is already there.".into()),
            Place::Windows { .. } if typed.is_empty() => (WINDOW, "Nothing is open there.".into()),
            _ => (WINDOW, format!("Nothing is called “{typed}”.")),
        }
    }

    fn button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        key: &'static str,
        main: bool,
    ) -> Stateful<Div> {
        let pen = self.pen();
        let look = &self.look;
        let (state, text) = if main {
            look.main(false)
        } else {
            (look.normal, pen.text)
        };
        let (hover, pressed) = if main {
            (look.main(true).0.fill, state.fill)
        } else {
            (look.hot.fill, look.pressed)
        };
        line()
            .id(id)
            .h(pen.px(28.))
            .px(pen.px(9.))
            .gap(pen.px(8.))
            .rounded(px(look.corner(8.)))
            .border_1()
            .border_color(ink(state.border))
            .bg(ink(state.fill))
            .hover(move |s| s.bg(ink(hover)))
            .active(move |s| s.bg(ink(pressed)))
            .cursor_pointer()
            .child(pen.label(label, 12., text))
            .child(pen.label(key, 11., text.fade(if main { 0.65 } else { 0.45 })))
    }

    fn buttons(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let pen = self.pen();
        let machine = row.machine.unwrap_or_default();
        let label: SharedString = match &row.action {
            Action::App { windows } if *windows > 1 => "Choose".into(),
            Action::App { .. } | Action::Window | Action::Desktop { .. } => "Open".into(),
            Action::Trouble => {
                let fix = self.state(machine).fix(&self.saved.machines[machine]);
                fix.map_or("Try again", |(label, _)| label).into()
            }
            // One click on the row does it.
            _ => return div(),
        };
        let again = matches!(row.action, Action::Trouble) && label != "Try again";
        let pinned = row.can_pin() && self.is_pinned(row);
        let favorite = self.is_favorite(row);
        line()
            .flex_wrap()
            .gap(pen.px(6.))
            .child(
                self.button("open", label, "↵", true)
                    .on_click(cx.listener(|s, _, _, cx| s.activate(cx))),
            )
            .when(again, |d| {
                d.child(
                    self.button("again", "Try again", "^R", false)
                        .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
                )
            })
            .when(
                matches!(
                    row.action,
                    Action::Desktop {
                        virtual_display: false
                    }
                ),
                |d| {
                    d.child(
                        self.button("other", "Virtual display", "⇧↵", false)
                            .on_click(cx.listener(|s, _, _, cx| s.activate_other(cx))),
                    )
                },
            )
            .when(row.can_pin(), |d| {
                d.child(
                    self.button("pin", if pinned { "Unpin" } else { "Pin" }, "^P", false)
                        .on_click(cx.listener(|s, _, _, cx| s.pin(cx))),
                )
            })
            .when(row.can_pin() && !row.bundle.is_empty(), |d| {
                let label = if favorite { "Unfavorite" } else { "Favorite" };
                d.child(
                    self.button("favorite", label, "^D", false)
                        .on_click(cx.listener(|s, _, _, cx| s.favorite(cx))),
                )
            })
    }

    /// The window itself, or what stands for the selected row.
    fn picture(&self, row: &Row) -> Div {
        let pen = self.pen();
        let radius = px(self.look.corner(10.));
        let frame = line()
            .flex_none()
            .w_full()
            .h(pen.px(PANE * 360. / 560.))
            .justify_center()
            .rounded(radius)
            .overflow_hidden()
            .bg(ink(pen.text.fade(0.04)));
        if let Some(Some(image)) = self.picture_of(row) {
            return frame.child(
                img(image)
                    .size_full()
                    .rounded(radius)
                    .object_fit(ObjectFit::Contain),
            );
        }
        let icon = row.machine.and_then(|i| {
            let app = self.state(i).catalog.apps.get(&row.bundle)?;
            app.icon.clone()
        });
        match icon {
            Some(icon) => frame.child(img(icon).size(pen.px(72.)).flex_none()),
            None => frame.child(pen.symbol(glyph(&row.action), 48., pen.strong, false)),
        }
    }

    /// What there is to know about the selected row.
    fn about(&self, row: &Row) -> (String, String) {
        let machine = row.machine.map(|i| &self.saved.machines[i]);
        let on = machine.map_or(String::new(), |m| format!(" on {}", m.name()));
        let app = row
            .machine
            .and_then(|i| self.state(i).catalog.apps.get(&row.bundle));
        let count: usize = self.states.values().map(|s| s.catalog.apps.len()).sum();
        let text = match &row.action {
            Action::Window => {
                let name = app.map_or("", |app| &app.name);
                if row.name == name {
                    on.trim_start().into()
                } else {
                    format!("{name}{on}")
                }
            }
            Action::App { windows: 0 } if app.is_some_and(|app| app.running) => {
                format!("Running{on}, without a window")
            }
            Action::App { windows: 0 } => format!("Opens{on}"),
            Action::App { windows: 1 } => format!("1 window{on}"),
            Action::App { windows } => format!("{windows} windows{on}"),
            Action::Desktop {
                virtual_display: false,
            } => {
                format!("The whole main display{}", on.replace(" on ", " of "))
            }
            Action::Desktop { .. } => {
                format!("A display of its own{on} that takes the size of the window here")
            }
            Action::Go(place) => match place {
                Place::Apps => format!("{count} apps on all of your computers"),
                Place::Windows { .. } => format!("Everything that is open{on}"),
                Place::Settings(id) => {
                    let name = self.saved.by_id(id).map_or("", Machine::name);
                    format!("Picture, keyboard and what is shared with {name}")
                }
                Place::Computers => {
                    "Add, test or remove the computers that you use from here".into()
                }
                Place::Address(None) => "One that you can reach with SSH".into(),
                Place::Address(_) => "When it has another name or user now".into(),
                Place::Remove(_) => {
                    format!("Also removes its settings and its entries in your {MENU}")
                }
                Place::Computer(_) | Place::Home => self.condition(row.machine),
            },
            Action::Preference(index) => {
                let help = preferences::ALL[*index].help;
                // A search finds the preferences of one of them.
                match machine.filter(|_| self.place == Place::Home && self.saved.machines.len() > 1)
                {
                    Some(machine) => format!("{help}\nFor {}", machine.name()),
                    None => help.into(),
                }
            }
            Action::NextComputer => "Every computer has settings of its own.".into(),
            Action::Wait => "It may have to wake up first.".into(),
            Action::Trouble => match row.machine.and_then(|i| self.state(i).trouble.as_ref()) {
                Some(trouble) => trouble.hint(),
                None => self.condition(row.machine),
            },
            Action::Test => self.condition(row.machine),
            Action::Share => {
                "What others need to open its windows: permissions, and its address".into()
            }
            Action::Save(host) if row.machine.is_none() => format!(
                "Omaportal reaches {host} with your SSH key. If something is missing there, it says so and offers to set it up."
            ),
            Action::Save(_) => "Settings, favorites and pins stay.".into(),
            Action::MakeDefault => "Commands without a name use it.".into(),
            Action::Forget => format!(
                "Its settings, favorites and entries in your {MENU} go, too. Nothing changes over there."
            ),
            Action::Back => "Nothing changes.".into(),
        };
        let title = match &row.action {
            Action::Trouble => match row.machine.and_then(|i| self.state(i).trouble.as_ref()) {
                Some(trouble) => trouble.title(),
                None => row.name.clone(),
            },
            _ => row.name.clone(),
        };
        (title, text)
    }

    /// How a computer is doing, line by line.
    fn condition(&self, machine: Option<usize>) -> String {
        let Some(i) = machine else {
            return String::new();
        };
        let (machine, state) = (&self.saved.machines[i], self.state(i));
        let mut lines = vec![];
        if machine.host != machine.name() {
            lines.push(machine.host.clone());
        }
        if let Some(trouble) = &state.trouble {
            lines.extend([trouble.title(), trouble.hint()]);
        } else if let Some(status) = &state.status {
            lines.push(format!("Answers within {} ms", status.ms));
            if !status.capture {
                lines.push("macOS doesn’t let Omaportal see the screen there yet".into());
            } else if !status.takes_input() {
                lines.push("macOS doesn’t let Omaportal click and type there yet".into());
            }
            lines.extend(state.older.clone());
            lines.push(state.streams.clone());
        }
        if state.loading {
            lines.push("Asking it…".into());
        }
        lines.retain(|line| !line.is_empty());
        lines.join("\n")
    }

    fn pane(&self, row: Option<&Row>, cx: &mut Context<Self>) -> Div {
        let pen = self.pen();
        let mut pane = column()
            .flex_none()
            .w(pen.px(PANE))
            .pt(pen.px(8.))
            .gap(pen.px(14.));
        if let Some(row) = row {
            let (title, text) = self.about(row);
            pane = pane
                .when(row.opens(), |d| d.child(self.picture(row)))
                .child(
                    column()
                        .gap(pen.px(4.))
                        .child(
                            div()
                                .text_size(pen.px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .line_clamp(2)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(pen.px(12.))
                                .text_color(ink(pen.text.fade(0.6)))
                                .children(text.lines().map(|line| div().child(line.to_owned()))),
                        ),
                )
                .child(self.buttons(row, cx));
        }
        pane.child(div().flex_1())
            .children(self.message.as_ref().map(|message| {
                let color = if message.bad {
                    self.look.alarm()
                } else {
                    pen.strong
                };
                div()
                    .text_size(pen.px(12.))
                    .text_color(ink(color))
                    .child(message.text.clone())
            }))
            .child(self.foot(row, cx))
    }

    fn foot(&self, row: Option<&Row>, cx: &mut Context<Self>) -> Div {
        let pen = self.pen();
        let only = (self.saved.machines.len() == 1).then_some(0);
        let machine = row.and_then(|row| row.machine).or(only);
        let status = machine.and_then(|i| {
            let name = self.saved.machines[i].name();
            let state = self.state(i);
            // Two different versions still work, but not everything does.
            match (&state.older, &state.status) {
                (Some(_), _) => Some((format!("Update {name}…"), true)),
                (None, Some(status)) if only.is_some() => {
                    Some((format!("{name} · {} ms", status.ms), false))
                }
                _ => None,
            }
        });
        line()
            .flex_none()
            .h(pen.px(20.))
            .justify_between()
            .child(
                line()
                    .id("keys")
                    .cursor_pointer()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.help = true;
                        cx.notify();
                    }))
                    .child(pen.label("F1  all keys", 11., pen.text.fade(0.4))),
            )
            .children(status.map(|(text, update)| {
                let color = if update {
                    pen.strong
                } else {
                    pen.text.fade(0.4)
                };
                line()
                    .id("status")
                    .child(pen.label(text, 11., color))
                    .when_some(machine.filter(|_| update), |d, i| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |s, _, _, cx| s.fix(i, cx)))
                    })
            }))
    }

    fn help(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let key = |(key, does): (&'static str, &'static str)| {
            let does = does.replace("app menu", MENU);
            let key = match key.strip_prefix("Ctrl ") {
                Some(key) if cfg!(target_os = "macos") => format!("⌘{key}"),
                _ => key.into(),
            };
            line()
                .gap(pen.px(16.))
                .child(
                    pen.label(key, 13., pen.strong)
                        .w(pen.px(140.))
                        .flex_none()
                        .text_right(),
                )
                .child(pen.label(does, 13., pen.text))
        };
        column()
            .id("help")
            .absolute()
            .inset_0()
            .occlude()
            .bg(ink(self.look.menu.background))
            .items_center()
            .justify_center()
            .on_click(cx.listener(|s, _, _, cx| {
                s.help = false;
                cx.notify();
            }))
            .child(column().gap(pen.px(9.)).children(KEYS.map(key)))
    }

    fn close(&self) -> impl IntoElement {
        let pen = self.pen();
        div()
            .id("close")
            .absolute()
            .top(pen.px(8.))
            .right(pen.px(8.))
            .cursor_pointer()
            .on_click(|_, _, cx| cx.quit())
            .child(pen.symbol(CLOSE, 14., pen.text.fade(0.5), false))
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let rows = self.rows();
        let border = self.look.menu.border.colors[0];
        div()
            .flex()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(ink(self.look.menu.background))
            .text_color(ink(pen.text))
            .font_family(self.look.font.clone())
            .line_height(relative(1.4))
            .when(!self.has_border, |d| d.border_1().border_color(ink(border)))
            .px(pen.px(EDGE))
            .pt(pen.px(EDGE))
            .gap(pen.px(24.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .child(self.header(cx))
                    .child(self.list(&rows, cx)),
            )
            .child(self.pane(rows.get(self.selection), cx).pb(pen.px(EDGE)))
            .when(self.help, |d| d.child(self.help(cx)))
            .when(!framed(), |d| d.child(self.close()))
    }
}
