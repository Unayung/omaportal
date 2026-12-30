//! Draws the launcher the way Omarchy's own menus look.
use crate::{
    connection::destination,
    palette::Palette,
    preferences::{self, Value},
    remote::ApplicationInfo,
    rows::{Action, Heading, Place, Row},
    settings::{Machine, ShortcutOwner},
};
use gpui::{prelude::*, *};
use omaportal_session::{
    look::{Color, Look},
    pins::MENU,
    shortcuts::Rules,
};
use std::sync::Arc;

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 560.;
/// Beside the list, and around everything.
const PANE: f32 = 292.;
const EDGE: f32 = 20.;
const INSET: f32 = 12.;
const FADE: f32 = 28.;
/// Apps are tiles, this many in a row.
pub const COLUMNS: usize = 7;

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

/// In the middle of the screen. GPUI's own way leaves out the menu bar and the Dock.
pub fn middle(size: Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    cx.primary_display().map_or_else(
        || Bounds::new(Point::default(), size),
        |screen| Bounds::centered_at(screen.bounds().center(), size),
    )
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

/// Covers the whole screen, bars too, and gets every key, as Omarchy's own menus do.
/// The launcher draws its panel in the middle of that.
#[cfg(target_os = "linux")]
pub fn overlay(cx: &App) -> WindowOptions {
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
    // Without a size, it gets that of the screen.
    let everything = Bounds::new(Point::default(), Size::default());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(everything)),
        app_id: Some("omaportal-launcher".into()),
        titlebar: None,
        display_id: visible_screen(cx),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "omaportal-launcher".into(),
            layer: Layer::Overlay,
            anchor: Anchor::all(),
            exclusive_zone: Some(px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

/// None leaves the choice to the desktop. Whoever uses this computer from another one
/// may have the focus of Hyprland on a screen that nobody sees here.
#[cfg(target_os = "linux")]
fn visible_screen(cx: &App) -> Option<DisplayId> {
    let name = instead(&omaportal_session::hyprland::ask("j/monitors")?)?;
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, name.as_bytes());
    let screens = cx.displays();
    let screen = screens.iter().find(|s| s.uuid().is_ok_and(|u| u == id));
    screen.map(|screen| screen.id())
}

/// Another screen, if the one with the focus only shows a window to somebody else.
/// Whoever uses the whole desktop from there sees the launcher on theirs.
#[cfg(target_os = "linux")]
fn instead(screens: &serde_json::Value) -> Option<String> {
    // On a laptop, ours are called like its own.
    fn ours(name: &str) -> Option<&str> {
        let name = name.strip_prefix("eDP-").unwrap_or(name);
        name.strip_prefix("omaportal-")
    }
    let screens = screens.as_array()?;
    let focused = screens.iter().find(|s| s["focused"] == true)?;
    // Those of whole desktops have no number.
    ours(focused["name"].as_str()?)?.parse::<u32>().ok()?;
    let mut names = screens.iter().filter_map(|s| s["name"].as_str());
    names.find(|name| ours(name).is_none()).map(str::to_owned)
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
const PHONE: &str = "M7 2h10v20H7zM11 19h2";
const GRID: &str = "M4 4h5v5H4zM15 4h5v5h-5zM4 15h5v5H4zM15 15h5v5h-5z";
const STAR: &str = "M12 2l3.1 6.3L22 9.4l-5 4.8 1.2 6.8-6.2-3.2L5.8 21 7 14.2 2 9.4l6.9-1.1z";
const CLOCK: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18M12 7v5l3 2";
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
        let hex = part(color.red) << 16 | part(color.green) << 8 | part(color.blue);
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

/// An icon that may be larger here than it was sent. GPUI leaves no space between pictures in
/// its memory. When it enlarges one, its outermost pixels are mixed with those of another.
fn enlarged(icon: Arc<Image>, size: Pixels) -> impl IntoElement {
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
        let Some(image) = icon.use_render_image(window, cx) else {
            return;
        };
        let scale = window.scale_factor();
        let inside = bounds
            .map_origin(|at| (at * scale).floor() / scale)
            .map_size(|size| (size * scale).ceil() / scale)
            .inset(px(1. / scale));
        window.with_content_mask(Some(ContentMask { bounds: inside }), |window| {
            // Without it, there is still the name.
            let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
        });
    };
    canvas(|_, _, _| (), paint).size(size).flex_none()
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
            Place::Apps { .. } => GRID,
            Place::Windows { .. } => WINDOW,
            Place::Settings(_) | Place::Shortcuts(_) => SLIDERS,
            Place::Address(None) => ADD,
            Place::Address(_) => PENCIL,
            Place::Remove(_) => TRASH,
            Place::Home | Place::Computers | Place::Computer(_) => LAPTOP,
        },
        Action::Preference(_) | Action::Shortcut(_) | Action::NextComputer => SLIDERS,
        Action::Wait => SIGNAL,
        Action::Trouble => WARNING,
        Action::Test => REFRESH,
        Action::Share => DISPLAY,
        Action::Save(_) => ADD,
        Action::SavePhone(_) => PHONE,
        Action::MakeDefault => CHECK,
        Action::Forget => TRASH,
        Action::Back => BACK,
    }
}

