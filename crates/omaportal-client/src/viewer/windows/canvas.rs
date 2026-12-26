//! Draws with Direct2D and writes with DirectWrite, as Windows itself does.
use anyhow::{Context as _, Result, ensure};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f64::consts::PI,
    mem::ManuallyDrop,
    ptr::null_mut,
    rc::Rc,
    slice,
};
use windows::{
    Win32::{
        Foundation::RECT,
        Globalization::GetUserDefaultLocaleName,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{
                BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
                DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, SelectObject,
            },
        },
    },
    core::{BOOL, HSTRING, Interface, w},
};
use windows_numerics::{Matrix3x2, Vector2};

const PLAIN: Matrix3x2 = Matrix3x2 {
    M11: 1.,
    M12: 0.,
    M21: 0.,
    M22: 1.,
    M31: 0.,
    M32: 0.,
};
/// Larger than every picture.
const EVERYWHERE: D2D_RECT_F = D2D_RECT_F {
    left: -1e6,
    top: -1e6,
    right: 1e6,
    bottom: 1e6,
};

/// What draws all pictures of a thread.
struct Tools {
    draw: ID2D1Factory,
    write: IDWriteFactory,
    round: ID2D1StrokeStyle,
    /// Chinese and Japanese share letters that they don't write alike.
    language: HSTRING,
    formats: RefCell<HashMap<(String, u64, bool), IDWriteTextFormat>>,
}
impl Tools {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: These only make things.
        unsafe {
            let kind = D2D1_FACTORY_TYPE_SINGLE_THREADED;
            let draw: ID2D1Factory = D2D1CreateFactory(kind, None)?;
            let style = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.,
                ..Default::default()
            };
            let mut language = [0; 85];
            let len = GetUserDefaultLocaleName(&mut language).max(1) as usize;
            Ok(Self {
                round: draw.CreateStrokeStyle(&style, None)?,
                draw,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                language: HSTRING::from_wide(&language[..len - 1]),
                formats: RefCell::default(),
            })
        }
    }
    /// They stay until the program ends.
    fn here() -> Result<&'static Self> {
        thread_local!(static HERE: Cell<Option<&'static Tools>> = const { Cell::new(None) });
        if let Some(tools) = HERE.get() {
            return Ok(tools);
        }
        let tools: &_ = Box::leak(Box::new(Self::new()?));
        HERE.set(Some(tools));
        Ok(tools)
    }
}

/// Whether what hangs on the pointer has two pixels for each one of a window.
pub const DOUBLED: bool = false;

