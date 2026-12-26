//! Draws with Core Graphics and writes with Core Text, as macOS itself does.
use anyhow::{Context as _, Result, ensure};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
    slice,
};

type Ref = *const c_void;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point(f64, f64);
#[repr(C)]
#[derive(Clone, Copy)]
struct Area(Point, Point);
#[repr(C)]
struct Transform([f64; 6]);

unsafe extern "C" {
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCTFontAttributeName: Ref;
    static kCTForegroundColorFromContextAttributeName: Ref;
    fn CFRetain(object: Ref) -> Ref;
    fn CFRelease(object: Ref);
    fn CFStringCreateWithBytes(
        allocator: Ref,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFDictionaryCreate(
        allocator: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_calls: *const c_void,
        value_calls: *const c_void,
    ) -> Ref;
    fn CFAttributedStringCreate(allocator: Ref, text: Ref, attributes: Ref) -> Ref;

    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        stride: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGBitmapContextGetData(c: Ref) -> *mut u8;
    fn CGBitmapContextGetBytesPerRow(c: Ref) -> usize;
    fn CGContextFlush(c: Ref);
    fn CGContextScaleCTM(c: Ref, x: f64, y: f64);
    fn CGContextTranslateCTM(c: Ref, x: f64, y: f64);
    fn CGContextRotateCTM(c: Ref, angle: f64);
    fn CGContextSaveGState(c: Ref);
    fn CGContextRestoreGState(c: Ref);
    fn CGContextSetLineJoin(c: Ref, join: LineJoin);
    fn CGContextSetLineCap(c: Ref, cap: LineCap);
    fn CGContextSetLineWidth(c: Ref, width: f64);
    fn CGContextSetRGBFillColor(c: Ref, red: f64, green: f64, blue: f64, alpha: f64);
    fn CGContextSetRGBStrokeColor(c: Ref, red: f64, green: f64, blue: f64, alpha: f64);
    fn CGContextBeginPath(c: Ref);
    fn CGContextMoveToPoint(c: Ref, x: f64, y: f64);
    fn CGContextAddLineToPoint(c: Ref, x: f64, y: f64);
    fn CGContextAddArc(c: Ref, x: f64, y: f64, radius: f64, from: f64, to: f64, clockwise: i32);
    fn CGContextAddRect(c: Ref, area: Area);
    fn CGContextClosePath(c: Ref);
    fn CGContextFillPath(c: Ref);
    fn CGContextStrokePath(c: Ref);
    fn CGContextReplacePathWithStrokedPath(c: Ref);
    fn CGContextClip(c: Ref);
    fn CGContextGetClipBoundingBox(c: Ref) -> Area;
    fn CGContextFillRect(c: Ref, area: Area);
    fn CGGradientCreateWithColorComponents(
        space: Ref,
        components: *const f64,
        locations: *const f64,
        count: usize,
    ) -> Ref;
    fn CGContextDrawLinearGradient(c: Ref, gradient: Ref, from: Point, to: Point, options: u32);
    fn CGContextSetTextMatrix(c: Ref, matrix: Transform);
    fn CGContextSetTextPosition(c: Ref, x: f64, y: f64);

    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Ref) -> Ref;
    fn CTFontCreateWithName(name: Ref, size: f64, matrix: Ref) -> Ref;
    fn CTFontCreateCopyWithSymbolicTraits(
        font: Ref,
        size: f64,
        matrix: Ref,
        traits: u32,
        mask: u32,
    ) -> Ref;
    fn CTLineCreateWithAttributedString(text: Ref) -> Ref;
    fn CTLineGetTypographicBounds(
        line: Ref,
        ascent: *mut f64,
        descent: *mut f64,
        leading: *mut f64,
    ) -> f64;
    fn CTLineDraw(line: Ref, c: Ref);
}

