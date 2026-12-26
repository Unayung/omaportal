//! Small pictures for lists: the icons of apps, and what their windows show.
use anyhow::{Context, Result};
use resvg::{
    tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform},
    usvg,
};
use std::{fs, path::Path};

#[cfg_attr(windows, allow(dead_code))]
const ICON: f32 = 64.;
const PREVIEW: (f32, f32) = (560., 360.);

/// An icon as PNG. None if this file has no picture. Windows gives out its own.
#[cfg_attr(windows, allow(dead_code))]
pub fn icon(path: &Path) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    let side = ICON as u32;
    let mut icon = Pixmap::new(side, side)?;
    let center = |w: f32, h: f32, scale: f32| {
        Transform::from_scale(scale, scale)
            .post_translate((ICON - w * scale) / 2., (ICON - h * scale) / 2.)
    };
    if path.extension().is_some_and(|end| end == "svg") {
        let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
        let (w, h) = (tree.size().width(), tree.size().height());
        let whole = center(w, h, ICON / w.max(h));
        resvg::render(&tree, whole, &mut icon.as_mut());
    } else {
        let picture = Pixmap::decode_png(&data).ok()?;
        let larger = |p: &Pixmap| p.width().max(p.height()) >= 2 * side;
        let picture = halve_while(picture, larger);
        let (w, h) = (picture.width() as f32, picture.height() as f32);
        draw(&picture, &mut icon, center(w, h, ICON / w.max(h)));
    }
    icon.encode_png().ok()
}

fn draw(picture: &Pixmap, onto: &mut Pixmap, place: Transform) {
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    onto.draw_pixmap(0, 0, picture.as_ref(), &paint, place, None);
}

/// Every pixel counts when four become one.
fn halve_while(mut picture: Pixmap, large: impl Fn(&Pixmap) -> bool) -> Pixmap {
    while large(&picture) {
        let (w, h) = (picture.width() / 2, picture.height() / 2);
        let Some(mut half) = Pixmap::new(w, h) else {
            break;
        };
        let row = 4 * picture.width() as usize;
        let from = picture.data();
        let lines = half.data_mut().chunks_exact_mut(4 * w as usize);
        for (y, line) in lines.enumerate() {
            let (upper, lower) = from[2 * y * row..][..2 * row].split_at(row);
            for (x, byte) in line.iter_mut().enumerate() {
                let left = x / 4 * 8 + x % 4;
                let four = [upper[left], upper[left + 4], lower[left], lower[left + 4]];
                *byte = (four.iter().map(|c| u32::from(*c)).sum::<u32>() / 4) as u8;
            }
        }
        picture = half;
    }
    picture
}

/// A picture as Windows draws icons, with blue first and the colors as strong as one sees
/// them, as PNG.
#[cfg(windows)]
pub fn png(mut pixels: Vec<u8>, width: u32, height: u32) -> Option<Vec<u8>> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let picture = Pixmap::from_vec(pixels, IntSize::from_wh(width, height)?)?;
    picture.encode_png().ok()
}

/// The compositor's picture of a window, much smaller, as PNG.
pub fn preview(mut pixels: Vec<u8>, width: usize, height: usize) -> Result<Vec<u8>> {
    // Blue comes first there. What shines through a window isn't in the picture.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let size = IntSize::from_wh(width as u32, height as u32);
    let picture = size.and_then(|size| Pixmap::from_vec(pixels, size));
    let picture = picture.context("Preview unavailable")?;
    let scale = |p: &Pixmap| {
        let (w, h) = (p.width() as f32, p.height() as f32);
        (PREVIEW.0 / w).min(PREVIEW.1 / h).min(1.)
    };
    let picture = halve_while(picture, |p| scale(p) <= 0.5);
    let scale = scale(&picture);
    let part = |size: u32| ((size as f32 * scale).round() as u32).max(1);
    let small = Pixmap::new(part(picture.width()), part(picture.height()));
    let mut small = small.context("Preview unavailable")?;
    draw(&picture, &mut small, Transform::from_scale(scale, scale));
    Ok(small.encode_png()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(png: &[u8]) -> Pixmap {
        Pixmap::decode_png(png).unwrap()
    }
    fn at(picture: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let pixel = picture.pixel(x, y).unwrap();
        [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
    }

    #[test]
    fn icons_become_small_squares() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wide.svg");
        let red = "<svg xmlns='http://www.w3.org/2000/svg' width='32' height='16'>\
                   <rect width='32' height='16' fill='#f00'/></svg>";
        fs::write(&path, red).unwrap();
        let drawn = read(&icon(&path).unwrap());
        assert_eq!((drawn.width(), drawn.height()), (64, 64));
        assert_eq!(at(&drawn, 32, 32), [255, 0, 0, 255]);
        assert_eq!(at(&drawn, 32, 8), [0; 4]);

        let mut large = Pixmap::new(300, 300).unwrap();
        large.fill(resvg::tiny_skia::Color::from_rgba8(0, 200, 0, 255));
        let path = folder.path().join("large.png");
        fs::write(&path, large.encode_png().unwrap()).unwrap();
        assert_eq!(at(&read(&icon(&path).unwrap()), 32, 32), [0, 200, 0, 255]);
        fs::write(&path, "nothing").unwrap();
        assert_eq!(icon(&path), None);
    }

    #[test]
    fn previews_keep_the_shape_of_a_window() {
        // Blue on the left and white on the right, as the compositor writes it.
        let line = [[255, 0, 0, 0]; 1200].into_iter().chain([[255; 4]; 1200]);
        let line: Vec<u8> = line.flatten().collect();
        let small = read(&preview(line.repeat(1000), 2400, 1000).unwrap());
        assert_eq!((small.width(), small.height()), (560, 233));
        assert_eq!(at(&small, 100, 100), [0, 0, 255, 255]);
        assert_eq!(at(&small, 500, 100), [255; 4]);
        // A small one stays as it is.
        let small = read(&preview(vec![9; 4 * 30 * 20], 30, 20).unwrap());
        assert_eq!((small.width(), small.height()), (30, 20));
        assert!(preview(vec![], 30, 20).is_err());
    }
}
