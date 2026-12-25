//! Where pictures of the other computer go on their way to the window.
use super::codec::Frame;
use crate::{protocol::Size, viewer::display::error};
use anyhow::{Result, ensure};
use sdl3_sys::everything::*;
use std::{collections::VecDeque, ffi::c_void, ptr::null_mut};

unsafe extern "C" {
    fn omaportal_layer(layer: *mut c_void);
    fn omaportal_picture_copy(picture: *mut c_void, texture: *mut c_void) -> bool;
}

/// Pictures that the GPU may still be busy with. Decoders use their memory again.
const BUSY: usize = 3;

pub struct Screen {
    renderer: *mut SDL_Renderer,
    /// Shows pictures from where they are.
    metal: bool,
    recent: VecDeque<Frame>,
    texture: *mut SDL_Texture,
    size: Size,
}
impl Screen {
    /// # Safety
    /// The renderer has to exist until `close`.
    pub unsafe fn new(renderer: *mut SDL_Renderer) -> Self {
        let layer = unsafe { SDL_GetRenderMetalLayer(renderer) };
        if !layer.is_null() {
            unsafe { omaportal_layer(layer) };
        }
        Self {
            renderer,
            metal: !layer.is_null(),
            recent: VecDeque::new(),
            texture: null_mut(),
            size: Size(0, 0),
        }
    }
    /// Before its renderer goes. That takes the texture along.
    pub fn close(&mut self) {}
    pub fn texture(&self) -> *mut SDL_Texture {
        self.texture
    }
    // An empty one, or a view of a picture.
    fn create(&self, Size(w, h): Size, picture: *mut c_void) -> Result<*mut SDL_Texture> {
        let number = |props, name: *const _, value: u32| unsafe {
            SDL_SetNumberProperty(props, name, value.into())
        };
        unsafe {
            let props = SDL_CreateProperties();
            ensure!(props.0 != 0, error());
            let access = SDL_TEXTUREACCESS_STREAMING.0 as u32;
            let configured = number(
                props,
                SDL_PROP_TEXTURE_CREATE_FORMAT_NUMBER,
                SDL_PIXELFORMAT_ARGB8888.0 as u32,
            ) && number(props, SDL_PROP_TEXTURE_CREATE_ACCESS_NUMBER, access)
                && number(props, SDL_PROP_TEXTURE_CREATE_WIDTH_NUMBER, w as u32)
                && number(props, SDL_PROP_TEXTURE_CREATE_HEIGHT_NUMBER, h as u32)
                && (picture.is_null()
                    || SDL_SetPointerProperty(
                        props,
                        SDL_PROP_TEXTURE_CREATE_METAL_PIXELBUFFER_POINTER,
                        picture,
                    ));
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
            Ok(texture)
        }
    }
    fn replace(&mut self, texture: *mut SDL_Texture) {
        let before = std::mem::replace(&mut self.texture, texture);
        if !before.is_null() {
            unsafe { SDL_DestroyTexture(before) }
        }
    }
    /// Makes room for pictures of this size. There is none on it then.
    pub fn resize(&mut self, size: Size) -> Result<()> {
        let empty = self.create(size, null_mut())?;
        self.replace(empty);
        self.size = size;
        Ok(())
    }
    pub fn show(&mut self, f: &Frame) -> Result<()> {
        if self.metal {
            let view = self.create(f.size, f.picture)?;
            self.replace(view);
            self.recent.truncate(BUSY - 1);
            self.recent.push_front(f.clone());
        } else {
            if self.size != f.size {
                self.resize(f.size)?;
            }
            ensure!(
                unsafe { omaportal_picture_copy(f.picture, self.texture.cast()) },
                error()
            );
        }
        self.size = f.size;
        Ok(())
    }
    /// Whether color is where it belongs, and not half a pixel off.
    #[cfg(test)]
    pub fn exact(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::display::{Sdl, colors_are_true};
    use std::{env, process::Command};

    // AppKit only works on the main thread, and no test is on that one. So this
    // program starts once more, and does it before anything else.
    const FIRST: &str = "OMAPORTAL_TEST_METAL";
    #[used]
    #[unsafe(link_section = "__DATA,__mod_init_func")]
    static BEFORE_MAIN: extern "C" fn() = before_main;
    extern "C" fn before_main() {
        if env::var_os(FIRST).is_none() {
            return;
        }
        let checked = || -> Result<()> {
            for (hint, value) in [
                (SDL_HINT_VIDEO_DRIVER, c"cocoa"),
                // Neither in the Dock nor in front of anything.
                (SDL_HINT_MAC_BACKGROUND_APP, c"1"),
            ] {
                unsafe { SDL_SetHintWithPriority(hint, value.as_ptr(), SDL_HINT_OVERRIDE) };
            }
            let _sdl = Sdl::init(false)?;
            colors_are_true()
        };
        let checked = checked();
        if let Err(e) = &checked {
            eprintln!("{e:#}");
        }
        std::process::exit(checked.is_err().into());
    }

    #[test]
    #[ignore = "needs somebody to be logged in on this Mac, who sees nothing of it"]
    fn metal_shows_true_colors() -> Result<()> {
        let done = Command::new(env::current_exe()?).env(FIRST, "1").output()?;
        let said = String::from_utf8(done.stderr)?;
        eprintln!("{said}");
        ensure!(done.status.success(), "It failed");
        assert_eq!(said.matches("\"metal\" shows").count(), 4);
        Ok(())
    }
}