/// Pixels as SDL wants them.
pub struct Image {
    dc: HDC,
    bitmap: HBITMAP,
    pixels: *const u8,
    size: (i32, i32),
    drawing: Rc<Drawing>,
}
impl Image {
    pub fn width(&self) -> i32 {
        self.size.0
    }
    pub fn height(&self) -> i32 {
        self.size.1
    }
    pub fn stride(&self) -> i32 {
        4 * self.size.0
    }
    /// Nothing can be added after that.
    pub fn data(&mut self) -> Result<&[u8]> {
        self.drawing.finish()?;
        let size = self.stride() as usize * self.size.1 as usize;
        // SAFETY: The bitmap has that many bytes for as long as it exists.
        unsafe {
            let _ = GdiFlush();
            Ok(slice::from_raw_parts(self.pixels, size))
        }
    }
    /// Only the picture, for somebody else.
    pub fn into_bitmap(mut self) -> Result<HBITMAP> {
        self.data()?;
        Ok(std::mem::take(&mut self.bitmap))
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        // It may still be about to draw there.
        let _ = self.drawing.finish();
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

struct Drawing {
    target: ID2D1DCRenderTarget,
    clips: Cell<usize>,
    finished: Cell<bool>,
}
impl Drawing {
    fn unclip(&self, clips: usize) {
        while self.clips.get() > clips {
            unsafe { self.target.PopLayer() };
            self.clips.set(self.clips.get() - 1);
        }
    }
    fn finish(&self) -> Result<()> {
        if !self.finished.replace(true) {
            self.unclip(0);
            unsafe { self.target.EndDraw(None, None) }.context("Could not draw")?;
        }
        Ok(())
    }
}

/// Something to draw on, in pixels, and what does it.
pub fn image(w: i32, h: i32) -> Result<(Image, Context)> {
    let tools = Tools::here()?;
    let properties = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        // Blue, green, red, alpha, multiplied by that.
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.,
        dpiY: 96.,
        ..Default::default()
    };
    let shape = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // From the top.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: The image owns everything that the target draws on, and ends that first.
    unsafe {
        let target = tools.draw.CreateDCRenderTarget(&properties)?;
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(None, &shape, DIB_RGB_COLORS, &mut pixels, None, 0)?;
        let dc = CreateCompatibleDC(None);
        let drawing = Rc::new(Drawing {
            target,
            clips: Cell::new(0),
            finished: Cell::new(true),
        });
        let image = Image {
            dc,
            bitmap,
            pixels: pixels.cast(),
            size: (w, h),
            drawing: drawing.clone(),
        };
        ensure!(
            !dc.is_invalid() && !pixels.is_null(),
            "No room for a picture"
        );
        SelectObject(dc, bitmap.into());
        let all = RECT {
            right: w,
            bottom: h,
            ..Default::default()
        };
        drawing.target.BindDC(dc, &all)?;
        drawing.target.BeginDraw();
        drawing.finished.set(false);
        // The other kind needs to know what is behind it.
        let mode = D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE;
        drawing.target.SetTextAntialiasMode(mode);
        let context = Context {
            drawing,
            state: RefCell::new(State {
                matrix: Matrix([1., 0., 0., 1., 0., 0.]),
                source: Source::Color([0., 0., 0., 1.]),
                width: 2.,
                clips: 0,
            }),
            saved: RefCell::default(),
            path: RefCell::default(),
            apart: Cell::new(false),
        };
        Ok((image, context))
    }
}

/// All lines are round here.
#[derive(Clone, Copy)]
pub enum LineJoin {
    Round,
}
#[derive(Clone, Copy)]
pub enum LineCap {
    Round,
}

type Stops = Rc<RefCell<Vec<D2D1_GRADIENT_STOP>>>;
#[derive(Clone)]
pub struct LinearGradient {
    line: [(f64, f64); 2],
    stops: Stops,
}
impl LinearGradient {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            line: [(x0, y0), (x1, y1)],
            stops: Stops::default(),
        }
    }
    pub fn add_color_stop_rgba(&self, at: f64, red: f64, green: f64, blue: f64, alpha: f64) {
        self.stops.borrow_mut().push(D2D1_GRADIENT_STOP {
            position: at as f32,
            color: color([red, green, blue, alpha]),
        });
    }
}
fn color([r, g, b, a]: [f64; 4]) -> D2D1_COLOR_F {
    let [r, g, b, a] = [r, g, b, a].map(|part| part as f32);
    D2D1_COLOR_F { r, g, b, a }
}

/// From the places that are drawn at to pixels.
#[derive(Clone, Copy)]
struct Matrix([f64; 6]);
impl Matrix {
    fn at(&self, (x, y): (f64, f64)) -> Vector2 {
        let Self([a, b, c, d, left, top]) = self;
        Vector2 {
            X: (a * x + c * y + left) as f32,
            Y: (b * x + d * y + top) as f32,
        }
    }
    /// This one, after another.
    fn after(&self, [a, b, c, d, x, y]: [f64; 6]) -> Self {
        let Self([e, f, g, h, left, top]) = self;
        Self([
            a * e + b * g,
            a * f + b * h,
            c * e + d * g,
            c * f + d * h,
            x * e + y * g + left,
            x * f + y * h + top,
        ])
    }
    /// How much larger everything gets. Negative if it is mirrored.
    fn scale(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        let area = a * d - b * c;
        area.abs().sqrt().copysign(area)
    }
    fn whole(&self) -> Matrix3x2 {
        let [a, b, c, d, x, y] = self.0.map(|part| part as f32);
        Matrix3x2 {
            M11: a,
            M12: b,
            M21: c,
            M22: d,
            M31: x,
            M32: y,
        }
    }
}

