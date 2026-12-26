//! Draws with Cairo, which the desktop does too.
use super::fonts;
use anyhow::Result;
pub use cairo::{Context, ImageSurface as Image, LineCap, LineJoin, LinearGradient};
use cairo::{FontSlant, FontWeight, Format};
pub use fonts::key_signs;

/// Whether what hangs on the pointer has two pixels for each one of a window.
pub const DOUBLED: bool = true;

/// Something to draw on, in pixels, and what does it.
pub fn image(w: i32, h: i32) -> Result<(Image, Context)> {
    let image = Image::create(Format::ARgb32, w, h)?;
    let context = Context::new(&image)?;
    Ok((image, context))
}

#[derive(Clone, Copy)]
pub struct Font<'a> {
    pub family: &'a str,
    pub size: f64,
    pub bold: bool,
}

// Calls back with each part of the text, once its font is set.
fn each(
    c: &Context,
    font: Font,
    text: &str,
    mut part: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let weight = if font.bold {
        FontWeight::Bold
    } else {
        FontWeight::Normal
    };
    c.set_font_size(font.size);
    for (family, text) in fonts::parts(font.family, text) {
        c.select_font_face(&family, FontSlant::Normal, weight);
        part(text)?;
    }
    Ok(())
}
pub fn width(c: &Context, font: Font, text: &str) -> Result<f64> {
    let mut width = 0.;
    each(c, font, text, |part| {
        width += c.text_extents(part)?.x_advance();
        Ok(())
    })?;
    Ok(width)
}
/// Letters stand on the line. Returns where the text ends.
pub fn write(c: &Context, font: Font, text: &str, x: f64, line: f64) -> Result<f64> {
    let mut x = x;
    each(c, font, text, |part| {
        c.move_to(x, line);
        c.show_text(part)?;
        x += c.text_extents(part)?.x_advance();
        Ok(())
    })?;
    Ok(x)
}
