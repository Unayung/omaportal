// A small window of its own that asks for one thing, such as which window to
// mirror or a password. It looks and works like the rest of the desktop.
use super::{
    display::{Sdl, clear, error, first_display, on_desktop, renderer, upload_surface, zoom},
    keys::Rect,
    style,
    system::{canvas::Image, take_the_front},
};
use anyhow::{Result, ensure};
use sdl3_sys::everything::*;
use std::{
    ffi::{CStr, CString},
    ops::ControlFlow::{self, Break, Continue},
    ptr::{null, null_mut},
};

pub trait Contents {
    type Answer;
    /// In the units that it is drawn in.
    fn size(&self) -> (f64, f64);
    fn paint(&self) -> Result<Image>;
    /// Where typing goes on.
    fn caret(&self) -> Rect;
    /// Returns the answer, or whether it looks different now. The place is that
    /// of the pointer, for events that have one.
    fn react(&mut self, e: &SDL_Event, at: (f64, f64)) -> ControlFlow<Option<Self::Answer>, bool>;
    /// Looks at what no event tells about. Returns whether it looks different.
    fn recheck(&mut self) -> bool {
        false
    }
}

struct Panel {
    window: *mut SDL_Window,
    renderer: *mut SDL_Renderer,
    texture: *mut SDL_Texture,
    size: (i32, i32),
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if !self.renderer.is_null() {
                SDL_DestroyRenderer(self.renderer);
            }
            SDL_DestroyWindow(self.window);
            SDL_ResetHint(SDL_HINT_APP_ID);
        }
    }
}
impl Panel {
    fn open(id: &CStr, title: &str, (w, h): (f64, f64)) -> Result<Self> {
        let title = CString::new(title)?;
        style::fit(1., first_display().1);
        let scale = style::style().scale();
        let size = |v: f64| (v * scale).round() as i32;
        unsafe {
            SDL_SetHint(SDL_HINT_APP_ID, id.as_ptr());
            let flags = SDL_WINDOW_HIGH_PIXEL_DENSITY;
            let window = SDL_CreateWindow(title.as_ptr(), size(w), size(h), flags);
            ensure!(!window.is_null(), error());
            let panel = Self {
                window,
                renderer: renderer(window),
                texture: null_mut(),
                size: (0, 0),
            };
            let (w, h, fit) = (w as i32, h as i32, SDL_LOGICAL_PRESENTATION_LETTERBOX);
            ensure!(
                !panel.renderer.is_null()
                    && SDL_SetRenderLogicalPresentation(panel.renderer, w, h, fit),
                error()
            );
            Ok(panel)
        }
    }
    fn listen(&self, secret: bool) -> Result<()> {
        unsafe {
            let how = SDL_CreateProperties();
            if secret {
                // Input methods stay out of this.
                let hidden = SDL_TEXTINPUT_TYPE_TEXT_PASSWORD_HIDDEN.0.into();
                SDL_SetNumberProperty(how, SDL_PROP_TEXTINPUT_TYPE_NUMBER, hidden);
            }
            let listens = SDL_StartTextInputWithProperties(self.window, how);
            SDL_DestroyProperties(how);
            ensure!(listens, error());
        }
        Ok(())
    }
    /// In as many pixels as the display has for it.
    fn draw(&mut self, contents: &impl Contents) -> Result<()> {
        let mut surface = contents.paint()?;
        let size = (surface.width(), surface.height());
        unsafe {
            if self.size != size {
                if !self.texture.is_null() {
                    SDL_DestroyTexture(self.texture);
                }
                self.texture = SDL_CreateTexture(
                    self.renderer,
                    SDL_PIXELFORMAT_ARGB8888,
                    SDL_TEXTUREACCESS_STATIC,
                    size.0,
                    size.1,
                );
                ensure!(!self.texture.is_null(), error());
                self.size = size;
            }
            upload_surface(self.texture, &mut surface)?;
            let Rect(x, y, w, h) = contents.caret();
            let (mut from, mut to) = ((0., 0.), (0., 0.));
            let end = ((x + w) as f32, (y + h) as f32);
            if SDL_RenderCoordinatesToWindow(
                self.renderer,
                x as f32,
                y as f32,
                &mut from.0,
                &mut from.1,
            ) && SDL_RenderCoordinatesToWindow(self.renderer, end.0, end.1, &mut to.0, &mut to.1)
            {
                let area = SDL_Rect {
                    x: from.0 as i32,
                    y: from.1 as i32,
                    w: (to.0 - from.0).ceil() as i32,
                    h: (to.1 - from.1).ceil() as i32,
                };
                SDL_SetTextInputArea(self.window, &area, 0);
            }
        }
        Ok(())
    }
    fn present(&self) -> Result<()> {
        unsafe {
            clear(self.renderer, false)?;
            ensure!(
                SDL_RenderTexture(self.renderer, self.texture, null(), null())
                    && SDL_RenderPresent(self.renderer),
                error()
            );
        }
        Ok(())
    }
    fn place(&self, e: &SDL_Event) -> (f64, f64) {
        let (mut x, mut y) = (-1., -1.);
        unsafe {
            let at = match SDL_EventType(e.r#type) {
                SDL_EVENT_MOUSE_MOTION => (e.motion.x, e.motion.y),
                SDL_EVENT_MOUSE_BUTTON_DOWN => (e.button.x, e.button.y),
                _ => return (-1., -1.),
            };
            SDL_RenderCoordinatesFromWindow(self.renderer, at.0, at.1, &mut x, &mut y);
        }
        (x.into(), y.into())
    }
}