const KEYS: [(&str, &str); 15] = [
    ("Enter", "Open or change what is selected"),
    ("Shift Enter", "Open a desktop on a virtual display"),
    ("Tab", "Next computer or group, or other apps"),
    ("Left, Right", "Change a value, go in or back"),
    ("Esc", "Clear, go back or close"),
    ("Ctrl P", "Pin to your app menu"),
    ("Ctrl D", "Keep as a favorite"),
    ("Ctrl K", "Quit the app, when pressed twice"),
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
            Place::Apps { machine, .. } => format!("Apps on {}…", name(machine)),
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
            Place::Shortcuts(id) => format!("Shortcuts for {}…", name(id)),
            Place::Computers => "Computers…".into(),
            Place::Computer(id) => format!("{}…", name(id)),
            Place::Address(None) => "Name of the computer, or user@name…".into(),
            Place::Address(Some(id)) if self.is_phone(id) => format!("New name of {}…", name(id)),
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
                    let _ = line.paint(
                        point(origin.x + gap, origin.y),
                        height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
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
            .children(self.choice(cx))
    }

    /// All apps of a computer, or only what somebody added to its system.
    fn choice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let pen = self.pen();
        let (all, added) = self.sets()?;
        let fewer = matches!(self.place, Place::Apps { added: true, .. });
        // What is shown already has nothing to click.
        let set = |id, name: String, size: f32, shown: bool| {
            let color = if shown {
                pen.strong
            } else {
                pen.text.fade(0.5)
            };
            line()
                .id(id)
                .when(!shown, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(|s, _, _, cx| s.swap_sets(cx)))
                })
                .child(pen.label(name, size, color))
        };
        let choice = line()
            .flex_none()
            .gap(pen.px(14.))
            .child(set("all", format!("All {all}"), 12., !fewer))
            .child(set("added", format!("Installed {added}"), 12., fewer))
            .child(set("tab", "Tab".into(), 11., false));
        Some(choice)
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
            Action::Shortcut(index) => {
                let owner = match self.decided(row, *index) {
                    Some((ShortcutOwner::App, _)) => "The app",
                    _ => "This desktop",
                };
                end.child(value(owner.into()))
            }
            Action::NextComputer => end.child(value(row.note.clone())),
            Action::Go(_) => end
                .child(pen.label(row.note.clone(), 11., dim))
                .child(pen.symbol(NEXT, 12., pen.text.fade(0.36), false)),
            Action::Trouble if matches!(self.place, Place::Computer(_)) => {
                end.child(pen.label(row.note.clone(), 11., dim))
            }
            Action::Trouble => end.child(pen.label(row.note.clone(), 12., pen.strong)),
            Action::App { windows } => {
                let favorite = self.is_favorite(row);
                // Nothing else brings an app to the first place.
                let recent = !favorite && self.place == Place::Home && self.query.is_empty();
                end.when(*windows == 0 && self.runs(row), |d| d.child(self.dot()))
                    .when(favorite, |d| d.child(pen.symbol(STAR, 12., dim, true)))
                    .when(recent, |d| d.child(pen.symbol(CLOCK, 12., dim, false)))
            }
            _ => end,
        }
    }

    /// Quits the app of the selected row.
    fn quits(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let hover = ink(self.look.hot.fill);
        let sign = if self.is_quitting(row) {
            pen.label("Quit?", 12., self.look.warning)
                .into_any_element()
        } else {
            pen.symbol(CLOSE, 12., pen.text.fade(0.5), false)
                .into_any_element()
        };
        line()
            .id("quits")
            .flex_none()
            .h(pen.px(24.))
            .min_w(pen.px(24.))
            .px(pen.px(6.))
            .justify_center()
            .rounded(px(self.look.corner(6.)))
            .hover(move |s| s.bg(hover))
            .child(sign)
            .on_click(cx.listener(|s, e, _, cx| {
                // The row below would open it.
                cx.stop_propagation();
                s.click_quits(e, cx)
            }))
    }

    /// Nobody has asked twice with a double click.
    fn click_quits(&mut self, e: &ClickEvent, cx: &mut Context<Self>) {
        if e.click_count() == 1 {
            self.quit(cx)
        }
    }

    fn app(&self, row: &Row) -> Option<&ApplicationInfo> {
        self.state(row.machine?).catalog.apps.get(&row.bundle)
    }

    fn runs(&self, row: &Row) -> bool {
        self.app(row).is_some_and(|app| app.running)
    }

    /// Something runs.
    fn dot(&self) -> Div {
        let pen = self.pen();
        let dot = div().flex_none().size(pen.px(5.)).rounded_full();
        dot.bg(ink(pen.text.fade(0.5)))
    }

    /// Selects this entry when the pointer moves there, and opens it with a click.
    fn reacts(&self, i: usize, entry: Div, cx: &mut Context<Self>) -> Stateful<Div> {
        entry
            .id(("entry", i))
            .cursor_pointer()
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                s.point(i, e.position, cx);
            }))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.selection != i {
                    s.select(i, cx);
                }
                s.activate(cx);
            }))
    }

    fn row(&self, i: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let active = i == self.selection;
        let color = if active {
            self.look.selected_text
        } else {
            pen.text
        };
        let icon = self.app(row).and_then(|app| app.icon.clone());
        let slot = match (icon, &row.action) {
            (Some(icon), _) => Some(img(icon).size(pen.px(26.)).flex_none().into_any_element()),
            // Their names say it all.
            (
                None,
                Action::Preference(_)
                | Action::Shortcut(_)
                | Action::NextComputer
                | Action::Go(Place::Shortcuts(_)),
            ) => None,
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
        // What it does is beside the list as well.
        let whole = matches!(row.action, Action::Shortcut(_));
        let entry = line()
            .h(pen.px(46.))
            .rounded(px(pen.radius.min(23.)))
            .px(pen.px(INSET))
            .gap(pen.px(INSET))
            .when(active, |d| d.bg(ink(self.look.selected)))
            .children(slot)
            .child(
                pen.label(row.name.clone(), 15., color)
                    .font_weight(FontWeight::MEDIUM)
                    .map(|name| {
                        if whole {
                            name.flex_none()
                        } else {
                            name.flex_shrink_1()
                        }
                    })
                    .min_w_0(),
            )
            .when(beside && !row.note.is_empty(), |d| {
                d.child(pen.label(row.note.clone(), 11., pen.text.fade(0.5)).map(
                    |note| match whole {
                        true => note.flex_shrink_1().min_w_0(),
                        false => note.flex_none().max_w(relative(0.45)),
                    },
                ))
            })
            .child(div().flex_1())
            .child(self.tail(row, active))
            .when(active && self.can_quit(row), |d| {
                d.child(self.quits(row, cx))
            });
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
            .child(self.reacts(i, entry, cx))
    }

    /// An app among many others.
    fn tile(&self, i: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let active = i == self.selection;
        let color = if active {
            self.look.selected_text
        } else {
            pen.text
        };
        let icon = match self.app(row).and_then(|app| app.icon.clone()) {
            Some(icon) => enlarged(icon, pen.px(40.)).into_any_element(),
            None => pen
                .symbol(glyph(&row.action), 26., pen.text.fade(0.5), false)
                .into_any_element(),
        };
        let marks = line()
            .absolute()
            .top_0()
            .left(pen.px(44.))
            .h(pen.px(10.))
            .gap(pen.px(4.))
            .when(self.runs(row), |d| d.child(self.dot()))
            .when(self.is_favorite(row), |d| {
                d.child(pen.symbol(STAR, 10., pen.text.fade(0.5), true))
            });
        let icon = line()
            .relative()
            .flex_none()
            .size(pen.px(40.))
            .justify_center()
            .child(icon)
            .child(marks);
        // Many names need a second line, and the few long ones get no more.
        let name = div()
            .w_full()
            .h(pen.px(28.))
            .overflow_hidden()
            .text_center()
            .text_size(pen.px(11.))
            .line_height(pen.px(14.))
            .text_color(ink(color))
            .child(row.name.clone());
        let tile = column()
            .flex_none()
            .w(relative(1. / COLUMNS as f32))
            .h(pen.px(84.))
            .pt(pen.px(8.))
            .px(pen.px(4.))
            .gap(pen.px(4.))
            .items_center()
            .rounded(px(pen.radius.min(23.)))
            .when(active, |d| d.bg(ink(self.look.selected)))
            .child(icon)
            .child(name);
        self.reacts(i, tile, cx)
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
        if self.tiled() {
            for (n, tiles) in rows.chunks(COLUMNS).enumerate() {
                let mut line = line().flex_none();
                for (i, row) in tiles.iter().enumerate() {
                    line = line.child(self.tile(n * COLUMNS + i, row, cx));
                }
                entries.push(line.into_any_element());
            }
        } else {
            for (i, row) in rows.iter().enumerate() {
                entries.push(self.row(i, row, cx).into_any_element());
            }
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
                        list.max_offset().y - hidden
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

    fn is_phone(&self, id: &str) -> bool {
        self.saved.by_id(id).is_some_and(Machine::is_phone)
    }

    /// Why the list is empty.
    fn nothing(&self) -> (&'static str, String) {
        let typed = self.query.trim();
        match &self.place {
            Place::Address(_) if typed.is_empty() => {
                (LAPTOP, "Type the name that you would use with ssh.".into())
            }
            Place::Address(Some(id)) if self.is_phone(id) => {
                let rule = "Type its new name, from letters, digits and dashes.";
                (PHONE, rule.into())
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
                ) && self.has_other(row),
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
            .when(self.can_quit(row), |d| {
                let label = if self.is_quitting(row) {
                    "Quit?"
                } else {
                    "Quit"
                };
                d.child(
                    self.button("quit", label, "^K", false)
                        .on_click(cx.listener(|s, e, _, cx| s.click_quits(e, cx))),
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
        match self.app(row).and_then(|app| app.icon.clone()) {
            Some(icon) => frame.child(enlarged(icon, pen.px(72.))),
            None => frame.child(pen.symbol(glyph(&row.action), 48., pen.strong, false)),
        }
    }

    /// Who gets a shortcut of this desktop in apps of that computer, and what that
    /// means.
    fn decided(&self, row: &Row, index: usize) -> Option<(ShortcutOwner, String)> {
        let list = self.shortcuts()?;
        let owners = &self.saved.machines[row.machine?].settings.shortcut_owners;
        let rules = Rules {
            list: &list,
            owners,
        };
        let bind = &list.binds[index];
        let owner = rules.owner(bind);
        let text = match (owner, rules.sent_with_ctrl(bind)) {
            (ShortcutOwner::App, _) => {
                format!("The app gets {} instead.", bind.on_a_mac(rules.sent(bind)))
            }
            (ShortcutOwner::Desktop, Some(held)) => {
                let app = bind.on_a_mac(held);
                format!("This desktop does it. With Ctrl as well, the app gets {app}.")
            }
            (ShortcutOwner::Desktop, None) => "This desktop does it.".into(),
        };
        Some((owner, format!("{}\n{text}", bind.about)))
    }

    /// What there is to know about the selected row.
    fn about(&self, row: &Row) -> (String, String) {
        let machine = row.machine.map(|i| &self.saved.machines[i]);
        let on = machine.map_or(String::new(), |m| format!(" on {}", m.name()));
        let app = self.app(row);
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
            Action::Desktop { .. } if machine.is_some_and(Machine::is_phone) => {
                "The whole phone, with whatever it shows now".into()
            }
            Action::Desktop {
                virtual_display: false,
            } => {
                format!("The whole main display{}", on.replace(" on ", " of "))
            }
            Action::Desktop { .. } => {
                format!("A display of its own{on} that takes the size of the window here")
            }
            Action::Go(place) => match place {
                Place::Apps { .. } => format!("Everything that is installed{on}"),
                Place::Windows { .. } => format!("Everything that is open{on}"),
                Place::Settings(id) => {
                    let name = self.saved.by_id(id).map_or("", Machine::name);
                    format!("Picture, keyboard and what is shared with {name}")
                }
                Place::Shortcuts(_) => {
                    "Choose who gets each one. With Ctrl as well, the app gets what this desktop keeps."
                        .into()
                }
                Place::Computers => {
                    "Add, test or remove the computers that you use from here".into()
                }
                Place::Address(None) if self.phones.is_some() => {
                    "One that you can reach with SSH, or a phone on a cable".into()
                }
                Place::Address(None) => "One that you can reach with SSH".into(),
                Place::Address(Some(id)) if self.is_phone(id) => "What it is called here".into(),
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
            Action::Shortcut(index) => {
                let decided = self.decided(row, *index);
                decided.map_or(String::new(), |(_, text)| text)
            }
            Action::NextComputer => "Every computer has settings of its own.".into(),
            Action::Wait if self.place == Place::Address(None) => match &self.phones {
                Some(Err(why)) => why.clone(),
                _ => "Connect it to this computer, unlock it, and choose Trust there.".into(),
            },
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
            Action::SavePhone(_) => "Its screen opens in a window here, and takes your pointer and keyboard. That needs iOS 27, and Developer Mode in its settings. Nothing gets installed there.".into(),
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

    /// The same below tiles, in one line.
    fn bar(&self, row: Option<&Row>, cx: &mut Context<Self>) -> Div {
        let pen = self.pen();
        let about = row.map(|row| self.about(row));
        let (title, text) = about.unwrap_or_default();
        let (text, color) = match &self.message {
            Some(message) if message.bad => (message.text.clone(), self.look.alarm()),
            Some(message) => (message.text.clone(), pen.strong),
            None => (text, pen.text.fade(0.6)),
        };
        line()
            .flex_none()
            .h(pen.px(56.))
            .px(pen.px(INSET))
            .gap(pen.px(12.))
            .border_t_1()
            .border_color(ink(pen.text.fade(0.14)))
            .child(
                pen.label(title, 14., pen.text)
                    .font_weight(FontWeight::MEDIUM)
                    .min_w_0(),
            )
            .child(pen.label(text, 12., color).min_w_0())
            .child(div().flex_1())
            .children(row.map(|row| self.buttons(row, cx).flex_none()))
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
            .when(self.layered, |d| d.rounded(px(self.look.radius)))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pen = self.pen();
        let rows = self.rows();
        let selected = rows.get(self.selection);
        let tiled = self.tiled();
        let border = &self.look.menu.border;
        let color = ink(border.colors[0]);
        let panel = div()
            .flex()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(ink(self.look.menu.background))
            .text_color(ink(pen.text))
            .font_family(self.look.font.clone())
            .line_height(relative(1.4))
            .when(!self.has_border, |d| d.border_1().border_color(color))
            .when(self.layered, |d| {
                let screen = window.viewport_size();
                let room = gpui::size(screen.width - px(64.), screen.height - px(64.));
                let size = size(&self.look, cx).min(&room);
                d.w(size.width)
                    .h(size.height)
                    .flex_none()
                    .border(px(border.width))
                    .border_color(color)
                    .rounded(px(self.look.radius))
                    .on_mouse_down_out(cx.listener(|s, _, _, cx| s.leave(cx)))
            })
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
                    .child(self.list(&rows, cx))
                    .when(tiled, |d| d.child(self.bar(selected, cx))),
            )
            .when(!tiled, |d| {
                d.child(self.pane(selected, cx).pb(pen.px(EDGE)))
            })
            .when(self.help, |d| d.child(self.help(cx)))
            .when(!framed(), |d| d.child(self.close()));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(panel)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::instead;
    use serde_json::json;

    #[test]
    fn opens_where_somebody_sees_it() {
        for (focused, others, expected) in [
            ("omaportal-1", &["DP-2"] as &[_], Some("DP-2")),
            ("eDP-omaportal-1", &["eDP-1"], Some("eDP-1")),
            ("omaportal-1", &["omaportal-desktop", "DP-2"], Some("DP-2")),
            ("omaportal-1", &["omaportal-2"], None),
            ("DP-2", &["omaportal-1"], None),
            ("omaportal-desktop", &["DP-2"], None),
            ("eDP-omaportal-desktop", &["eDP-1"], None),
        ] {
            let others = others
                .iter()
                .map(|name| json!({"name": name, "focused": false}));
            let focus = json!({"name": focused, "focused": true});
            let screens = others.chain([focus]).collect();
            assert_eq!(instead(&screens).as_deref(), expected, "{focused}");
        }
    }
}
