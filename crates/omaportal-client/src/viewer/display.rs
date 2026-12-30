use super::{
    geometry::Geometry,
    keys::{Keyboard, Rect},
    overlay::{self, Banner, Bar, Card, DraftStyle, List},
    stream::Shape,
    style::{self, style},
    system::{self, canvas::Image, codec::Frame, screen::Screen},
};
use crate::protocol::{Scale, Size};

use anyhow::{Result, ensure};
use omaportal_session::look::Color;
use sdl3_sys::everything::*;
use std::{
    ffi::CStr,
    ptr::{null, null_mut},
};
unsafe extern "C" {
    fn omaportal_window_icon(window: *mut SDL_Window, png: *const u8, len: usize);
}

pub(super) unsafe fn renderer(window: *mut SDL_Window) -> *mut SDL_Renderer {
    unsafe {
        let preferred = SDL_CreateRenderer(window, null());
        if !preferred.is_null() {
            return preferred;
        }
        eprintln!("SDL renderer unavailable: {}. Trying software", error());
        SDL_CreateRenderer(window, c"software".as_ptr())
    }
}

pub fn error() -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        unsafe { CStr::from_ptr(SDL_GetError()) }.to_string_lossy()
    )
}
/// Whether somebody looks at the windows. Tests and scripts have none.
pub fn on_desktop() -> bool {
    let driver = unsafe { SDL_GetCurrentVideoDriver() };
    !driver.is_null() && system::DESKTOPS.contains(&unsafe { CStr::from_ptr(driver) })
}
pub fn wake() {
    unsafe {
        let mut e: SDL_Event = std::mem::zeroed();
        e.r#type = SDL_EVENT_USER.0;
        SDL_PushEvent(&mut e);
    }
}
/// SDL runs for as long as this exists.
pub struct Sdl(());
impl Sdl {
    pub fn init(bench: bool) -> Result<Self> {
        unsafe {
            if bench {
                SDL_SetHint(SDL_HINT_APP_ID, c"omaportal-benchmark".as_ptr());
            }
            SDL_SetHint(SDL_HINT_MOUSE_DPI_SCALE_CURSORS, c"1".as_ptr());
            // The click that focuses a window counts, like in other apps here.
            SDL_SetHint(SDL_HINT_MOUSE_FOCUS_CLICKTHROUGH, c"1".as_ptr());
            // This computer locks as usual. awake.rs has the exception.
            SDL_SetHint(SDL_HINT_VIDEO_ALLOW_SCREENSAVER, c"1".as_ptr());
            // We draw what an input method composes, but not its candidates.
            SDL_SetHint(SDL_HINT_IME_IMPLEMENTED_UI, c"composition".as_ptr());
            // The numeric keypad types what Num Lock says, like on a laptop.
            SDL_SetHint(
                SDL_HINT_KEYCODE_OPTIONS,
                c"french_numbers,latin_letters,hide_numpad".as_ptr(),
            );
        }
        ensure!(system::start(), error());
        Ok(Self(()))
    }
    pub fn primary(&self) -> Result<Size> {
        unsafe {
            let mode = SDL_GetCurrentDisplayMode(SDL_GetPrimaryDisplay())
                .as_ref()
                .ok_or_else(error)?;
            let pixels = |n: i32| (n as f32 * mode.pixel_density).round() as i32 & !1;
            Ok(Size(pixels(mode.w), pixels(mode.h)))
        }
    }
}
impl Drop for Sdl {
    fn drop(&mut self) {
        unsafe { SDL_Quit() }
    }
}

// Textures are children of the renderer. Each overlay holds just its most
// recent rasterization and reuses its GPU allocation when state changes.
struct Layer<T> {
    // What it shows, and in which look.
    state: Option<(u32, T)>,
    texture: *mut SDL_Texture,
    size: (i32, i32),
}
pub(super) unsafe fn upload_surface(
    texture: *mut SDL_Texture,
    surface: &mut Image,
) -> Result<()> {
    let pitch = surface.stride();
    ensure!(
        unsafe { SDL_UpdateTexture(texture, null(), surface.data()?.as_ptr().cast(), pitch) },
        error()
    );
    Ok(())
}

