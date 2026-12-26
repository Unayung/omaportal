//! Asks Windows for pictures of a window or a screen. It sends one whenever something
//! changed. What belongs to a window, such as its menus, is in the same picture, but only as
//! far as it is in front of that. The rest needs pictures of its own.
use super::{
    super::{
        output,
        pictures::{
            picture, rate,
            video::{self, Pixels, Shot},
        },
    },
    mirror,
    windows::handle,
};
use crate::protocol::Size;
use ::windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice,
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, factory},
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    iter, slice,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub const GONE: &str = "Window no longer available. Reopen the picker.";

#[derive(Clone, Copy)]
pub enum Subject {
    Window(HWND),
    Screen(HMONITOR),
}

/// Another window that goes on top of the picture, from this place on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub window: u32,
    pub at: (i32, i32),
}

enum News {
    /// There is a new one of this window, or of what the camera is for.
    Picture(u32),
    /// What goes on top, from back to front.
    Pieces(Vec<Piece>),
    /// There is nothing left to see.
    Over,
}
/// What the camera is for.
const MAIN: u32 = 0;

/// One picture, as blue, green, red and how much of each pixel is there.
#[derive(Clone)]
struct Frame {
    pixels: Arc<Vec<u8>>,
    width: usize,
    height: usize,
    time_us: u64,
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
/// One is on its way to us while Windows draws the next.
const FRAMES: i32 = 2;
/// Nobody sees more of them.
const PAUSE: Duration = Duration::from_micros(16_000);
/// Nothing moves if there is no picture for so long.
const QUIET: Duration = Duration::from_millis(400);

/// Older versions of Windows only show the window itself.
pub static COMPANY: AtomicBool = AtomicBool::new(false);

/// What is being filmed.
struct Shutter {
    tell: Sender<News>,
    session: GraphicsCaptureSession,
    company: bool,
    pieces: Vec<Piece>,
}
static SHUTTER: Mutex<Option<Shutter>> = Mutex::new(None);

/// What the viewer saw is gone, whether Windows says so or not.
pub fn stop() {
    if let Some(shutter) = &*SHUTTER.lock().unwrap() {
        let _ = shutter.tell.send(News::Over);
    }
}

/// Whether menus and dialogs are in the picture. Windows adds those of every window of the
/// same program that opened since the beginning.
pub fn keep_company(company: bool) {
    if let Some(shutter) = &mut *SHUTTER.lock().unwrap()
        && shutter.company != company
    {
        shutter.company = company;
        let _ = shutter.session.SetIncludeSecondaryWindows(company);
    }
}

/// Puts these on top of the picture, from back to front.
pub fn put(pieces: Vec<Piece>) {
    if let Some(shutter) = &mut *SHUTTER.lock().unwrap()
        && shutter.pieces != pieces
    {
        shutter.pieces.clone_from(&pieces);
        let _ = shutter.tell.send(News::Pieces(pieces));
    }
}

/// What takes the pictures.
#[derive(Clone)]
struct Studio {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The same device for the part of Windows that takes them.
    source: IDirect3DDevice,
}

/// Looks at one window or a screen.
struct Lens {
    studio: Studio,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    /// Not long ago.
    resized: bool,
    /// Where a picture has to go before we can read it.
    tray: Option<ID3D11Texture2D>,
    buffers: [Arc<Vec<u8>>; 4],
    _item: GraphicsCaptureItem,
}

pub struct Camera {
    lens: Lens,
    tell: Sender<News>,
    news: Receiver<News>,
    /// The newest picture through the lens.
    last: Option<Frame>,
    pieces: Vec<Extra>,
    /// Pictures with those on top.
    mixed: [Arc<Vec<u8>>; 4],
}
struct Extra {
    piece: Piece,
    lens: Lens,
    last: Option<Frame>,
}

/// Computers without a graphics card still have a device, which is slower.
fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let make = |kind: D3D_DRIVER_TYPE| {
        let (mut device, mut context) = (None, None);
        // SAFETY: It fills both, or fails.
        let made = unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        made.ok()?;
        device.zip(context)
    };
    make(D3D_DRIVER_TYPE_HARDWARE)
        .or_else(|| make(D3D_DRIVER_TYPE_WARP))
        .context("Direct3D doesn't work on that computer")
}

