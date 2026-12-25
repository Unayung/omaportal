//! Where pictures of the other computer go on their way to the window.
use super::codec::{Frame, Gpu};
use crate::{protocol::Size, viewer::display::error};
use anyhow::{Result, ensure};
use sdl3_sys::everything::*;
use std::ptr::null_mut;

pub struct Screen {
    renderer: *mut SDL_Renderer,
    /// Without it, SDL converts the pictures.
    gpu: Option<Gpu>,
    texture: *mut SDL_Texture,
    size: Size,
    color: SDL_Colorspace,
}
impl Screen {
    /// # Safety
    /// The renderer has to exist until `close`.
    pub unsafe fn new(renderer: *mut SDL_Renderer) -> Self {
        Self {
            renderer,
            gpu: unsafe { Gpu::new(renderer) },
            texture: null_mut(),
            size: Size(0, 0),
            color: SDL_COLORSPACE_YUV_DEFAULT,
        }
    }
    /// Before its renderer goes. That takes the texture along.
    pub fn close(&mut self) {
        self.gpu = None;
    }
    pub fn texture(&self) -> *mut SDL_Texture {
        self.texture
    }
    /// Makes room for pictures of this size. There is none on it then.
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
            self.size = size;
        }
        Ok(())
    }
    pub fn show(&mut self, f: &Frame) -> Result<()> {
        if self.size != f.size || self.color != f.color {
            self.color = f.color;
            self.resize(f.size)?;
        }
        if let Some(gpu) = &self.gpu
            && !unsafe { gpu.draw(self.texture, f) }
        {
            eprintln!("Could not draw with OpenGL directly. Leaving it to SDL");
            self.gpu = None;
            self.resize(f.size)?;
        }
        if self.gpu.is_none() {
            ensure!(unsafe { f.upload(self.texture) }, error());
        }
        Ok(())
    }
    /// Whether color is where it belongs, and not half a pixel off.
    #[cfg(test)]
    pub fn exact(&self) -> bool {
        self.gpu.is_some()
    }
}
