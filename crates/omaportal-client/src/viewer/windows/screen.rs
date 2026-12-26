//! Where pictures of the other computer go on their way to the window.
use super::codec::Frame;
use crate::{protocol::Size, viewer::display::error};
use anyhow::{Result, ensure};
use sdl3_sys::everything::*;
use std::ptr::null_mut;

pub struct Screen {
    renderer: *mut SDL_Renderer,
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
            texture: null_mut(),
            size: Size(0, 0),
            color: SDL_COLORSPACE_YUV_DEFAULT,
        }
    }
    /// Before its renderer goes. That takes the texture along.
    pub fn close(&mut self) {}
    pub fn texture(&self) -> *mut SDL_Texture {
        self.texture
    }
    /// Makes room for pictures of this size. There is none on it then.
    pub fn resize(&mut self, size: Size) -> Result<()> {
        unsafe {
            let props = SDL_CreateProperties();
            ensure!(props.0 != 0, error());
            let configured = [
                (
                    SDL_PROP_TEXTURE_CREATE_FORMAT_NUMBER,
                    SDL_PIXELFORMAT_NV12.0 as i64,
                ),
                (
                    SDL_PROP_TEXTURE_CREATE_ACCESS_NUMBER,
                    SDL_TEXTUREACCESS_STREAMING.0 as i64,
                ),
                (SDL_PROP_TEXTURE_CREATE_WIDTH_NUMBER, size.0 as i64),
                (SDL_PROP_TEXTURE_CREATE_HEIGHT_NUMBER, size.1 as i64),
                (
                    SDL_PROP_TEXTURE_CREATE_COLORSPACE_NUMBER,
                    self.color.0 as i64,
                ),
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
        ensure!(unsafe { f.upload(self.texture) }, error());
        Ok(())
    }
    /// Whether color is where it belongs, and not half a pixel off.
    #[cfg(test)]
    pub fn exact(&self) -> bool {
        false
    }
}

#[test]
#[ignore = "opens windows on the desktop of whoever runs it"]
fn both_ways_of_drawing_show_true_colors() -> Result<()> {
    use crate::viewer::display::{Sdl, colors_are_true, follows_the_size};
    let _sdl = Sdl::init(false)?;
    follows_the_size()?;
    colors_are_true()
}
