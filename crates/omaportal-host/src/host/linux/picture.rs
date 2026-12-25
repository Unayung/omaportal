//! Turns what the compositor shows into what H.264 stores: brightness for every
//! pixel, and one color for four of them.
use std::thread;

/// Pixels of a screen as blue, green, red and something that doesn't matter.
#[derive(Clone, Copy)]
pub struct Screen<'a> {
    pub pixels: &'a [u8],
    pub stride: usize,
    pub width: usize,
    pub height: usize,
}

/// Three planes in one piece: brightness, then blue and red at half the size.
#[derive(Default)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    data: Vec<u8>,
}

/// More take longer to start than they save.
const THREADS: usize = 3;

impl Picture {
    pub fn planes(&self) -> [&[u8]; 3] {
        let (y, colors) = self.data.split_at(self.width * self.height);
        let (u, v) = colors.split_at(colors.len() / 2);
        [y, u, v]
    }

    /// Halves the size this often and doubles it again, which leaves less to
    /// compress. Zero keeps every pixel. Both sides have to be even.
    pub fn take(&mut self, from: Screen, blur: u32) {
        let (w, h) = (from.width, from.height);
        assert!(w % 2 == 0 && h % 2 == 0 && from.stride >= 4 * w);
        (self.width, self.height) = (w, h);
        self.data.resize(w * h * 3 / 2, 0);
        let (y, colors) = self.data.split_at_mut(w * h);
        let (u, v) = colors.split_at_mut(w * h / 4);
        // Every thread gets its own rows of all three.
        let rows = h.div_ceil(2 * THREADS).next_multiple_of(4) * 2;
        thread::scope(|scope| {
            let parts = y
                .chunks_mut(rows * w)
                .zip(u.chunks_mut(rows * w / 4))
                .zip(v.chunks_mut(rows * w / 4))
                .enumerate();
            for (i, ((y, u), v)) in parts {
                let mut work = move || {
                    let source = &from.pixels[i * rows * from.stride..];
                    convert(source, from.stride, w, y, u, v);
                    if blur > 0 {
                        soften(y, w, 1 << blur);
                        soften(u, w / 2, 1 << (blur - 1));
                        soften(v, w / 2, 1 << (blur - 1));
                    }
                };
                // The last part is for this thread.
                if (i + 1) * rows < h {
                    scope.spawn(work);
                } else {
                    work();
                }
            }
        });
    }
}

/// Brightness and colors after BT.709, in the range that video uses.
fn convert(source: &[u8], stride: usize, w: usize, y: &mut [u8], u: &mut [u8], v: &mut [u8]) {
    let lines = y.chunks_exact_mut(2 * w);
    let colors = u.chunks_exact_mut(w / 2).zip(v.chunks_exact_mut(w / 2));
    for (line, (y, (u, v))) in lines.zip(colors).enumerate() {
        let top = &source[2 * line * stride..][..4 * w];
        let bottom = &source[(2 * line + 1) * stride..][..4 * w];
        let (above, below) = y.split_at_mut(w);
        brightness(top, above);
        brightness(bottom, below);
        tint(top, bottom, u, v);
    }
}

fn brightness(pixels: &[u8], y: &mut [u8]) {
    for ([b, g, r, _], y) in pixels.as_chunks().0.iter().zip(y) {
        let [b, g, r] = [*b, *g, *r].map(u32::from);
        *y = ((1016 * b + 10_064 * g + 2991 * r + (16 << 14) + (1 << 13)) >> 14) as u8;
    }
}

fn tint(top: &[u8], bottom: &[u8], u: &mut [u8], v: &mut [u8]) {
    let four = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
    for (((a, b), u), v) in four.zip(u).zip(v) {
        let two = |of: &[u8; 8], i: usize| i32::from(of[i]) + i32::from(of[i + 4]);
        let sum = |i: usize| two(a, i) + two(b, i);
        let (blue, green, red) = (sum(0), sum(1), sum(2));
        *u = ((7196 * blue - 5547 * green - 1649 * red + (128 << 16) + (1 << 15)) >> 16) as u8;
        *v = ((7196 * red - 6536 * green - 660 * blue + (128 << 16) + (1 << 15)) >> 16) as u8;
    }
}

