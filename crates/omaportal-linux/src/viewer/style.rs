// What the viewer draws itself looks like the desktop it is on, and changes with
// it. Sizes are those of a desktop with ordinary text. Larger text makes
// everything larger, and pictures have as many pixels as the display does.
use super::{display::wake, fonts, keys::Rect};
use crate::protocol::Size;
use anyhow::Result;
use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, LineCap, LineJoin};
use omaportal_session::look::{self, Border, Color, Control, Look, Surface};
use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2 as HALF, PI},
    rc::Rc,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

pub struct Style {
    pub look: Look,
    // Pixels for each unit of a window.
    density: f64,
    // Whatever was drawn with another number has to be drawn again.
    pub turn: u32,
}
impl Style {
    pub fn scale(&self) -> f64 {
        self.look.scale.into()
    }
}

struct Current {
    style: Rc<Style>,
    news: Option<Receiver<Look>>,
    // Nothing should be seen before the first ones.
    awaited: bool,
}
impl Current {
    fn wear(&mut self, look: Look, density: f64) {
        let turn = self.style.turn + 1;
        self.awaited = false;
        self.style = Rc::new(Style {
            look,
            density,
            turn,
        });
    }
}

thread_local!(static CURRENT: RefCell<Current> = RefCell::new(Current {
    style: Rc::new(Style { look: Look::default(), density: 2., turn: 0 }),
    news: None,
    awaited: false,
}));

/// Looks like this desktop from now on. Finding out how takes a moment, which
/// this doesn't wait for.
pub fn follow() {
    let (tell, news) = channel();
    look::follow(move |look| {
        let heard = tell.send(look).is_ok();
        wake();
        heard
    });
    CURRENT.with_borrow_mut(|current| {
        current.news = Some(news);
        current.awaited = true;
    });
}

/// Returns whether everything has to be drawn again.
pub fn changed() -> bool {
    CURRENT.with_borrow_mut(|current| {
        let look = current
            .news
            .as_ref()
            .and_then(|news| news.try_iter().last());
        let density = current.style.density;
        look.map(|look| current.wear(look, density)).is_some()
    })
}

/// Sharp on a display with this many pixels for each unit of a window.
pub fn fit(density: f64) {
    CURRENT.with_borrow_mut(|current| {
        if density > 0. && density != current.style.density {
            let look = current.style.look.clone();
            let awaited = current.awaited;
            current.wear(look, density);
            current.awaited = awaited;
        }
    })
}

pub fn style() -> Rc<Style> {
    CURRENT.with_borrow_mut(|current| {
        if current.awaited {
            let news = current.news.as_ref();
            let first = news.and_then(|news| news.recv_timeout(Duration::from_millis(500)).ok());
            let look = first.unwrap_or_else(|| current.style.look.clone());
            current.wear(look, current.style.density);
        }
        current.style.clone()
    })
}

#[cfg(test)]
pub fn wear(look: Look) {
    CURRENT.with_borrow_mut(|current| current.wear(look, 2.));
}

/// How large something is drawn in a window that it has to fit into.
pub fn scale(Size(w, h): Size, (cw, ch): (f64, f64)) -> f64 {
    let room = (f64::from(w) / cw).min(f64::from(h) / ch);
    style().scale().min(room).max(0.01)
}

/// In the units that something is drawn in, `width` of them wide.
pub fn inside(Rect(left, top, w, _): Rect, width: f64, x: f64, y: f64) -> (f64, f64) {
    ((x - left) * width / w, (y - top) * width / w)
}

fn parts(color: Color) -> [f64; 4] {
    [color.red, color.green, color.blue, color.alpha].map(f64::from)
}

/// Somewhere to draw, and what to draw with.
pub struct Pen {
    pub c: Context,
    pub style: Rc<Style>,
    font: Cell<(f64, bool)>,
}
impl Pen {
    pub fn new(w: f64, h: f64) -> Result<(ImageSurface, Self)> {
        let style = style();
        let pixels = style.scale() * style.density;
        Self::with(style, pixels, w, h)
    }
    /// In the units of the window, for what is next to text of the app.
    pub fn unscaled(w: f64, h: f64) -> Result<(ImageSurface, Self)> {
        let style = style();
        let pixels = style.density;
        Self::with(style, pixels, w, h)
    }
    /// For Wayland, which wants whole numbers here.
    pub fn doubled(w: f64, h: f64) -> Result<(ImageSurface, Self)> {
        let style = style();
        let scale = style.scale();
        let even = |v: f64| (v * scale).ceil() / scale;
        Self::with(style, 2. * scale, even(w), even(h))
    }
    /// Only to measure text.
    pub fn ruler() -> Result<Self> {
        Ok(Self::new(1., 1.)?.1)
    }
    fn with(style: Rc<Style>, pixels: f64, w: f64, h: f64) -> Result<(ImageSurface, Self)> {
        let size = |v: f64| (v * pixels - 0.01).ceil().max(1.) as i32;
        let surface = ImageSurface::create(Format::ARgb32, size(w), size(h))?;
        let c = Context::new(&surface)?;
        c.scale(pixels, pixels);
        c.set_line_join(LineJoin::Round);
        c.set_line_cap(LineCap::Round);
        let font = Cell::new((12., false));
        Ok((surface, Self { c, style, font }))
    }
    pub fn look(&self) -> &Look {
        &self.style.look
    }
    pub fn ink(&self, color: Color) {
        let [red, green, blue, alpha] = parts(color);
        self.c.set_source_rgba(red, green, blue, alpha);
    }