/// How a picture gets into the window. If only a few pixels are missing, it stays as it
/// is, because text gets blurred by even a little scaling.
fn presentation(picture: Size, room: Size) -> SDL_RendererLogicalPresentation {
    let nearly = |picture, room| (picture..picture + 32).contains(&room);
    if nearly(picture.0, room.0) && nearly(picture.1, room.1) {
        SDL_LOGICAL_PRESENTATION_INTEGER_SCALE
    } else {
        SDL_LOGICAL_PRESENTATION_LETTERBOX
    }
}

unsafe fn set_letterbox(r: *mut SDL_Renderer, size: Size) -> Result<()> {
    let mut room = Size(0, 0);
    ensure!(
        unsafe {
            SDL_GetRenderOutputSize(r, &mut room.0, &mut room.1)
                && SDL_SetRenderLogicalPresentation(r, size.0, size.1, presentation(size, room))
        },
        error()
    );
    Ok(())
}

/// Draw in the window's own units, over the whole of it, until set_letterbox.
unsafe fn window_units(
    r: *mut SDL_Renderer,
    Size(w, h): Size,
) -> Result<impl Fn(Rect) -> SDL_FRect> {
    let (mut pw, mut ph) = (0, 0);
    ensure!(
        unsafe {
            SDL_GetRenderOutputSize(r, &mut pw, &mut ph)
                && SDL_SetRenderLogicalPresentation(r, 0, 0, SDL_LOGICAL_PRESENTATION_DISABLED)
        },
        error()
    );
    let (sx, sy) = (f64::from(pw) / f64::from(w), f64::from(ph) / f64::from(h));
    style::fit(sx, unsafe { zoom(SDL_GetRenderWindow(r)) });
    Ok(move |Rect(x, y, w, h): Rect| SDL_FRect {
        x: (x * sx) as f32,
        y: (y * sy) as f32,
        w: (w * sx) as f32,
        h: (h * sy) as f32,
    })
}

/// How many units this window needs for each one of a design. Only Windows counts in pixels
/// everywhere, and needs more than one.
pub(super) unsafe fn zoom(window: *mut SDL_Window) -> f64 {
    let pixels = unsafe { SDL_GetWindowDisplayScale(window) };
    let density = unsafe { SDL_GetWindowPixelDensity(window) };
    if pixels > 0. && density > 0. {
        f64::from(pixels / density)
    } else {
        1.
    }
}

/// Around a picture of another shape is the color of the desktop's windows, or
/// black where there is no desktop to see.
pub(super) unsafe fn clear(r: *mut SDL_Renderer, full: bool) -> Result<()> {
    let color = if full {
        Color::rgb(0)
    } else {
        style().look.background
    };
    ensure!(
        unsafe {
            SDL_SetRenderDrawColorFloat(r, color.red, color.green, color.blue, 1.)
                && SDL_RenderClear(r)
        },
        error()
    );
    Ok(())
}

/// What is below isn't up to date.
unsafe fn veil(r: *mut SDL_Renderer) -> Result<()> {
    let color = style().look.background;
    ensure!(
        unsafe {
            SDL_SetRenderDrawBlendMode(r, SDL_BLENDMODE_BLEND)
                && SDL_SetRenderDrawColorFloat(r, color.red, color.green, color.blue, 0.7)
                && SDL_RenderFillRect(r, null())
        },
        error()
    );
    Ok(())
}

fn initial_size(size: Size, floating: bool, geometry: Option<&Geometry>) -> Size {
    let (bounds, zoom) = first_display();
    let times = |Size(w, h): Size, by: f64| {
        Size(
            (f64::from(w) * by).round() as i32,
            (f64::from(h) * by).round() as i32,
        )
    };
    let default = if floating {
        let raw = Size((size.0 / 2).max(160), (size.1 / 2).max(100));
        let Size(w, h) = times(bounds, 1. / zoom);
        let max = Size(
            if w > 0 { (w * 85 / 100).max(320) } else { 1200 },
            if h > 0 { (h * 85 / 100).max(240) } else { 900 },
        );
        let fitted = super::geometry::fit_within(raw, max);
        Size(fitted.0.max(160), fitted.1.max(100))
    } else {
        let w = 1200.min(1000 * size.0 / size.1).max(160);
        Size(w, (w * size.1 / size.0).clamp(100, 1200))
    };
    let default = times(default, zoom);
    geometry.map_or(default, |g| g.initial(default, bounds))
}