#[derive(Clone)]
enum Source {
    Color([f64; 4]),
    /// In pixels.
    Gradient([Vector2; 2], Stops),
}
#[derive(Clone)]
struct State {
    matrix: Matrix,
    source: Source,
    width: f64,
    clips: usize,
}
/// In pixels, as what is around it may turn before it is drawn.
#[derive(Clone, Copy)]
enum Step {
    Move(Vector2),
    Line(Vector2),
    Arc(D2D1_ARC_SEGMENT),
    Close,
}

/// The part of Cairo that the viewer needs.
pub struct Context {
    drawing: Rc<Drawing>,
    state: RefCell<State>,
    saved: RefCell<Vec<State>>,
    path: RefCell<Vec<Step>>,
    // What follows doesn't belong to what is there.
    apart: Cell<bool>,
}
impl Context {
    fn change(&self, by: [f64; 6]) {
        let mut state = self.state.borrow_mut();
        state.matrix = state.matrix.after(by);
    }
    pub fn scale(&self, x: f64, y: f64) {
        self.change([x, 0., 0., y, 0., 0.]);
    }
    pub fn translate(&self, x: f64, y: f64) {
        self.change([1., 0., 0., 1., x, y]);
    }
    pub fn rotate(&self, angle: f64) {
        let (sin, cos) = angle.sin_cos();
        self.change([cos, sin, -sin, cos, 0., 0.]);
    }
    pub fn save(&self) -> Result<()> {
        self.saved.borrow_mut().push(self.state.borrow().clone());
        Ok(())
    }
    pub fn restore(&self) -> Result<()> {
        let state = self.saved.borrow_mut().pop().context("Nothing was saved")?;
        self.drawing.unclip(state.clips);
        self.state.replace(state);
        Ok(())
    }
    pub fn set_line_join(&self, _: LineJoin) {}
    pub fn set_line_cap(&self, _: LineCap) {}
    pub fn set_line_width(&self, width: f64) {
        self.state.borrow_mut().width = width;
    }
    pub fn set_source_rgba(&self, red: f64, green: f64, blue: f64, alpha: f64) {
        self.state.borrow_mut().source = Source::Color([red, green, blue, alpha]);
    }
    pub fn set_source(&self, gradient: &LinearGradient) -> Result<()> {
        let mut state = self.state.borrow_mut();
        let line = gradient.line.map(|point| state.matrix.at(point));
        state.source = Source::Gradient(line, gradient.stops.clone());
        Ok(())
    }

    fn add(&self, step: Step) {
        self.path.borrow_mut().push(step);
    }
    fn at(&self, x: f64, y: f64) -> Vector2 {
        self.state.borrow().matrix.at((x, y))
    }
    pub fn new_path(&self) {
        self.apart.set(false);
        self.path.borrow_mut().clear();
    }
    pub fn new_sub_path(&self) {
        self.apart.set(true);
    }
    pub fn move_to(&self, x: f64, y: f64) {
        self.apart.set(false);
        self.add(Step::Move(self.at(x, y)));
    }
    pub fn line_to(&self, x: f64, y: f64) {
        self.add(Step::Line(self.at(x, y)));
    }
    /// To the right first, then down.
    pub fn arc(&self, x: f64, y: f64, radius: f64, from: f64, to: f64) {
        let mut turn = to - from;
        while turn < 0. {
            turn += 2. * PI;
        }
        let at = |part: f64| {
            let (sin, cos) = (from + part * turn).sin_cos();
            (x + radius * cos, y + radius * sin)
        };
        let (left, top) = at(0.);
        if self.apart.get() || self.path.borrow().is_empty() {
            self.move_to(left, top);
        } else {
            self.line_to(left, top);
        }
        let scale = self.state.borrow().matrix.scale();
        let size = (radius * scale.abs()) as f32;
        // A whole circle would end where it starts, which is nothing.
        for part in [0.5, 1.] {
            let (x, y) = at(part);
            self.add(Step::Arc(D2D1_ARC_SEGMENT {
                point: self.at(x, y),
                size: D2D_SIZE_F {
                    width: size,
                    height: size,
                },
                rotationAngle: 0.,
                sweepDirection: match scale > 0. {
                    true => D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    false => D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                },
                arcSize: D2D1_ARC_SIZE_SMALL,
            }));
        }
    }
    pub fn rectangle(&self, x: f64, y: f64, w: f64, h: f64) {
        self.move_to(x, y);
        for (x, y) in [(x + w, y), (x + w, y + h), (x, y + h)] {
            self.line_to(x, y);
        }
        self.close_path();
    }
    pub fn close_path(&self) {
        self.add(Step::Close);
    }