    pub fn outline(&self, Rect(x, y, w, h): Rect, radius: f64) {
        let r = radius.min(w / 2.).min(h / 2.).max(0.);
        self.c.new_path();
        if r == 0. {
            self.c.rectangle(x, y, w, h);
            return;
        }
        self.c.arc(x + w - r, y + r, r, -HALF, 0.);
        self.c.arc(x + w - r, y + h - r, r, 0., HALF);
        self.c.arc(x + r, y + h - r, r, HALF, PI);
        self.c.arc(x + r, y + r, r, PI, PI + HALF);
        self.c.close_path();
    }
    pub fn fill(&self, at: Rect, radius: f64, color: Color) -> Result<()> {
        self.outline(at, radius);
        self.ink(color);
        self.c.fill()?;
        Ok(())
    }
    /// Along the inside of the edge.
    fn frame(&self, Rect(x, y, w, h): Rect, radius: f64, border: &Border) -> Result<()> {
        let (width, half) = (f64::from(border.width), f64::from(border.width) / 2.);
        if width <= 0. {
            return Ok(());
        }
        let inner = Rect(x + half, y + half, w - width, h - width);
        self.outline(inner, (radius - half).max(0.));
        if let [color] = border.colors.as_slice() {
            self.ink(*color);
        } else {
            let [from, to] = border.line(w as f32, h as f32);
            let at = |(px, py): (f32, f32)| (x + f64::from(px), y + f64::from(py));
            let ((x0, y0), (x1, y1)) = (at(from), at(to));
            let colors = cairo::LinearGradient::new(x0, y0, x1, y1);
            let last = border.colors.len().saturating_sub(1).max(1) as f64;
            for (i, color) in border.colors.iter().enumerate() {
                let [red, green, blue, alpha] = parts(*color);
                colors.add_color_stop_rgba(i as f64 / last, red, green, blue, alpha);
            }
            self.c.set_source(&colors)?;
        }
        self.c.set_line_width(width);
        self.c.stroke()?;
        Ok(())
    }
    /// The corners of something that is as far from others as a window is.
    pub fn corner(&self) -> f64 {
        f64::from(self.look().radius).min(18.)
    }
    pub fn panel(&self, at: Rect, surface: &Surface) -> Result<()> {
        // What is below comes from another computer. It must not shine through
        // as much as a theme may want for a desktop.
        let mut background = surface.background;
        background.alpha = background.alpha.max(0.95);
        self.fill(at, self.corner(), background)?;
        self.frame(at, self.corner(), &surface.border)
    }
    pub fn control(&self, at: Rect, control: &Control) -> Result<()> {
        let corner = self.look().corner(6.).into();
        self.fill(at, corner, control.fill)?;
        let border = Border {
            colors: vec![control.border],
            angle: 0.,
            width: control.width,
        };
        self.frame(at, corner, &border)
    }

