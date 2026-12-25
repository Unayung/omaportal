use super::{
    awake::Awake,
    codec::{Frame, Gpu},
    drag::Drags,
    geometry::Geometry,
    keys::{Keyboard, Rect},
    overlay::{self, Banner, Bar, Card, DraftStyle, List},
    shortcuts::Desktop,
    stream::Shape,
    style::{self, style},
    touchpad::Touchpad,
};
use crate::protocol::Size;

use anyhow::{Result, ensure};
use omaportal_session::look::Color;
use sdl3_sys::everything::*;
use std::{
    ffi::CStr,
    ptr::{null, null_mut},
};
use wayland_client::{
    Connection, Proxy,
    backend::{Backend, ObjectId},
    protocol::wl_surface::WlSurface,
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
pub fn on_wayland() -> bool {
    let driver = unsafe { SDL_GetCurrentVideoDriver() };
    !driver.is_null() && unsafe { CStr::from_ptr(driver) } == c"wayland"
}
/// SDL's connection to the compositor, and this window there. SDL owns both,
/// and they outlive whoever asks.
pub fn wayland(window: *mut SDL_Window) -> Option<(Connection, WlSurface)> {
    let pointer =
        |name| unsafe { SDL_GetPointerProperty(SDL_GetWindowProperties(window), name, null_mut()) };
    let display = pointer(SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER);
    let surface = pointer(SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER);
    if display.is_null() || surface.is_null() {
        return None;
    }
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
    let surface = WlSurface::from_id(&connection, id).ok()?;
    Some((connection, surface))
}
/// Whether somebody looks at the windows. Tests and scripts have none.
pub fn on_desktop() -> bool {
    let driver = unsafe { SDL_GetCurrentVideoDriver() };
    !driver.is_null() && [c"wayland", c"x11"].contains(&unsafe { CStr::from_ptr(driver) })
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
    pub fn app_id(id: &str) {
        if let Ok(id) = std::ffi::CString::new(id) {
            unsafe {
                SDL_SetHint(SDL_HINT_APP_ID, id.as_ptr());
            }
        }
    }

    pub fn init(bench: bool) -> Result<Self> {
        unsafe {
            // Some SDL builds prefer Xwayland even when a Wayland socket is
            // advertised. Respect user driver lists and offscreen test hints.
            if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
                .iter()
                .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
                && std::env::var_os("SDL_VIDEODRIVER").is_none()
            {
                SDL_SetHintWithPriority(
                    SDL_HINT_VIDEO_DRIVER,
                    c"wayland,x11".as_ptr(),
                    SDL_HINT_DEFAULT,
                );
            }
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
            ensure!(SDL_Init(SDL_INIT_VIDEO), error());
        }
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
    surface: &mut cairo::ImageSurface,
) -> Result<()> {
    let pitch = surface.stride();
    ensure!(
        unsafe { SDL_UpdateTexture(texture, null(), surface.data()?.as_ptr().cast(), pitch) },
        error()
    );
    Ok(())
}

unsafe fn set_letterbox(r: *mut SDL_Renderer, Size(w, h): Size) -> Result<()> {
    ensure!(
        unsafe {
            SDL_SetRenderLogicalPresentation(r, w, h, SDL_LOGICAL_PRESENTATION_LETTERBOX)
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
    style::fit(sx);
    Ok(move |Rect(x, y, w, h): Rect| SDL_FRect {
        x: (x * sx) as f32,
        y: (y * sy) as f32,
        w: (w * sx) as f32,
        h: (h * sy) as f32,
    })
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
    let mut bounds = SDL_Rect::default();
    unsafe { SDL_GetDisplayUsableBounds(SDL_GetPrimaryDisplay(), &mut bounds) };
    let default = if floating {
        let raw = Size((size.0 / 2).max(160), (size.1 / 2).max(100));
        let max = Size(
            if bounds.w > 0 { (bounds.w * 85 / 100).max(320) } else { 1200 },
            if bounds.h > 0 { (bounds.h * 85 / 100).max(240) } else { 900 },
        );
        let fitted = super::geometry::fit_within(raw, max);
        Size(fitted.0.max(160), fitted.1.max(100))
    } else {
        let w = 1200.min(1000 * size.0 / size.1).max(160);
        Size(w, (w * size.1 / size.0).clamp(100, 1200))
    };
    geometry.map_or(default, |g| g.initial(default, Size(bounds.w, bounds.h)))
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
        paint: fn(T) -> Result<cairo::ImageSurface>,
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
    /// Without it, SDL converts the pictures.
    gpu: Option<Gpu>,
    texture: *mut SDL_Texture,
    pub size: Size,
    /// What the Mac said when the session began.
    announced: Size,
    /// The texture holds a picture of the Mac.
    pub live: bool,
    /// How many there were.
    pub pictures: u64,
    floating: bool,
    color: SDL_Colorspace,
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
    // Looked up on first use. None if the compositor has no virtual keyboard.
    pub(super) desktop: std::cell::RefCell<Option<Option<Desktop>>>,
    pub(super) awake: std::cell::RefCell<Option<Awake>>,
    pub(super) drags: std::cell::RefCell<Option<Drags>>,
    pub(super) touchpad: std::cell::RefCell<Option<Touchpad>>,
}
impl Drop for Display {
    fn drop(&mut self) {
        self.desktop.take();
        self.awake.take();
        self.drags.take();
        unsafe {
            SDL_SetCursor(SDL_GetDefaultCursor());
            if !self.cursor.is_null() {
                SDL_DestroyCursor(self.cursor)
            }
            self.gpu = None;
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
        let title = if control {
            c"omaportal"
        } else {
            c"omaportal  ·  View only"
        };
        unsafe {
            let initial = initial_size(size, floating, geometry.as_ref());
            let window = SDL_CreateWindow(title.as_ptr(), initial.0, initial.1, flags);
            ensure!(!window.is_null(), error());
            let mut d = Self {
                window,
                renderer: renderer(window),
                gpu: None,
                texture: null_mut(),
                size,
                announced: size,
                live: false,
                pictures: 0,
                floating,
                color: SDL_COLORSPACE_YUV_DEFAULT,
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
                desktop: Default::default(),
                awake: Default::default(),
                drags: Default::default(),
                touchpad: Default::default(),
            };
            ensure!(!d.renderer.is_null(), error());
            d.gpu = Gpu::new(d.renderer);
            d.resize(size)?;
            if control {
                SDL_ShowCursor();
            }
            Ok(d)
        }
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
            self.announced = size;
            // The last picture stays until the next one arrives.
            if self.size == size {
                return Ok(());
            }
            // A window that opened early guessed.
            if !self.live && !self.geometry.as_ref().is_some_and(Geometry::remembers) {
                let Size(w, h) = initial_size(size, self.floating, None);
                SDL_SetWindowSize(self.window, w, h);
            }
        }
        self.resize(size)
    }
    pub fn title(&self, label: &str, host: &str, allowed: bool) -> Result<()> {
        let suffix = if allowed { "" } else { " · View only" };
        let text = std::ffi::CString::new(format!("{label}  ·  {host}{suffix}"))?;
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
        unsafe {
            let Size(w, h) = size;
            let props = SDL_CreateProperties();
            ensure!(props.0 != 0, error());
            // The GPU gets the planes itself and leaves finished pixels.
            let (format, access) = match self.gpu {
                Some(_) => (SDL_PIXELFORMAT_RGBA32, SDL_TEXTUREACCESS_TARGET),
                None => (SDL_PIXELFORMAT_IYUV, SDL_TEXTUREACCESS_STREAMING),
            };
            let color = self
                .gpu
                .as_ref()
                .map_or(self.color, |_| SDL_COLORSPACE_SRGB);
            let configured = [
                (SDL_PROP_TEXTURE_CREATE_FORMAT_NUMBER, format.0 as i64),
                (SDL_PROP_TEXTURE_CREATE_ACCESS_NUMBER, access.0 as i64),
                (SDL_PROP_TEXTURE_CREATE_WIDTH_NUMBER, w as i64),
                (SDL_PROP_TEXTURE_CREATE_HEIGHT_NUMBER, h as i64),
                (SDL_PROP_TEXTURE_CREATE_COLORSPACE_NUMBER, color.0 as i64),
            ]
            .into_iter()
            .all(|(key, value)| SDL_SetNumberProperty(props, key, value));
            let texture = if configured {
                SDL_CreateTextureWithProperties(self.renderer, props)
            } else {
                null_mut()
            };
            SDL_DestroyProperties(props);
            ensure!(
                !texture.is_null() && SDL_SetTextureBlendMode(texture, SDL_BLENDMODE_NONE),
                error()
            );
            if !self.texture.is_null() {
                SDL_DestroyTexture(self.texture)
            }
            self.texture = texture;
            self.live = false;
            self.size = size;
            set_letterbox(self.renderer, size)?;
        }
        Ok(())
    }
    pub fn upload(&mut self, f: Frame, follow: bool) -> Result<()> {
        if self.size != f.size {
            // The Mac may have to scale a picture down to compress it, but only
            // for as long as it uses the same encoder.
            let smaller = f.size.0 <= self.announced.0 && f.size.1 <= self.announced.1;
            ensure!(
                (follow || smaller)
                    && [f.size.0, f.size.1]
                        .iter()
                        .all(|n| (2..=crate::protocol::LIMIT).contains(n) && n % 2 == 0),
                "Unexpected video dimensions {:?}",
                f.size
            );
            eprintln!("Stream resized to {}x{}", f.size.0, f.size.1);
        }
        if self.size != f.size || self.color != f.color {
            self.color = f.color;
            self.resize(f.size)?;
        }
        if let Some(gpu) = &self.gpu
            && !unsafe { gpu.draw(self.texture, &f) }
        {
            eprintln!("Could not draw with OpenGL directly. Leaving it to SDL");
            self.gpu = None;
            self.resize(f.size)?;
        }
        if self.gpu.is_none() {
            ensure!(unsafe { f.upload(self.texture) }, error());
        }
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
                let drawn = SDL_RenderTexture(r, self.texture, null(), null());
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
            clear(r, self.full())?;
            ensure!(SDL_RenderTexture(r, self.texture, null(), null()), error());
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
pub(super) fn sizes_are_checked() -> Result<()> {
    let mut d = Display::new(Size(320, 200), false, true, true, false, None)?;
    let mut show = |announced, frame| {
        d.expect(announced)?;
        d.upload(frame, false)?;
        Ok::<_, anyhow::Error>(d.size)
    };
    let small = super::codec::tiny;
    let large = || Ok::<_, anyhow::Error>(super::codec::from_a_mac()?.remove(1));
    assert_eq!(show(Size(64, 64), large()?)?, Size(64, 64));
    assert_eq!(show(Size(64, 64), small()?)?, Size(16, 16));
    // An encoder with another limit takes over.
    d.upload(large()?, false)?;
    assert_eq!(d.size, Size(64, 64));
    d.upload(small()?, false)?;
    d.expect(Size(32, 32))?;
    assert!(d.upload(large()?, false).is_err());
    d.upload(large()?, true)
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
    for name in [c"opengl", c"opengles2", c"software"] {
        unsafe {
            SDL_SetHintWithPriority(SDL_HINT_RENDER_DRIVER, name.as_ptr(), SDL_HINT_OVERRIDE)
        };
        let mut d = Display::new(Size(64, 64), false, true, true, false, None)?;
        for (i, frame) in super::codec::from_a_mac()?.into_iter().enumerate() {
            d.upload(frame, true)?;
            let off = d
                .copy()?
                .into_iter()
                .zip(0..)
                .map(|([red, green, blue], i)| {
                    (red - ramp(i % 64)).abs() + (green - 60).abs() + (blue - ramp(i / 64)).abs()
                });
            let mean = f64::from(off.sum::<i32>()) / (64. * 64. * 3.);
            // SDL shows color half a pixel off. H.264 loses more on its own.
            let limit = match (&d.gpu, i) {
                (Some(_), 1 | 2) => 0.8,
                (Some(_), _) => 1.6,
                (None, _) => 3.,
            };
            eprintln!("{name:?} shows picture {i} with a mean error of {mean:.2}");
            assert!(mean < limit, "{name:?} shows picture {i} wrong");
        }
    }
    unsafe { SDL_ResetHint(SDL_HINT_RENDER_DRIVER) };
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
                && SDL_RenderTexture(r, self.texture, null(), null());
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