/// Opens it and waits for the answer. None if somebody closes it instead.
pub fn ask<C: Contents>(
    (id, title): (&CStr, &str),
    secret: bool,
    mut contents: C,
) -> Result<Option<C::Answer>> {
    let _sdl = Sdl::init(false)?;
    if on_desktop() {
        style::follow();
    }
    take_the_front();
    let mut panel = Panel::open(id, title, contents.size())?;
    panel.listen(secret)?;
    let mut redraw = true;
    // Hyprland can clip the initial presents to the opening animation.
    // Present the cached texture once more after it settles, without
    // blocking input or running a permanent render loop.
    let mut refresh_at = Some(unsafe { SDL_GetTicks() } + 350);
    loop {
        let mut e = SDL_Event::default();
        let refresh = refresh_at.is_some_and(|at| unsafe { SDL_GetTicks() } >= at);
        if redraw {
            unsafe {
                let density = SDL_GetWindowPixelDensity(panel.window).into();
                style::fit(density, zoom(panel.window));
            }
            panel.draw(&contents)?;
        }
        if redraw || refresh {
            panel.present()?;
            redraw = false;
            refresh_at = refresh_at.filter(|_| !refresh);
        }
        let news = unsafe {
            if let Some(at) = refresh_at {
                SDL_WaitEventTimeout(&mut e, at.saturating_sub(SDL_GetTicks()) as i32)
            } else {
                ensure!(SDL_WaitEvent(&mut e), error());
                true
            }
        };
        redraw |= style::changed();
        if !news {
            redraw |= contents.recheck();
            continue;
        }
        match SDL_EventType(unsafe { e.r#type }) {
            SDL_EVENT_QUIT | SDL_EVENT_WINDOW_CLOSE_REQUESTED => return Ok(None),
            SDL_EVENT_WINDOW_EXPOSED
            | SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED
            | SDL_EVENT_WINDOW_RESTORED
            | SDL_EVENT_WINDOW_SHOWN => redraw = true,
            // What a modifier key did arrives after the key, and silently.
            SDL_EVENT_KEY_UP => refresh_at = Some(unsafe { SDL_GetTicks() } + 50),
            _ => match contents.react(&e, panel.place(&e)) {
                Continue(changed) => redraw |= changed,
                Break(answer) => return Ok(answer),
            },
        }
    }
}