/// One of the many things here that count who uses them.
struct Object(Ref);
impl Object {
    fn new(object: Ref) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
    fn text(text: &str) -> Option<Self> {
        const UTF8: u32 = 0x0800_0100;
        // SAFETY: It copies the bytes.
        Self::new(unsafe {
            CFStringCreateWithBytes(null(), text.as_ptr(), text.len() as isize, UTF8, 0)
        })
    }
}
impl Clone for Object {
    fn clone(&self) -> Self {
        Self(unsafe { CFRetain(self.0) })
    }
}
impl Drop for Object {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

/// Pixels as SDL wants them.
pub struct Image {
    bitmap: Object,
    size: (i32, i32),
}
impl Image {
    pub fn width(&self) -> i32 {
        self.size.0
    }
    pub fn height(&self) -> i32 {
        self.size.1
    }
    pub fn stride(&self) -> i32 {
        unsafe { CGBitmapContextGetBytesPerRow(self.bitmap.0) as i32 }
    }
    pub fn data(&mut self) -> Result<&[u8]> {
        let size = self.stride() as usize * self.size.1 as usize;
        // SAFETY: The bitmap has that many bytes for as long as it exists.
        unsafe {
            CGContextFlush(self.bitmap.0);
            let data = CGBitmapContextGetData(self.bitmap.0);
            ensure!(!data.is_null(), "No pixels");
            Ok(slice::from_raw_parts(data, size))
        }
    }
}

/// Whether what hangs on the pointer has two pixels for each one of a window.
pub const DOUBLED: bool = true;

/// Something to draw on, in pixels, and what does it.
pub fn image(w: i32, h: i32) -> Result<(Image, Context)> {
    // Blue, green, red, alpha, multiplied by that.
    const LAYOUT: u32 = 2 | 2 << 12;
    let bitmap = unsafe {
        // Colors arrive as they are.
        let space = Object::new(CGColorSpaceCreateDeviceRGB()).context("No colors")?;
        let (w, h) = (usize::try_from(w)?, usize::try_from(h)?);
        CGBitmapContextCreate(null_mut(), w, h, 8, 0, space.0, LAYOUT)
    };
    let bitmap = Object::new(bitmap).context("No room for a picture")?;
    let context = Context {
        c: bitmap.clone(),
        gradient: RefCell::default(),
        apart: Cell::new(false),
    };
    // Down is positive, except for letters.
    context.translate(0., h.into());
    context.scale(1., -1.);
    unsafe { CGContextSetTextMatrix(bitmap.0, Transform([1., 0., 0., -1., 0., 0.])) };
    let size = (w, h);
    Ok((Image { bitmap, size }, context))
}

#[repr(i32)]
#[derive(Clone, Copy)]
pub enum LineJoin {
    Round = 1,
}
#[repr(i32)]
#[derive(Clone, Copy)]
pub enum LineCap {
    Round = 1,
}

type Stops = Rc<RefCell<Vec<(f64, [f64; 4])>>>;
#[derive(Clone)]
pub struct LinearGradient {
    line: [Point; 2],
    stops: Stops,
}
impl LinearGradient {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            line: [Point(x0, y0), Point(x1, y1)],
            stops: Stops::default(),
        }
    }
    pub fn add_color_stop_rgba(&self, at: f64, red: f64, green: f64, blue: f64, alpha: f64) {
        let stop = (at, [red, green, blue, alpha]);
        self.stops.borrow_mut().push(stop);
    }
}