    pub fn font(&self, size: f64, bold: bool) {
        self.font.set((size, bold));
    }
    // Calls back with each part of the text, once its font is set.
    fn each(&self, text: &str, mut part: impl FnMut(&str) -> Result<()>) -> Result<()> {
        let (size, bold) = self.font.get();
        let weight = if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        };
        self.c.set_font_size(size);
        for (family, text) in fonts::parts(&self.look().font, text) {
            self.c.select_font_face(&family, FontSlant::Normal, weight);
            part(text)?;
        }
        Ok(())
    }
    pub fn width(&self, text: &str) -> Result<f64> {
        let mut width = 0.;
        self.each(text, |part| {
            width += self.c.text_extents(part)?.x_advance();
            Ok(())
        })?;
        Ok(width)
    }
    /// Texts of any script share a line. Returns where this one ends.
    pub fn write(&self, text: &str, x: f64, middle: f64) -> Result<f64> {
        let (size, _) = self.font.get();
        let mut x = x;
        // Capital letters are about this high in all fonts.
        let line = middle + size * 0.36;
        self.each(text, |part| {
            self.c.move_to(x, line);
            self.c.show_text(part)?;
            x += self.c.text_extents(part)?.x_advance();
            Ok(())
        })?;
        self.c.new_path();
        Ok(x)
    }
    pub fn center(&self, text: &str, x: f64, middle: f64) -> Result<()> {
        self.write(text, x - self.width(text)? / 2., middle)?;
        Ok(())
    }
    pub fn fitted(&self, text: &str, width: f64) -> Result<String> {
        Ok(self.wrap(text, width, 1)?.pop().unwrap_or_default())
    }
    /// Between words, or anywhere in a text without spaces.
    pub fn wrap(&self, text: &str, width: f64, rows: usize) -> Result<Vec<String>> {
        let fits = |s: &str| -> Result<bool> { Ok(self.width(s)? <= width) };
        let mut lines = vec![];
        let mut rest = text.trim();
        while !rest.is_empty() {
            if fits(rest)? {
                lines.push(rest.to_owned());
                break;
            }
            let last = lines.len() + 1 == rows;
            let (mut end, mut space) = (0, None);
            for (at, ch) in rest.char_indices() {
                let next = at + ch.len_utf8();
                let line = &rest[..next];
                if !(if last {
                    fits(&format!("{line}…"))?
                } else {
                    fits(line)?
                }) {
                    break;
                }
                if ch == ' ' {
                    space = Some(at);
                }
                end = next;
            }
            if last {
                lines.push(format!("{}…", rest[..end].trim_end()));
                break;
            }
            // Even a single character may be too wide. Never loop forever.
            let end = space
                .unwrap_or(end)
                .max(rest.chars().next().map_or(0, char::len_utf8));
            lines.push(rest[..end].trim_end().to_owned());
            rest = rest[end..].trim_start();
        }
        Ok(lines)
    }
}

#[test]
fn draws_text_that_fits() -> Result<()> {
    let pen = Pen::ruler()?;
    pen.font(13.5, false);
    let wrapped = |text: &str, rows| pen.wrap(text, 120., rows).unwrap();
    assert_eq!(wrapped("short", 2), ["short"]);
    assert_eq!(wrapped("", 2).len(), 0);
    let words = "Turn on Remote Login in the settings of the Mac";
    assert_eq!(wrapped(words, 9).join(" "), words);
    let cut = wrapped(words, 2);
    assert!(cut.len() == 2 && cut[1].ends_with('…'));
    let dense = "a".repeat(80);
    assert_eq!(wrapped(&dense, 20).concat(), dense);
    let mixed = "M5 上的備忘錄 Notes";
    assert!(pen.width(mixed)? > pen.width("M5 Notes")?);
    assert_eq!(pen.write(mixed, 4., 9.)?, 4. + pen.width(mixed)?);
    Ok(())
}

#[test]
fn has_the_pixels_of_the_display() -> Result<()> {
    let pixels = |w, h| {
        let (surface, _) = Pen::new(w, h).unwrap();
        (surface.width(), surface.height())
    };
    assert_eq!(pixels(100., 50.), (200, 100));
    let before = style().turn;
    fit(2.);
    assert_eq!(style().turn, before);
    fit(1.5);
    assert_ne!(style().turn, before);
    assert_eq!(pixels(101., 50.), (152, 75));
    wear(Look {
        scale: 1.25,
        ..Look::default()
    });
    assert_eq!(pixels(100., 50.), (250, 125));
    let (dragged, _) = Pen::doubled(33., 17.)?;
    assert_eq!((dragged.width() % 2, dragged.height() % 2), (0, 0));
    // As large as the text, but never larger than the window.
    assert_eq!(scale(Size(1000, 1000), (100., 100.)), 1.25);
    assert_eq!(scale(Size(1000, 80), (100., 100.)), 0.8);
    assert_eq!(
        inside(Rect(10., 20., 125., 50.), 100., 135., 45.),
        (100., 20.)
    );
    Ok(())
}

#[test]
fn takes_the_newest_look_once() {
    let (tell, news) = channel();
    let look = |radius| Look {
        radius,
        ..Look::default()
    };
    tell.send(look(1.)).unwrap();
    CURRENT.with_borrow_mut(|current| {
        current.news = Some(news);
        current.awaited = true;
    });
    // Another display doesn't end the wait for the first one.
    fit(3.);
    assert_eq!(style().look.radius, 1.);
    assert!(!changed());
    let before = style().turn;
    tell.send(look(2.)).unwrap();
    tell.send(look(3.)).unwrap();
    assert!(changed() && !changed());
    assert_eq!((style().look.radius, style().density), (3., 3.));
    assert_ne!(style().turn, before);
}