    /// The path. There is a new one after that.
    fn shape(&self) -> Result<ID2D1PathGeometry> {
        // SAFETY: Everything is copied.
        unsafe {
            let shape = Tools::here()?.draw.CreatePathGeometry()?;
            let sink = shape.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let (mut start, mut open) = (Vector2::default(), false);
            for step in self.path.borrow().iter() {
                let ends = matches!(step, Step::Move(_) | Step::Close);
                if ends && open {
                    sink.EndFigure(match step {
                        Step::Close => D2D1_FIGURE_END_CLOSED,
                        _ => D2D1_FIGURE_END_OPEN,
                    });
                } else if !ends && !open {
                    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                }
                open = !ends;
                match step {
                    Step::Move(to) => start = *to,
                    Step::Line(to) => sink.AddLine(*to),
                    Step::Arc(arc) => sink.AddArc(arc),
                    Step::Close => {}
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            self.new_path();
            Ok(shape)
        }
    }
    fn brush(&self) -> Result<ID2D1Brush> {
        let target = &self.drawing.target;
        // SAFETY: Everything is copied.
        unsafe {
            Ok(match &self.state.borrow().source {
                Source::Color(parts) => {
                    target.CreateSolidColorBrush(&color(*parts), None)?.cast()?
                }
                Source::Gradient([from, to], stops) => {
                    let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: *from,
                        endPoint: *to,
                    };
                    let (gamma, beyond) = (D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP);
                    let stops =
                        target.CreateGradientStopCollection(&stops.borrow(), gamma, beyond)?;
                    target
                        .CreateLinearGradientBrush(&line, None, &stops)?
                        .cast()?
                }
            })
        }
    }
    pub fn fill(&self) -> Result<()> {
        let (shape, brush) = (self.shape()?, self.brush()?);
        unsafe { self.drawing.target.FillGeometry(&shape, &brush, None) };
        Ok(())
    }
    pub fn stroke(&self) -> Result<()> {
        let (shape, brush, round) = (self.shape()?, self.brush()?, &Tools::here()?.round);
        let state = self.state.borrow();
        let width = (state.width * state.matrix.scale().abs()) as f32;
        unsafe {
            self.drawing
                .target
                .DrawGeometry(&shape, &brush, width, round)
        };
        Ok(())
    }
    pub fn clip(&self) {
        let Ok(shape) = self.shape() else {
            return;
        };
        let mut layer = D2D1_LAYER_PARAMETERS {
            contentBounds: EVERYWHERE,
            geometricMask: ManuallyDrop::new(shape.cast().ok()),
            maskTransform: PLAIN,
            opacity: 1.,
            ..Default::default()
        };
        // SAFETY: It keeps the shape by itself.
        unsafe {
            self.drawing.target.PushLayer(&layer, None);
            ManuallyDrop::drop(&mut layer.geometricMask);
        }
        let clips = self.drawing.clips.get() + 1;
        self.drawing.clips.set(clips);
        self.state.borrow_mut().clips = clips;
    }
    pub fn paint(&self) -> Result<()> {
        let brush = self.brush()?;
        unsafe { self.drawing.target.FillRectangle(&EVERYWHERE, &brush) };
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Font<'a> {
    pub family: &'a str,
    pub size: f64,
    pub bold: bool,
}
impl Font<'_> {
    fn format(self) -> Result<IDWriteTextFormat> {
        let tools = Tools::here()?;
        let name = (self.family.to_owned(), self.size.to_bits(), self.bold);
        if let Some(format) = tools.formats.borrow().get(&name) {
            return Ok(format.clone());
        }
        // SAFETY: Everything is copied.
        let format = unsafe {
            let mut fonts = None;
            tools.write.GetSystemFontCollection(&mut fonts, false)?;
            let family = HSTRING::from(self.family);
            let (mut at, mut exists) = (0, BOOL(0));
            fonts
                .context("No fonts")?
                .FindFamilyName(&family, &mut at, &mut exists)?;
            // Windows 10 only has this one.
            let family = if exists.as_bool() {
                family
            } else {
                w!("Segoe UI").to_hstring()
            };
            let weight = match self.bold {
                true => DWRITE_FONT_WEIGHT_BOLD,
                false => DWRITE_FONT_WEIGHT_NORMAL,
            };
            let format = tools.write.CreateTextFormat(
                &family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                self.size as f32,
                &tools.language,
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format
        };
        tools.formats.borrow_mut().insert(name, format.clone());
        Ok(format)
    }
    /// DirectWrite finds a font for every letter by itself.
    fn layout(self, text: &str) -> Result<IDWriteTextLayout> {
        let (format, text) = (self.format()?, text.encode_utf16().collect::<Vec<_>>());
        let write = &Tools::here()?.write;
        Ok(unsafe { write.CreateTextLayout(&text, &format, 1e6, 1e6)? })
    }
}
fn length(layout: &IDWriteTextLayout) -> Result<f64> {
    let mut size = DWRITE_TEXT_METRICS::default();
    unsafe { layout.GetMetrics(&mut size)? };
    Ok(size.widthIncludingTrailingWhitespace.into())
}
pub fn width(_: &Context, font: Font, text: &str) -> Result<f64> {
    length(&font.layout(text)?)
}
/// Letters stand on the line. Returns where the text ends.
pub fn write(c: &Context, font: Font, text: &str, x: f64, line: f64) -> Result<f64> {
    let (words, brush) = (font.layout(text)?, c.brush()?);
    let (mut lines, mut count) = ([DWRITE_LINE_METRICS::default(); 8], 0);
    unsafe {
        words.GetLineMetrics(Some(&mut lines), &mut count)?;
        let from = Vector2 {
            X: x as f32,
            Y: line as f32 - lines[0].baseline,
        };
        let (target, colorful) = (&c.drawing.target, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        target.SetTransform(&c.state.borrow().matrix.whole());
        target.DrawTextLayout(from, &words, &brush, colorful);
        target.SetTransform(&PLAIN);
    }
    Ok(x + length(&words)?)
}
/// Whether to show the signs of a Mac's keys. No keyboard here has them.
pub fn key_signs(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    // Blue, green, red, alpha.
    fn pixels(image: &mut Image) -> Vec<[u8; 4]> {
        let (w, stride) = (image.width() as usize, image.stride() as usize);
        let rows = image.data().unwrap().chunks(stride);
        let row = |row: &[u8]| row[..4 * w].as_chunks().0.to_vec();
        rows.flat_map(row).collect()
    }

    #[test]
    fn draws_from_the_top_left() -> Result<()> {
        let (mut image, c) = canvas(4, 3)?;
        c.set_source_rgba(1., 0.5, 0., 1.);
        c.rectangle(1., 0., 2., 1.);
        c.fill()?;
        let seen = pixels(&mut image);
        let orange = [0, 128, 255, 255];
        let clear = [0; 4];
        assert_eq!(seen[..4], [clear, orange, orange, clear]);
        assert!(seen[4..].iter().all(|pixel| *pixel == clear));
        Ok(())
    }
    fn canvas(w: i32, h: i32) -> Result<(Image, Context)> {
        super::image(w, h)
    }

    #[test]
    fn arcs_turn_like_the_hands_of_a_clock() -> Result<()> {
        use std::f64::consts::FRAC_PI_2;
        let (mut image, c) = canvas(20, 20)?;
        c.set_source_rgba(0., 0., 0., 1.);
        c.set_line_width(2.);
        // From the right to the bottom, and nothing leads there.
        c.move_to(1., 1.);
        c.new_sub_path();
        c.arc(10., 10., 8., 0., FRAC_PI_2);
        c.stroke()?;
        let seen = pixels(&mut image);
        let at = |x: usize, y: usize| seen[20 * y + x][3];
        assert!(at(17, 11) > 200 && at(11, 17) > 200 && at(15, 15) > 200);
        assert!(at(4, 4) == 0 && at(9, 9) == 0 && at(4, 15) == 0 && at(15, 4) == 0);
        Ok(())
    }

    #[test]
    fn colors_run_into_each_other_inside_of_a_shape() -> Result<()> {
        let (mut image, c) = canvas(10, 2)?;
        let colors = LinearGradient::new(0., 0., 10., 0.);
        colors.add_color_stop_rgba(0., 1., 0., 0., 1.);
        colors.add_color_stop_rgba(1., 0., 0., 1., 1.);
        c.set_source(&colors)?;
        c.rectangle(0., 0., 10., 1.);
        c.fill()?;
        let seen = pixels(&mut image);
        assert!(seen[0][2] > 220 && seen[9][0] > 220 && seen[5][0].abs_diff(seen[5][2]) < 60);
        assert_eq!(seen[10..], [[0; 4]; 10]);
        Ok(())
    }

    #[test]
    fn what_is_around_a_path_may_turn_before_it_is_drawn() -> Result<()> {
        let (mut image, c) = canvas(20, 20)?;
        c.set_source_rgba(0., 0., 0., 1.);
        c.save()?;
        c.translate(10., 10.);
        c.scale(-2., 2.);
        c.set_line_width(1.);
        c.move_to(1., -3.);
        c.line_to(4., -3.);
        c.rotate(std::f64::consts::FRAC_PI_2);
        c.stroke()?;
        c.restore()?;
        // What a clip hides comes back after it.
        c.save()?;
        c.rectangle(0., 12., 5., 8.);
        c.clip();
        c.paint()?;
        c.restore()?;
        c.rectangle(18., 18., 2., 2.);
        c.fill()?;
        let seen = pixels(&mut image);
        let at = |x: usize, y: usize| seen[20 * y + x][3];
        assert!(at(5, 4) > 200 && at(14, 4) == 0 && at(5, 9) == 0);
        assert!(at(2, 15) == 255 && at(7, 15) == 0 && at(19, 19) == 255);
        Ok(())
    }

    #[test]
    fn letters_stand_upright_on_their_line() -> Result<()> {
        let (mut image, c) = canvas(40, 40)?;
        let font = Font {
            family: "Segoe UI Variable Text",
            size: 30.,
            bold: true,
        };
        c.set_source_rgba(1., 1., 1., 1.);
        let end = write(&c, font, "L", 5., 32.)?;
        assert_eq!(end, 5. + width(&c, font, "L")?);
        let seen = pixels(&mut image);
        let ink = |rows: std::ops::Range<usize>| {
            let rows = seen[40 * rows.start..40 * rows.end].iter();
            rows.map(|pixel| u32::from(pixel[3])).sum::<u32>()
        };
        // The foot of an L is at the bottom, and nothing is below the line.
        assert!(ink(27..32) > 2 * ink(12..17) && ink(12..17) > 0);
        assert_eq!(ink(34..40), 0);
        assert!(width(&c, font, "備忘錄")? > 60.);
        Ok(())
    }
}