/// The part of Cairo that the viewer needs.
pub struct Context {
    c: Object,
    // Instead of the color.
    gradient: RefCell<Option<LinearGradient>>,
    // What follows doesn't belong to what is there.
    apart: Cell<bool>,
}
impl Context {
    pub fn scale(&self, x: f64, y: f64) {
        unsafe { CGContextScaleCTM(self.c.0, x, y) }
    }
    pub fn translate(&self, x: f64, y: f64) {
        unsafe { CGContextTranslateCTM(self.c.0, x, y) }
    }
    pub fn rotate(&self, angle: f64) {
        unsafe { CGContextRotateCTM(self.c.0, angle) }
    }
    pub fn save(&self) -> Result<()> {
        unsafe { CGContextSaveGState(self.c.0) };
        Ok(())
    }
    pub fn restore(&self) -> Result<()> {
        unsafe { CGContextRestoreGState(self.c.0) };
        Ok(())
    }
    pub fn set_line_join(&self, join: LineJoin) {
        unsafe { CGContextSetLineJoin(self.c.0, join) }
    }
    pub fn set_line_cap(&self, cap: LineCap) {
        unsafe { CGContextSetLineCap(self.c.0, cap) }
    }
    pub fn set_line_width(&self, width: f64) {
        unsafe { CGContextSetLineWidth(self.c.0, width) }
    }
    pub fn set_source_rgba(&self, red: f64, green: f64, blue: f64, alpha: f64) {
        *self.gradient.borrow_mut() = None;
        unsafe {
            CGContextSetRGBFillColor(self.c.0, red, green, blue, alpha);
            CGContextSetRGBStrokeColor(self.c.0, red, green, blue, alpha);
        }
    }
    pub fn set_source(&self, gradient: &LinearGradient) -> Result<()> {
        *self.gradient.borrow_mut() = Some(gradient.clone());
        Ok(())
    }

    pub fn new_path(&self) {
        self.apart.set(false);
        unsafe { CGContextBeginPath(self.c.0) }
    }
    pub fn new_sub_path(&self) {
        self.apart.set(true);
    }
    pub fn move_to(&self, x: f64, y: f64) {
        self.apart.set(false);
        unsafe { CGContextMoveToPoint(self.c.0, x, y) }
    }
    pub fn line_to(&self, x: f64, y: f64) {
        unsafe { CGContextAddLineToPoint(self.c.0, x, y) }
    }
    /// To the right first, then down.
    pub fn arc(&self, x: f64, y: f64, radius: f64, from: f64, to: f64) {
        if self.apart.get() {
            self.move_to(x + radius * from.cos(), y + radius * from.sin());
        }
        unsafe { CGContextAddArc(self.c.0, x, y, radius, from, to, 0) }
    }
    pub fn rectangle(&self, x: f64, y: f64, w: f64, h: f64) {
        unsafe { CGContextAddRect(self.c.0, Area(Point(x, y), Point(w, h))) }
    }
    pub fn close_path(&self) {
        unsafe { CGContextClosePath(self.c.0) }
    }

