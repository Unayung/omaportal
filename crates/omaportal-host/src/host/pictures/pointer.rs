//! What a pointer looks like, as the viewer wants to know it.

/// The largest pointer that a viewer takes, in points.
const LARGEST: usize = 128;

/// The size of the screen, that of the pointer and its hot spot, all in points. Then
/// two rows of pixels for every point, without the transparency in their colors.
pub fn shape(
    pixels: &[u8],
    (width, height): (usize, usize),
    hot: (i32, i32),
    screen: (u32, u32),
    points: (i32, i32),
) -> Option<Vec<u8>> {
    let scale = f64::from(screen.0) / f64::from(points.0.max(1));
    let size = |pixels: usize| (pixels as f64 / scale).ceil() as usize;
    let (w, h) = (size(width), size(height));
    if !(1..=LARGEST).contains(&w) || !(1..=LARGEST).contains(&h) {
        return None;
    }
    let spot = |at: i32, size: usize| ((f64::from(at) / scale) as usize).min(size - 1);
    let numbers = [
        points.0 as usize,
        points.1 as usize,
        w,
        h,
        spot(hot.0, w),
        spot(hot.1, h),
    ];
    let mut shape: Vec<u8> = numbers
        .iter()
        .flat_map(|n| (*n as u16).to_be_bytes())
        .collect();
    for y in 0..2 * h {
        for x in 0..2 * w {
            let pixel = |half: usize| (half as f64 * scale / 2.) as usize;
            let (x, y) = (pixel(x), pixel(y));
            let pixel = if x < width && y < height {
                pixels[4 * (y * width + x)..].first_chunk().copied()
            } else {
                None
            };
            let [b, g, r, a] = pixel.unwrap_or([0; 4]);
            let full = |c: u8| match a {
                0 => 0,
                a => (u32::from(c) * 255 / u32::from(a)).min(255) as u8,
            };
            shape.extend([full(r), full(g), full(b), a]);
        }
    }
    Some(shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_as_the_viewer_wants_it() {
        // Half transparent red with its color multiplied, and a hole.
        let mut pixels = vec![0; 4 * 4 * 2];
        pixels[..4].copy_from_slice(&[0, 0, 128, 128]);
        let made = shape(&pixels, (4, 2), (3, 1), (2400, 1600), (1200, 800)).unwrap();
        let numbers: Vec<_> = made[..12]
            .as_chunks()
            .0
            .iter()
            .map(|n| u16::from_be_bytes(*n))
            .collect();
        assert_eq!(numbers, [1200, 800, 2, 1, 1, 0]);
        assert_eq!(made.len(), 12 + 16 * 2);
        assert_eq!(made[12..20], [255, 0, 0, 128, 0, 0, 0, 0]);
        // One that is odd, and those that no viewer takes.
        assert_eq!(
            shape(&pixels, (3, 1), (9, 9), (20, 20), (10, 10)).unwrap()[4..8],
            [0, 2, 0, 1]
        );
        assert!(shape(&pixels, (0, 1), (0, 0), (20, 20), (10, 10)).is_none());
        assert!(shape(&[0; 4 * 300], (300, 1), (0, 0), (20, 20), (10, 10)).is_none());
        // Nobody has said how large the screen is.
        assert!(shape(&pixels, (4, 2), (3, 1), (20, 20), (0, 0)).is_some());
        // Where a point is one pixel, it still has two rows here.
        let made = shape(&pixels, (4, 2), (3, 1), (20, 10), (20, 10)).unwrap();
        assert_eq!(made[..12], [0, 20, 0, 10, 0, 4, 0, 2, 0, 3, 0, 1]);
        assert_eq!(made.len(), 12 + 16 * 8);
        assert_eq!(made[12..20], [255, 0, 0, 128, 255, 0, 0, 128]);
    }
}