/// What a window looks like now.
pub fn picture(id: u32) -> Result<(Vec<u8>, usize, usize)> {
    Camera::new(Subject::Window(handle(id)))?.picture()
}

impl Studio {
    fn new() -> Result<Self> {
        let (device, context) = device()?;
        let shared: IDXGIDevice = device.cast()?;
        // SAFETY: The device is there.
        let source = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&shared) }?.cast()?;
        Ok(Self {
            device,
            context,
            source,
        })
    }
}

impl Lens {
    fn new(studio: &Studio, subject: Subject, number: u32, tell: &Sender<News>) -> Result<Self> {
        let items = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: The window or the screen is there, or it fails.
        let item: GraphicsCaptureItem = match subject {
            Subject::Window(window) => unsafe { items.CreateForWindow(window) }.context(GONE)?,
            Subject::Screen(screen) => unsafe { items.CreateForMonitor(screen) }?,
        };
        let size = item.Size()?;
        let source = &studio.source;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(source, FORMAT, FRAMES, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // The viewer has a pointer of its own.
        session.SetIsCursorCaptureEnabled(false)?;
        // Older versions of Windows don't know these. They draw a frame around the window.
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetMinUpdateInterval(TimeSpan {
            Duration: PAUSE.as_nanos() as i64 / 100,
        });
        if number == MAIN {
            let company = session.SetIncludeSecondaryWindows(true).is_ok();
            COMPANY.store(company, Ordering::Relaxed);
        }
        let new = tell.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = new.send(News::Picture(number));
            Ok(())
        }))?;
        if number == MAIN {
            let tell = tell.clone();
            item.Closed(&TypedEventHandler::new(move |_, _| {
                let _ = tell.send(News::Over);
                Ok(())
            }))?;
        }
        session.StartCapture()?;
        Ok(Self {
            studio: studio.clone(),
            pool,
            session,
            size,
            resized: false,
            tray: None,
            buffers: Default::default(),
            _item: item,
        })
    }

    /// The newest picture, if there is one that nobody has seen yet.
    fn newest(&mut self) -> Result<Option<Frame>> {
        let mut newest = None;
        // It says that there are no more with an error.
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else {
            return Ok(None);
        };
        let size = frame.ContentSize()?;
        if size != self.size && size.Width > 1 && size.Height > 1 {
            // What is there now has the old size. Windows draws another one at once.
            frame.Close()?;
            self.size = size;
            self.resized = true;
            self.pool
                .Recreate(&self.studio.source, FORMAT, FRAMES, size)?;
            return Ok(None);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: Every picture is a texture.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
        let time_us = frame.SystemRelativeTime()?.Duration as u64 / 10;
        let frame_ = self.read(&texture, time_us)?;
        frame.Close()?;
        Ok(Some(frame_))
    }

    fn read(&mut self, texture: &ID3D11Texture2D, time_us: u64) -> Result<Frame> {
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: It only describes the texture.
        unsafe { texture.GetDesc(&mut about) };
        let (width, height) = (about.Width as usize, about.Height as usize);
        let fits = |tray: &ID3D11Texture2D| {
            let mut own = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: As above.
            unsafe { tray.GetDesc(&mut own) };
            (own.Width, own.Height) == (about.Width, about.Height)
        };
        if !self.tray.as_ref().is_some_and(fits) {
            about.Usage = D3D11_USAGE_STAGING;
            about.BindFlags = 0;
            about.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            about.MiscFlags = 0;
            // SAFETY: The description is that of a texture that we can read.
            unsafe {
                self.studio
                    .device
                    .CreateTexture2D(&about, None, Some(&mut self.tray))?
            };
        }
        let tray = self.tray.as_ref().context("No room for a picture")?;
        let context = &self.studio.context;
        let pixels = fill(&mut self.buffers, |pixels| {
            pixels.resize(4 * width * height, 0);
            let mut place = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: Both have the same size and format. The rows are there until Unmap.
            unsafe {
                context.CopyResource(tray, texture);
                context.Map(tray, 0, D3D11_MAP_READ, 0, Some(&mut place))?;
                let start = place.pData.cast::<u8>();
                for (y, row) in pixels.chunks_exact_mut(4 * width).enumerate() {
                    let from = start.add(y * place.RowPitch as usize);
                    row.copy_from_slice(slice::from_raw_parts(from, row.len()));
                }
                context.Unmap(tray, 0);
            }
            Ok(())
        })?;
        Ok(Frame {
            pixels,
            width,
            height,
            time_us,
        })
    }
}