/// Every square of this size gets its average.
fn soften(plane: &mut [u8], w: usize, size: usize) {
    if size < 2 {
        return;
    }
    let mut sums = vec![0u32; w.div_ceil(size)];
    for lines in plane.chunks_mut(size * w) {
        sums.fill(0);
        for line in lines.chunks_exact(w) {
            for (sum, part) in sums.iter_mut().zip(line.chunks(size)) {
                *sum += part.iter().map(|p| u32::from(*p)).sum::<u32>();
            }
        }
        let tall = lines.len() / w;
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum /= (tall * size.min(w - i * size)) as u32;
        }
        for line in lines.chunks_exact_mut(w) {
            for (sum, part) in sums.iter().zip(line.chunks_mut(size)) {
                part.fill(*sum as u8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(width: usize, height: usize, color: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let place = |i: usize| color(i % width, i / width);
        let pixel = |[r, g, b]: [u8; 3]| [b, g, r, 0];
        (0..width * height).flat_map(|i| pixel(place(i))).collect()
    }
    fn screen(pixels: &[u8], width: usize, height: usize) -> Screen<'_> {
        Screen {
            pixels,
            stride: 4 * width,
            width,
            height,
        }
    }

    #[test]
    fn colors_of_bt709() {
        for (color, expected) in [
            ([0, 0, 0], [16, 128, 128]),
            ([255, 255, 255], [235, 128, 128]),
            ([255, 0, 0], [63, 102, 240]),
            ([0, 255, 0], [173, 42, 26]),
            ([0, 0, 255], [32, 240, 118]),
            ([128, 128, 128], [126, 128, 128]),
        ] {
            // Enough rows for every thread.
            let pixels = filled(32, 50, |_, _| color);
            let mut picture = Picture::default();
            for blur in 0..3 {
                picture.take(screen(&pixels, 32, 50), blur);
                for (plane, value) in picture.planes().iter().zip(expected) {
                    assert!(plane.iter().all(|p| *p == value), "{color:?} {value}");
                }
            }
            assert_eq!(picture.planes().map(<[u8]>::len), [1600, 400, 400]);
        }
    }

    #[test]
    fn every_pixel_stays_in_its_place() {
        let (w, h) = (36, 44);
        let pixels = filled(w, h, |x, y| [(4 * x + y) as u8; 3]);
        let mut picture = Picture::default();
        picture.take(screen(&pixels, w, h), 0);
        let [y, ..] = picture.planes();
        for (i, value) in y.iter().enumerate() {
            let gray = (4 * (i % w) + i / w) as f64;
            assert!((f64::from(*value) - 16. - gray * 219. / 255.).abs() < 1.);
        }
        // The rest of every row is something else.
        let wide = Screen {
            pixels: &pixels,
            stride: 4 * w,
            width: 20,
            height: h,
        };
        let first = y[w];
        picture.take(wide, 0);
        assert_eq!(picture.planes()[0][20], first);
    }

    #[test]
    #[ignore = "measures the speed of a release build"]
    fn speed() {
        let (w, h) = (2400, 1600);
        let pixels = filled(w, h, |x, y| [x as u8, y as u8, (x * y / 64) as u8]);
        let mut picture = Picture::default();
        for blur in 0..3 {
            let start = std::time::Instant::now();
            for _ in 0..50 {
                picture.take(screen(&pixels, w, h), blur);
            }
            println!("blur {blur}: {:?}", start.elapsed() / 50);
        }
    }

    #[test]
    fn less_detail_in_the_same_size() {
        let (w, h) = (40, 24);
        let pixels = filled(w, h, |x, y| [if (x + y) % 2 == 0 { 255 } else { 0 }; 3]);
        let mut picture = Picture::default();
        picture.take(screen(&pixels, w, h), 1);
        assert!(picture.planes()[0].iter().all(|p| (125..=126).contains(p)));
        // Sizes that don't divide still end at the edge.
        let mut plane: Vec<u8> = (0..42).map(|i| (i % 7) * 10).collect();
        soften(&mut plane, 7, 4);
        assert_eq!(plane[..7], [15, 15, 15, 15, 50, 50, 50]);
        assert_eq!(plane[..7], plane[35..]);
    }
}