    // Colors that run into each other fill whatever they may.
    fn flood(&self, gradient: &LinearGradient) -> Result<()> {
        const BEYOND_BOTH_ENDS: u32 = 3;
        let stops = gradient.stops.borrow();
        let places: Vec<f64> = stops.iter().map(|(at, _)| *at).collect();
        let colors: Vec<f64> = stops.iter().flat_map(|(_, color)| *color).collect();
        let [from, to] = gradient.line;
        // SAFETY: Both lists are as long as it says, and it copies them.
        unsafe {
            let space = Object::new(CGColorSpaceCreateDeviceRGB()).context("No colors")?;
            let (colors, places) = (colors.as_ptr(), places.as_ptr());
            let made = CGGradientCreateWithColorComponents(space.0, colors, places, stops.len());
            let made = Object::new(made).context("No gradient")?;
            CGContextDrawLinearGradient(self.c.0, made.0, from, to, BEYOND_BOTH_ENDS);
        }
        Ok(())
    }
    fn flood_path(&self, gradient: &LinearGradient) -> Result<()> {
        self.save()?;
        self.clip();
        let flooded = self.flood(gradient);
        self.restore()?;
        flooded
    }
    pub fn fill(&self) -> Result<()> {
        match &*self.gradient.borrow() {
            Some(gradient) => self.flood_path(gradient)?,
            None => unsafe { CGContextFillPath(self.c.0) },
        }
        Ok(())
    }
    pub fn stroke(&self) -> Result<()> {
        match &*self.gradient.borrow() {
            Some(gradient) => {
                unsafe { CGContextReplacePathWithStrokedPath(self.c.0) };
                self.flood_path(gradient)?;
            }
            None => unsafe { CGContextStrokePath(self.c.0) },
        }
        Ok(())
    }
    pub fn clip(&self) {
        unsafe { CGContextClip(self.c.0) }
    }
    pub fn paint(&self) -> Result<()> {
        match &*self.gradient.borrow() {
            Some(gradient) => self.flood(gradient)?,
            None => unsafe { CGContextFillRect(self.c.0, CGContextGetClipBoundingBox(self.c.0)) },
        }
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
    fn load(self) -> Option<Object> {
        const SYSTEM: [u32; 2] = [2, 3];
        const BOLD: u32 = 1 << 1;
        // Names of the system's own font start with a dot. It has no other.
        unsafe {
            if self.family.is_empty() || self.family.starts_with('.') {
                let kind = SYSTEM[usize::from(self.bold)];
                return Object::new(CTFontCreateUIFontForLanguage(kind, self.size, null()));
            }
            let name = Object::text(self.family)?;
            let font = Object::new(CTFontCreateWithName(name.0, self.size, null()))?;
            if self.bold {
                let bold = CTFontCreateCopyWithSymbolicTraits(font.0, 0., null(), BOLD, BOLD);
                return Object::new(bold).or(Some(font));
            }
            Some(font)
        }
    }
    // What a text in this font looks like. A color comes when it is drawn.
    fn attributes(self) -> Option<Object> {
        type Known = HashMap<(String, u64, bool), Object>;
        thread_local!(static KNOWN: RefCell<Known> = RefCell::default());
        let name = (self.family.to_owned(), self.size.to_bits(), self.bold);
        KNOWN.with_borrow_mut(|known| {
            if let Some(attributes) = known.get(&name) {
                return Some(attributes.clone());
            }
            let font = self.load()?;
            // SAFETY: It keeps what both lists hold.
            let attributes = Object::new(unsafe {
                let keys = [
                    kCTFontAttributeName,
                    kCTForegroundColorFromContextAttributeName,
                ];
                let values = [font.0, kCFBooleanTrue];
                CFDictionaryCreate(
                    null(),
                    keys.as_ptr(),
                    values.as_ptr(),
                    2,
                    &raw const kCFTypeDictionaryKeyCallBacks,
                    &raw const kCFTypeDictionaryValueCallBacks,
                )
            })?;
            known.insert(name, attributes.clone());
            Some(attributes)
        })
    }
    /// Core Text finds a font for every letter by itself.
    fn line(self, text: &str) -> Result<Object> {
        let line = || {
            let (text, attributes) = (Object::text(text)?, self.attributes()?);
            unsafe {
                let text = CFAttributedStringCreate(null(), text.0, attributes.0);
                Object::new(CTLineCreateWithAttributedString(Object::new(text)?.0))
            }
        };
        line().context("Cannot write this text")
    }
}
fn length(line: &Object) -> f64 {
    unsafe { CTLineGetTypographicBounds(line.0, null_mut(), null_mut(), null_mut()) }
}
pub fn width(_: &Context, font: Font, text: &str) -> Result<f64> {
    Ok(length(&font.line(text)?))
}
/// Letters stand on the line. Returns where the text ends.
pub fn write(c: &Context, font: Font, text: &str, x: f64, line: f64) -> Result<f64> {
    let words = font.line(text)?;
    unsafe {
        CGContextSetTextPosition(c.c.0, x, line);
        CTLineDraw(words.0, c.c.0);
    }
    Ok(x + length(&words))
}
/// Whether some font has all the signs of keys. The one of macOS does.
pub fn key_signs(_: &str) -> bool {
    true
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
    fn letters_stand_upright_on_their_line() -> Result<()> {
        let (mut image, c) = canvas(40, 40)?;
        let font = Font {
            family: ".SystemUIFont",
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