/// Writes into one that nobody looks at anymore. The newest one waits, one is on its way, and
/// one may be sent again, so there have to be four.
fn fill(
    buffers: &mut [Arc<Vec<u8>>],
    write: impl FnOnce(&mut Vec<u8>) -> Result<()>,
) -> Result<Arc<Vec<u8>>> {
    let mut all = buffers.iter_mut();
    let free = all.find(|buffer| Arc::strong_count(buffer) == 1);
    let free = free.context("No room for a picture")?;
    write(Arc::get_mut(free).unwrap())?;
    Ok(free.clone())
}

impl Drop for Lens {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Camera {
    pub fn new(subject: Subject) -> Result<Self> {
        let (tell, news) = mpsc::channel();
        Ok(Self {
            lens: Lens::new(&Studio::new()?, subject, MAIN, &tell)?,
            tell,
            news,
            last: None,
            pieces: vec![],
            mixed: Default::default(),
        })
    }

    /// One picture, and nothing else.
    pub fn picture(mut self) -> Result<(Vec<u8>, usize, usize)> {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.news.recv_timeout(left) {
                Ok(News::Over) => bail!(GONE),
                Ok(_) => {}
                Err(_) => return Err(anyhow!("The window shows nothing")),
            }
            if let Some(frame) = self.lens.newest()? {
                return Ok((frame.pixels.to_vec(), frame.width, frame.height));
            }
        }
    }

