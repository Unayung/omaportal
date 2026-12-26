//! What the pointer looks like, which depends on what is below it.
use super::{
    super::{pictures::pointer, record},
    apps::pixels,
};
use crate::protocol::wire::CURSOR;
use ::windows::Win32::{
    Graphics::Gdi::DeleteObject,
    UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HCURSOR, ICONINFO,
    },
};
use std::sync::Mutex;

/// A picture of a pointer from the top, and the pixel that it points with.
struct Picture {
    pixels: Vec<u8>,
    size: (usize, usize),
    hot: (i32, i32),
}

/// Tells the viewer, if it looks different now. It sees a picture of this many pixels, and
/// as many points.
pub fn tell(screen: (i32, i32), points: (i32, i32)) {
    static LAST: Mutex<Vec<u8>> = Mutex::new(vec![]);
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: It only fills that in.
    let known = unsafe { GetCursorInfo(&mut info) }.is_ok();
    if !known || info.flags != CURSOR_SHOWING {
        return;
    }
    let shape = picture(info.hCursor).and_then(|picture| {
        let screen = (screen.0 as u32, screen.1 as u32);
        pointer::shape(&picture.pixels, picture.size, picture.hot, screen, points)
    });
    let mut last = LAST.lock().unwrap();
    if let Some(shape) = shape.filter(|shape| *shape != *last) {
        record(CURSOR, &shape);
        *last = shape;
    }
}

fn picture(cursor: HCURSOR) -> Option<Picture> {
    let mut info = ICONINFO::default();
    // SAFETY: Both pictures are ours, and go when they were copied.
    unsafe { GetIconInfo(cursor.into(), &mut info) }.ok()?;
    let hot = (info.xHotspot as i32, info.yHotspot as i32);
    let (mask, colors) = (pixels(info.hbmMask), pixels(info.hbmColor));
    for picture in [info.hbmMask, info.hbmColor] {
        let _ = unsafe { DeleteObject(picture.into()) };
    }
    let (mask, width, height) = mask?;
    let (width, height) = (width as usize, height as usize);
    let modern = |colors: &[u8]| colors.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0);
    let (pixels, height) = match colors {
        Some((colors, ..)) if modern(&colors) => (multiplied(colors), height),
        Some((colors, ..)) => (old(&colors, &mask, width)?, height),
        // Its colors are black and white, below the mask.
        None => {
            let (mask, colors) = mask.split_at(mask.len() / 2);
            (old(colors, mask, width)?, height / 2)
        }
    };
    Some(Picture {
        pixels,
        size: (width, height),
        hot,
    })
}

fn multiplied(mut colors: Vec<u8>) -> Vec<u8> {
    for pixel in colors.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for color in &mut pixel[..3] {
            *color = (u16::from(*color) * alpha / 255) as u8;
        }
    }
    colors
}

/// Old ones say with a mask what one can see through. Where they have a color anyway, they
/// turn around what is below. Nobody can do that at the viewer, so it is black there, with a
/// white edge.
fn old(colors: &[u8], mask: &[u8], width: usize) -> Option<Vec<u8>> {
    let height = (mask.len() / 4).checked_div(width)?;
    if colors.len() != mask.len() {
        return None;
    }
    let color = |x: usize, y: usize| &colors[4 * (y * width + x)..][..3];
    let hole = |x: usize, y: usize| mask[4 * (y * width + x)] != 0;
    let turns = |x: usize, y: usize| {
        x < width && y < height && hole(x, y) && color(x, y).iter().any(|color| *color != 0)
    };
    let mut pixels = Vec::with_capacity(colors.len());
    for y in 0..height {
        for x in 0..width {
            let edge = || {
                let mut around = (0..9).map(|i| (x + i % 3, y + i / 3));
                around.any(|(x, y)| x > 0 && y > 0 && turns(x - 1, y - 1))
            };
            let (seen, alpha): (&[u8], u8) = if !hole(x, y) {
                (color(x, y), 255)
            } else if turns(x, y) {
                (&[0; 3], 255)
            } else if edge() {
                (&[255; 3], 255)
            } else {
                (&[0; 3], 0)
            };
            pixels.extend(seen);
            pixels.push(alpha);
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(bits: &[u8]) -> Vec<u8> {
        bits.iter().flat_map(|bit| [255 * bit; 4]).collect()
    }

    #[test]
    fn a_pointer_for_text_has_an_edge() {
        // One pixel in the middle that turns colors around.
        let hole = mask(&[1; 9]);
        let light = mask(&[0, 0, 0, 0, 1, 0, 0, 0, 0]);
        let pixels = old(&light, &hole, 3).unwrap();
        assert_eq!(pixels[16..20], [0, 0, 0, 255]);
        for i in [0, 1, 2, 3, 5, 6, 7, 8] {
            assert_eq!(pixels[4 * i..4 * i + 4], [255; 4], "{i}");
        }
        // Black, white, and nothing.
        let pixels = old(&mask(&[0, 1, 0]), &mask(&[0, 0, 1]), 3).unwrap();
        assert_eq!(pixels, [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0]);
        assert!(old(&light, &hole[4..], 3).is_none());
        assert!(old(&[], &[], 0).is_none());
    }

    #[test]
    fn colors_are_as_strong_as_one_sees_them() {
        let colors = vec![200, 100, 0, 128, 9, 9, 9, 0];
        assert_eq!(multiplied(colors), [100, 50, 0, 128, 0, 0, 0, 0]);
        let colors = [200, 100, 0, 0, 0, 0, 0, 0];
        let pixels = old(&colors, &mask(&[0, 1]), 2).unwrap();
        assert_eq!(pixels, [200, 100, 0, 255, 0, 0, 0, 0]);
    }
}