/// The room on the display where new windows open, and how many units they need there for
/// each one of a design.
pub(super) fn first_display() -> (Size, f64) {
    let mut room = SDL_Rect::default();
    let zoom = unsafe {
        let display = SDL_GetPrimaryDisplay();
        SDL_GetDisplayUsableBounds(display, &mut room);
        SDL_GetDisplayContentScale(display)
    };
    (
        Size(room.w, room.h),
        if zoom > 0. { zoom.into() } else { 1. },
    )
}

impl<T: Clone + Eq> Layer<T> {
    fn new() -> Self {
        Self {
            state: None,
            texture: null_mut(),
            size: (0, 0),
        }
    }
    /// Pixel for pixel, unless there is too little room for that.
    fn sharp(&self, at: SDL_FRect) -> SDL_FRect {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if (at.w - w).abs() > 2. || (at.h - h).abs() > 2. {
            return at;
        }
        SDL_FRect {
            x: at.x.round(),
            y: at.y.round(),
            w,
            h,
        }
    }
    fn draw(
        &mut self,
        renderer: *mut SDL_Renderer,
        state: T,
        paint: fn(T) -> Result<Image>,
        dest: SDL_FRect,
    ) -> Result<()> {
        unsafe {
            let turn = style().turn;
            let same = |(before, shown): &(u32, T)| *before == turn && *shown == state;
            if !self.state.as_ref().is_some_and(same) {
                let mut surface = paint(state.clone())?;
                let size = (surface.width(), surface.height());
                if self.size != size {
                    if !self.texture.is_null() {
                        SDL_DestroyTexture(self.texture);
                    }
                    self.size = size;
                    self.texture = SDL_CreateTexture(
                        renderer,
                        SDL_PIXELFORMAT_ARGB8888,
                        SDL_TEXTUREACCESS_STATIC,
                        surface.width(),
                        surface.height(),
                    );
                    ensure!(
                        !self.texture.is_null()
                            && SDL_SetTextureBlendMode(
                                self.texture,
                                SDL_BLENDMODE_BLEND_PREMULTIPLIED
                            ),
                        error()
                    );
                }
                upload_surface(self.texture, &mut surface)?;
                self.state = Some((turn, state));
            }
            ensure!(
                SDL_RenderTexture(renderer, self.texture, null(), &self.sharp(dest)),
                error()
            );
        }
        Ok(())
    }
}
/// What is drawn over the picture of the Mac.
pub struct Overlays {
    pub bar: Bar,
    pub keyboard: Keyboard,
    pub banner: Option<Banner>,
    pub commands: Option<List>,
}
pub struct Display {
    pub(super) window: *mut SDL_Window,
    renderer: *mut SDL_Renderer,
    screen: Screen,
    pub size: Size,
    /// What the Mac said when the session began.
    /// The screen holds a picture of the Mac.
    pub live: bool,
    /// How many there were.
    pub pictures: u64,
    floating: bool,
    bar: Layer<Bar>,
    keyboard: Layer<Keyboard>,
    banner: Layer<Banner>,
    grab_error: std::cell::Cell<Option<(std::time::Instant, &'static str)>>,
    notice: Layer<&'static str>,
    card: Layer<Card>,
    commands: Layer<List>,
    composition: Layer<DraftStyle>,
    // What the input method is composing, and where that is drawn.
    pub(super) draft: std::cell::RefCell<Option<(DraftStyle, Rect)>>,
    cursor: *mut SDL_Cursor,
    pub changes: u32,
    pub geometry: Option<Geometry>,
    pub(super) extras: system::Extras,
}
impl Drop for Display {
    fn drop(&mut self) {
        self.extras = Default::default();
        unsafe {
            SDL_SetCursor(SDL_GetDefaultCursor());
            if !self.cursor.is_null() {
                SDL_DestroyCursor(self.cursor)
            }
            self.screen.close();
            if !self.renderer.is_null() {
                SDL_DestroyRenderer(self.renderer)
            }
            SDL_DestroyWindow(self.window)
        }
    }
}
impl Display {
    pub fn new(
        size: Size,
        control: bool,
        windowed: bool,
        bench: bool,
        floating: bool,
        geometry: Option<Geometry>,
    ) -> Result<Self> {
        let mut flags = SDL_WINDOW_HIGH_PIXEL_DENSITY | SDL_WINDOW_RESIZABLE;
        if bench {
            flags |= SDL_WINDOW_NOT_FOCUSABLE;
        } else if !windowed {
            flags |= SDL_WINDOW_FULLSCREEN;
        }
        if cfg!(test) && on_desktop() {
            // Whoever works there sees nothing of it.
            flags |= SDL_WINDOW_HIDDEN;
        }
        let title = if control {
            c"Omaportal"
        } else {
            c"Omaportal  ·  View only"
        };
        unsafe {
            let initial = initial_size(size, floating, geometry.as_ref());
            let window = SDL_CreateWindow(title.as_ptr(), initial.0, initial.1, flags);
            ensure!(!window.is_null(), error());
            let renderer = renderer(window);
            let mut d = Self {
                window,
                renderer,
                screen: Screen::new(renderer),
                size,
                live: false,
                pictures: 0,
                floating,
                bar: Layer::new(),
                keyboard: Layer::new(),
                banner: Layer::new(),
                notice: Layer::new(),
                card: Layer::new(),
                commands: Layer::new(),
                composition: Layer::new(),
                draft: Default::default(),
                grab_error: Default::default(),
                cursor: null_mut(),
                changes: 0,
                geometry,
                extras: Default::default(),
            };
            ensure!(!d.renderer.is_null(), error());
            d.show_all();
            d.resize(size)?;
            if control {
                SDL_ShowCursor();
            }
            Ok(d)
        }
    }
    /// This window has just opened, and belongs in front. If it isn't the first of its
    /// app, it only follows that one.
    pub fn arrive(&self, first: bool) {
        system::arrive(self.window, first);
    }
    /// The Mac answered. This is how large its picture will be.
    pub fn expect(&mut self, size: Size) -> Result<()> {
        unsafe {
            eprintln!(
                "{}x{} via {} / {}",
                size.0,
                size.1,
                CStr::from_ptr(SDL_GetCurrentVideoDriver()).to_string_lossy(),
                CStr::from_ptr(SDL_GetRendererName(self.renderer)).to_string_lossy()
            );
            // The last picture stays until the next one arrives.
            if self.size == size {
                return Ok(());
            }
            // A window that opened early guessed.
            if !self.live && !self.geometry.as_ref().is_some_and(Geometry::remembers) {
                let Size(w, h) = initial_size(size, self.floating, self.geometry.as_ref());
                SDL_SetWindowSize(self.window, w, h);
                self.show_all();
            }
        }
        self.resize(size)
    }
    /// Somebody has to be able to reach every edge of a new window, and its title above all.
    fn show_all(&self) {
        let (mut room, mut x, mut y, mut top, mut bottom) = (SDL_Rect::default(), 0, 0, 0, 0);
        let known = unsafe {
            SDL_GetDisplayUsableBounds(SDL_GetDisplayForWindow(self.window), &mut room)
                && SDL_GetWindowPosition(self.window, &mut x, &mut y)
                && SDL_GetWindowBordersSize(
                    self.window,
                    &mut top,
                    null_mut(),
                    &mut bottom,
                    null_mut(),
                )
        };
        if !known || self.full() {
            return;
        }
        let high = room.h - top - bottom;
        let size = self.window_size();
        let Size(w, h) = super::geometry::fit_within(size, Size(room.w, high));
        let within = |from: i32, length: i32, first: i32, room: i32| {
            from >= first && from + length <= first + room
        };
        if size == Size(w, h) && within(x, w, room.x, room.w) && within(y - top, h, room.y, high) {
            return;
        }
        unsafe {
            SDL_SetWindowSize(self.window, w, h);
            let (x, y) = (room.x + (room.w - w) / 2, room.y + top + (high - h) / 2);
            SDL_SetWindowPosition(self.window, x, y);
        }
    }
    pub fn title(&self, label: &str, host: &str, allowed: bool) -> Result<()> {
        let suffix = if allowed { "" } else { " · View only" };
        // The whole of a phone has no other name.
        let place = if label == host {
            ""
        } else {
            &format!("  ·  {host}")
        };
        let text = std::ffi::CString::new(format!("{label}{place}{suffix}"))?;
        ensure!(
            unsafe { SDL_SetWindowTitle(self.window, text.as_ptr()) },
            error()
        );
        Ok(())
    }
    pub fn icon(&self, png: &[u8]) {
        unsafe { omaportal_window_icon(self.window, png.as_ptr(), png.len()) }
    }
    pub fn resize(&mut self, size: Size) -> Result<()> {
        self.screen.resize(size)?;
        self.live = false;
        self.size = size;
        unsafe { set_letterbox(self.renderer, size) }
    }
    pub fn upload(&mut self, f: Frame) -> Result<()> {
        if self.size != f.size {
            // A window has another size, or a picture was too large to compress.
            // The desktop may go on with another display.
            ensure!(
                [f.size.0, f.size.1]
                    .iter()
                    .all(|n| (2..=crate::protocol::LIMIT).contains(n) && n % 2 == 0),
                "Unexpected video dimensions {:?}",
                f.size
            );
            eprintln!("Stream resized to {}x{}", f.size.0, f.size.1);
            self.resize(f.size)?;
        }
        self.screen.show(&f)?;
        self.live = true;
        self.pictures += 1;
        Ok(())
    }
    pub fn full(&self) -> bool {
        unsafe { SDL_GetWindowFlags(self.window).0 & SDL_WINDOW_FULLSCREEN.0 != 0 }
    }
    /// Returns whether the notice about it changed.
    pub fn keyboard_grab(&self, capture: bool) -> bool {
        if unsafe { SDL_SetWindowKeyboardGrab(self.window, capture) } {
            self.grab_error.take().is_some()
        } else {
            eprintln!("Could not change shortcut capture: {}", error());
            let message = if capture {
                "Some shortcuts stay local"
            } else {
                "Could not release shortcuts"
            };
            self.grab_error
                .set(Some((std::time::Instant::now(), message)));
            true
        }
    }
    pub fn expire_grab_notice(&self) -> bool {
        if self
            .grab_error
            .get()
            .is_some_and(|(start, _)| start.elapsed().as_secs() >= 5)
        {
            self.grab_error.set(None);
            return true;
        }
        false
    }
    pub fn toggle(&self) -> Result<()> {
        let full = !self.full();
        unsafe {
            ensure!(SDL_SetWindowFullscreen(self.window, full), error());
        }
        Ok(())
    }
    pub fn remember_size(&mut self) {
        let excluded =
            SDL_WINDOW_FULLSCREEN | SDL_WINDOW_MAXIMIZED | SDL_WINDOW_MINIMIZED | SDL_WINDOW_HIDDEN;
        if self.geometry.is_none() || unsafe { SDL_GetWindowFlags(self.window).0 & excluded.0 != 0 }
        {
            return;
        }
        let size = self.window_size();
        if let Some(g) = &mut self.geometry {
            let _ = g.remember(size);
        }
    }
    pub fn window_size(&self) -> Size {
        let mut s = Size(0, 0);
        unsafe {
            SDL_GetWindowSize(self.window, &mut s.0, &mut s.1);
        }
        s
    }
    pub fn pixels(&self) -> Size {
        let mut s = Size(0, 0);
        unsafe {
            SDL_GetWindowSizeInPixels(self.window, &mut s.0, &mut s.1);
        }
        s
    }
    /// How large everything else is on this screen.
    pub fn scale(&self) -> Scale {
        match unsafe { SDL_GetWindowDisplayScale(self.window) } {
            scale if scale > 0. => Scale::new(scale.into()),
            _ => Scale::TWO,
        }
    }
    /// Window coordinates of a point on the Mac, in pointer units.
    pub fn place(&self, x: u16, y: u16) -> Option<(f32, f32)> {
        let Size(w, h) = self.size;
        let on = |v: u16, size: i32| f32::from(v) / 65535. * size as f32;
        let (mut a, mut b) = (0., 0.);
        unsafe { SDL_RenderCoordinatesToWindow(self.renderer, on(x, w), on(y, h), &mut a, &mut b) }
            .then_some((a, b))
    }
    pub fn pointer(&self, x: f32, y: f32, drag: bool) -> Option<(i32, i32)> {
        let (mut a, mut b) = (0., 0.);
        if !unsafe { SDL_RenderCoordinatesFromWindow(self.renderer, x, y, &mut a, &mut b) } {
            return None;
        }
        let (x, y) = (a / self.size.0 as f32, b / self.size.1 as f32);
        if !drag && (!(0.0..1.).contains(&x) || !(0.0..1.).contains(&y)) {
            return None;
        }
        let norm = |v: f32| (v.clamp(0., 1.) * 65535.) as i32;
        Some((norm(x), norm(y)))
    }
    /// The last picture, dimmed, and what keeps the next one from coming.
    pub fn offline(&mut self, card: &Card) -> Result<()> {
        let r = self.renderer;
        let size = self.window_size();
        if size.0 <= 0 || size.1 <= 0 {
            return Ok(());
        }
        unsafe {
            SDL_SetCursor(SDL_GetDefaultCursor());
            clear(r, false)?;
            if self.live {
                let drawn = SDL_RenderTexture(r, self.screen.texture(), null(), null());
                ensure!(drawn, error());
            }
            let place = window_units(r, size)?;
            if self.live {
                veil(r)?;
            }
            let at = place(card.bounds(size)?);
            self.card.draw(r, card.clone(), overlay::card, at)?;
            set_letterbox(r, self.size)?;
            ensure!(SDL_RenderPresent(r), error());
        }
        Ok(())
    }
    pub fn present(&mut self, ui: Option<Overlays>) -> Result<()> {
        let r = self.renderer;
        unsafe {
            // The window may have another size since the last one.
            set_letterbox(r, self.size)?;
            clear(r, self.full())?;
            ensure!(SDL_RenderTexture(r, self.screen.texture(), null(), null()), error());
            if let Some(Overlays {
                bar,
                keyboard: k,
                banner,
                commands,
            }) = ui
            {
                let Size(w, h) = self.window_size();
                if w <= 0 || h <= 0 {
                    return Ok(());
                }
                let dst = window_units(r, Size(w, h))?;
                if let Some((draft, at)) = self.draft.get_mut() {
                    self.composition
                        .draw(r, draft.clone(), overlay::draft, dst(*at))?;
                }
                if let Some((_, message)) = self.grab_error.get() {
                    let at = dst(overlay::notice_bounds(message, Size(w, h)));
                    self.notice.draw(r, message, overlay::notice, at)?;
                } else if let Some(banner) = banner {
                    let at = dst(banner.bounds(Size(w, h)));
                    self.banner.draw(r, banner, overlay::banner, at)?;
                }
                if k.open {
                    self.keyboard
                        .draw(r, k, overlay::keyboard, dst(k.bounds(Size(w, h))))?;
                }
                if bar.visible() {
                    self.bar
                        .draw(r, bar, overlay::toolbar, dst(Bar::bounds(Size(w, h))))?;
                }
                if let Some(commands) = commands {
                    let at = dst(List::bounds(Size(w, h)));
                    self.commands.draw(r, commands, overlay::list, at)?;
                }
                set_letterbox(r, self.size)?;
            }
            ensure!(SDL_RenderPresent(r), error());
        }
        Ok(())
    }
    pub fn update_cursor(&mut self, shape: Option<Shape>, local: bool, percent: u32) {
        let mut old = null_mut();
        if let Some(mut source) = shape {
            old = self.cursor;
            self.cursor = make_cursor(&mut source, percent);
            if !self.cursor.is_null() {
                self.changes += 1;
            }
        }
        unsafe {
            let wanted = if local || self.cursor.is_null() {
                SDL_GetDefaultCursor()
            } else {
                self.cursor
            };
            if !wanted.is_null() && SDL_GetCursor() != wanted {
                SDL_SetCursor(wanted);
            }
            if !old.is_null() && old != self.cursor {
                SDL_DestroyCursor(old)
            }
        }
    }
}
fn make_cursor(shape: &mut Shape, percent: u32) -> *mut SDL_Cursor {
    let (Size(w, h), x, y) = shape.scaled(percent);
    let Size(sw, sh) = shape.size;
    unsafe {
        let src = SDL_CreateSurfaceFrom(
            2 * sw,
            2 * sh,
            SDL_PIXELFORMAT_RGBA32,
            shape.rgba.as_mut_ptr().cast(),
            sw * 8,
        );
        if src.is_null() {
            return null_mut();
        }
        let lo = SDL_ScaleSurface(src, w, h, SDL_SCALEMODE_LINEAR);
        let hi = SDL_ScaleSurface(src, 2 * w, 2 * h, SDL_SCALEMODE_LINEAR);
        SDL_DestroySurface(src);
        if !hi.is_null() {
            if !lo.is_null() {
                SDL_AddSurfaceAlternateImage(lo, hi);
            }
            SDL_DestroySurface(hi);
        }
        if lo.is_null() {
            return null_mut();
        }
        let cursor = SDL_CreateColorCursor(lo, x, y);
        SDL_DestroySurface(lo);
        cursor
    }
}

#[cfg(test)]
pub(super) fn follows_the_size() -> Result<()> {
    let mut d = Display::new(Size(320, 200), false, true, true, false, None)?;
    let small = super::video::tiny;
    let large = || Ok::<_, anyhow::Error>(super::video::from_a_mac()?.remove(1));
    d.expect(Size(64, 64))?;
    for (frame, size) in [(small()?, 48), (large()?, 64), (small()?, 48)] {
        d.upload(frame)?;
        assert_eq!(d.size, Size(size, size));
    }
    // It goes on with a larger display than the one it began with.
    d.expect(Size(32, 32))?;
    d.upload(large()?)?;
    assert_eq!(d.size, Size(64, 64));
    Ok(())
}

/// Whatever draws the pictures, they look like on the Mac.
#[cfg(test)]
pub(super) fn colors_are_true() -> Result<()> {
    let ramp = |n: i32| {
        if n < 32 {
            40 + 5 * n
        } else {
            40 + 5 * (63 - n)
        }
    };
    let mut wrong = 0;
    for name in system::RENDERERS {
        unsafe {
            SDL_SetHintWithPriority(SDL_HINT_RENDER_DRIVER, name.as_ptr(), SDL_HINT_OVERRIDE)
        };
        let mut d = Display::new(Size(64, 64), false, true, true, false, None)?;
        let name = unsafe { CStr::from_ptr(SDL_GetRendererName(d.renderer)) };
        for (i, frame) in super::video::from_a_mac()?.into_iter().enumerate() {
            d.upload(frame)?;
            let off = d
                .copy()?
                .into_iter()
                .zip(0..)
                .map(|([red, green, blue], i)| {
                    (red - ramp(i % 64)).abs() + (green - 60).abs() + (blue - ramp(i / 64)).abs()
                });
            let mean = f64::from(off.sum::<i32>()) / (64. * 64. * 3.);
            // SDL shows color half a pixel off. H.264 loses more on its own.
            let limit = match (d.screen.exact(), i) {
                (true, 1 | 2) => 0.9,
                (true, _) => 1.6,
                (false, _) => 3.,
            };
            eprintln!("{name:?} shows picture {i} with a mean error of {mean:.2} of {limit}");
            wrong += u32::from(mean >= limit);
        }
    }
    unsafe { SDL_ResetHint(SDL_HINT_RENDER_DRIVER) };
    ensure!(wrong == 0, "{wrong} pictures look wrong");
    Ok(())
}
#[cfg(test)]
impl Display {
    /// The picture that the window would show, row by row.
    fn copy(&self) -> Result<Vec<[i32; 3]>> {
        let (r, Size(w, h)) = (self.renderer, self.size);
        unsafe {
            let target =
                SDL_CreateTexture(r, SDL_PIXELFORMAT_RGBA32, SDL_TEXTUREACCESS_TARGET, w, h);
            let drawn = SDL_SetRenderTarget(r, target)
                && SDL_RenderTexture(r, self.screen.texture(), null(), null());
            let seen = SDL_RenderReadPixels(r, null());
            ensure!(drawn && !seen.is_null(), error());
            let pixel = |x, y| {
                let (mut r, mut g, mut b, mut a) = (0, 0, 0, 0);
                assert!(SDL_ReadSurfacePixel(
                    seen, x, y, &mut r, &mut g, &mut b, &mut a
                ));
                [r, g, b].map(i32::from)
            };
            let pixels = (0..w * h).map(|i| pixel(i % w, i / w)).collect();
            SDL_DestroySurface(seen);
            SDL_SetRenderTarget(r, null_mut());
            SDL_DestroyTexture(target);
            Ok(pixels)
        }
    }
}