    /// Sends every change to the viewer, until there is nothing left to show.
    pub fn film(mut self) -> Result<()> {
        *SHUTTER.lock().unwrap() = Some(Shutter {
            tell: self.tell.clone(),
            session: self.lens.session.clone(),
            company: true,
            pieces: vec![],
        });
        let mut size = None;
        loop {
            let first = match self.news.recv_timeout(QUIET) {
                Ok(news) => news,
                // The last picture may be from when Windows was still busy with a new size.
                Err(RecvTimeoutError::Timeout) => {
                    if std::mem::take(&mut self.lens.resized) {
                        mirror::redraw();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => bail!(GONE),
            };
            let begun = Instant::now();
            let mut changed = false;
            for news in iter::once(first).chain(self.news.try_iter().collect::<Vec<_>>()) {
                changed |= match news {
                    News::Picture(MAIN) => {
                        let new = self.lens.newest()?;
                        let changed = new.is_some();
                        self.last = new.or(self.last.take());
                        changed
                    }
                    News::Picture(window) => self.renew(window),
                    News::Pieces(pieces) => self.arrange(pieces),
                    News::Over => return Ok(()),
                };
            }
            if let Some(last) = self.last.clone().filter(|_| changed) {
                // Everything is somewhere else now.
                let now = (last.width, last.height);
                if size.replace(now).is_some_and(|size| size != now) {
                    output::geometry_changed();
                }
                show(self.mix(last)?);
            }
            thread::sleep(PAUSE.saturating_sub(begun.elapsed()));
        }
    }

    /// Looks at these from now on.
    fn arrange(&mut self, pieces: Vec<Piece>) -> bool {
        let mut before = std::mem::take(&mut self.pieces);
        for piece in pieces {
            let known = before.iter().position(|e| e.piece.window == piece.window);
            let extra = known.map(|at| before.swap_remove(at)).or_else(|| {
                let subject = Subject::Window(handle(piece.window));
                let lens = Lens::new(&self.lens.studio, subject, piece.window, &self.tell);
                let lens = lens.inspect_err(|error| eprintln!("No picture of a menu: {error}"));
                Some(Extra {
                    piece,
                    lens: lens.ok()?,
                    last: None,
                })
            });
            self.pieces
                .extend(extra.map(|extra| Extra { piece, ..extra }));
        }
        true
    }

    /// One of them changed. It may be gone already.
    fn renew(&mut self, window: u32) -> bool {
        let mut pieces = self.pieces.iter_mut();
        let Some(extra) = pieces.find(|extra| extra.piece.window == window) else {
            return false;
        };
        let new = extra.lens.newest().unwrap_or_default();
        let changed = new.is_some();
        extra.last = new.or(extra.last.take());
        changed
    }

    /// The picture with everything on top.
    fn mix(&mut self, below: Frame) -> Result<Frame> {
        if self.pieces.iter().all(|extra| extra.last.is_none()) {
            return Ok(below);
        }
        let pixels = fill(&mut self.mixed, |pixels| {
            pixels.clone_from(&below.pixels);
            for extra in &self.pieces {
                if let Some(above) = &extra.last {
                    lay(pixels, below.width, above, extra.piece.at);
                }
            }
            Ok(())
        })?;
        Ok(Frame { pixels, ..below })
    }
}

/// Puts one picture on another one of this width. What is outside of that isn't there.
fn lay(below: &mut [u8], width: usize, above: &Frame, (x, y): (i32, i32)) {
    let left = (-x).max(0) as usize;
    let end = above.width.min((width as i32 - x).max(0) as usize);
    if left >= end {
        return;
    }
    let lines = above.pixels.chunks_exact(4 * above.width).enumerate();
    for (line, from) in lines {
        let start = (y as isize + line as isize) * width as isize + x as isize + left as isize;
        let Ok(start) = usize::try_from(start) else {
            continue;
        };
        let from = &from[4 * left..4 * end];
        let Some(into) = below.get_mut(4 * start..4 * start + from.len()) else {
            return;
        };
        for (into, from) in into
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(from.as_chunks::<4>().0)
        {
            // The colors already have only that much light.
            let rest = 255 - u32::from(from[3]);
            for (into, from) in into.iter_mut().zip(from) {
                *into = (u32::from(*from) + (u32::from(*into) * rest + 127) / 255).min(255) as u8;
            }
        }
    }
}

fn show(frame: Frame) {
    let (w, h) = (frame.width, frame.height);
    let Size(width, height) = rate::possible(w as i32, h as i32);
    let (width, height) = (width as usize, height as usize);
    let (pixels, stride): (Pixels, _) = if (width, height) == (w & !1, h & !1) {
        (frame.pixels, 4 * w)
    } else {
        let screen = picture::Screen {
            pixels: &frame.pixels,
            stride: 4 * w,
            width: w,
            height: h,
        };
        let smaller = picture::scale(screen, (width, height));
        (Arc::new(smaller), 4 * width)
    };
    video::show(Shot {
        pixels,
        stride,
        width,
        height,
        time_us: frame.time_us,
        geometry: output::geometry(),
    });
}

#[test]
fn a_menu_goes_on_top() {
    let frame = |width: usize, height: usize, pixel: [u8; 4]| Frame {
        pixels: Arc::new(pixel.repeat(width * height)),
        width,
        height,
        time_us: 0,
    };
    // Which pixels of a picture of 4x3 this one changes.
    let changes = |above: &Frame, at| {
        let mut below = vec![100; 4 * 4 * 3];
        lay(&mut below, 4, above, at);
        let pixels = below
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect::<Vec<_>>();
        pixels.as_chunks::<4>().0.to_vec()
    };
    let full = frame(2, 2, [7, 7, 7, 255]);
    let rows = changes(&full, (1, 1));
    assert_eq!(
        rows,
        [[100, 100, 100, 100], [100, 7, 7, 100], [100, 7, 7, 100]]
    );
    // Only a part of it is inside.
    assert_eq!(changes(&full, (3, -1))[..2], [[100, 100, 100, 7], [100; 4]]);
    assert_eq!(changes(&full, (-1, 2))[1..], [[100; 4], [7, 100, 100, 100]]);
    for outside in [(4, 0), (-2, 0), (0, 3), (0, -2)] {
        assert_eq!(changes(&full, outside), [[100; 4]; 3]);
    }
    // Half of the light comes through, or all of it.
    assert_eq!(changes(&frame(1, 1, [30, 30, 30, 128]), (0, 0))[0][0], 80);
    assert_eq!(changes(&frame(1, 1, [0; 4]), (0, 0))[0][0], 100);
}
