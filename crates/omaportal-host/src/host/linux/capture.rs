//! Asks the compositor for pictures of a screen or a window. It sends one whenever
//! something changed, and tells the shape of the pointer apart from it.
use super::{
    super::pictures::picture,
    pointer, rate,
    video::{self, Pixels, Shot},
};
use crate::{
    host::{output, record},
    protocol::{Size, wire::CURSOR},
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    io,
    os::fd::{AsFd, AsRawFd},
    ptr, slice,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop, event_created_child,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::WlCallback,
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_registry,
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{
            self as toplevel, ExtForeignToplevelHandleV1 as Toplevel,
        },
        ext_foreign_toplevel_list_v1::{self as toplevels, ExtForeignToplevelListV1 as Toplevels},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as WindowSources,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as ScreenSources,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_cursor_session_v1::{
            self as pointing, ExtImageCopyCaptureCursorSessionV1 as Pointing,
        },
        ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1 as Frame},
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as Copies, Options},
        ext_image_copy_capture_session_v1::{
            self as session, ExtImageCopyCaptureSessionV1 as Session,
        },
    },
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1 as Descriptions,
    zxdg_output_v1::{self as description, ZxdgOutputV1 as Description},
};

/// Pixels that the compositor writes to.
struct Memory {
    start: *mut u8,
    len: usize,
    buffer: WlBuffer,
    width: u32,
    height: u32,
}
// SAFETY: It is one mapping without anything of the thread that made it.
unsafe impl Send for Memory {}
unsafe impl Sync for Memory {}
impl Memory {
    fn new(
        shm: &WlShm,
        handle: &QueueHandle<State>,
        (width, height): (u32, u32),
        format: wl_shm::Format,
    ) -> Result<Self> {
        let (w, h) = (i32::try_from(width)?, i32::try_from(height)?);
        let size = w.checked_mul(h).and_then(|pixels| pixels.checked_mul(4));
        let size = size.filter(|size| *size > 0).context("No picture")?;
        let file = tempfile::tempfile_in("/dev/shm")?;
        file.set_len(size as u64)?;
        let len = size as usize;
        let access = libc::PROT_READ | libc::PROT_WRITE;
        // SAFETY: A new mapping of a file that is this long.
        let start = unsafe {
            use std::os::fd::AsRawFd;
            let file = file.as_raw_fd();
            libc::mmap(ptr::null_mut(), len, access, libc::MAP_SHARED, file, 0)
        };
        if start == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().into());
        }
        let pool = shm.create_pool(file.as_fd(), size, handle, ());
        let buffer = pool.create_buffer(0, w, h, 4 * w, format, handle, ());
        pool.destroy();
        Ok(Self {
            start: start.cast(),
            len,
            buffer,
            width,
            height,
        })
    }
}
impl AsRef<[u8]> for Memory {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: The mapping is this long. Whoever has a picture keeps the
        // compositor from getting it again.
        unsafe { slice::from_raw_parts(self.start, self.len) }
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: Nobody can have a part of it anymore.
        unsafe { libc::munmap(self.start.cast(), self.len) };
    }
}

/// Pictures of a window or a screen, or those of its pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    Scene,
    Pointer,
}

/// What a session needs, and how the last picture went.
#[derive(Default)]
struct Status {
    size: (u32, u32),
    format: Option<wl_shm::Format>,
    ready: bool,
    over: bool,
    time: Duration,
    /// Some once the compositor is done with it, and true if it worked.
    done: Option<bool>,
}
#[derive(Default)]
struct State {
    screens: Vec<Screen>,
    windows: Vec<(Toplevel, Option<u32>)>,
    scene: Status,
    pointer: Status,
    /// What the screen measures in points.
    points: (i32, i32),
    inside: bool,
    hot: (i32, i32),
    /// The shape or its hot spot changed.
    changed: bool,
}
struct Screen {
    output: WlOutput,
    name: String,
}
impl State {
    fn of(&mut self, of: Of) -> &mut Status {
        match of {
            Of::Scene => &mut self.scene,
            Of::Pointer => &mut self.pointer,
        }
    }
}

/// What to watch.
pub enum Subject<'a> {
    Screen(&'a str),
    Window(u32),
}

/// A session, and the pictures that belong to it.
struct Take {
    of: Of,
    session: Session,
    frame: Option<(Frame, Arc<Memory>)>,
    spare: Vec<Arc<Memory>>,
}
impl Take {
    fn new(of: Of, session: Session) -> Self {
        Self {
            of,
            session,
            frame: None,
            spare: vec![],
        }
    }

    /// Asks for the next picture, unless it is on its way.
    fn ask(&mut self, shm: &WlShm, handle: &QueueHandle<State>, status: &mut Status) -> Result<()> {
        let size = status.size;
        if self.frame.is_some() || !status.ready || size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        // It would take misc.screencopy_force_8b = false for that.
        let format = status
            .format
            .context("The colors of this screen are too fine")?;
        self.spare.retain(|m| (m.width, m.height) == size);
        let free = |m: &Arc<Memory>| Arc::strong_count(m) == 1;
        let memory = match self.spare.iter().find(|m| free(m)) {
            Some(memory) => memory.clone(),
            None => {
                let memory = Arc::new(Memory::new(shm, handle, size, format)?);
                self.spare.push(memory.clone());
                memory
            }
        };
        let frame = self.session.create_frame(handle, self.of);
        frame.attach_buffer(&memory.buffer);
        // What it shows is from long ago.
        frame.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        frame.capture();
        self.frame = Some((frame, memory));
        Ok(())
    }

    /// The picture that is there now, if there is one.
    fn finish(&mut self, status: &mut Status) -> Option<Arc<Memory>> {
        let worked = status.done.take()?;
        let (frame, memory) = self.frame.take()?;
        frame.destroy();
        worked.then_some(memory)
    }

    fn end(&mut self) {
        if let Some((frame, _)) = self.frame.take() {
            frame.destroy();
        }
        self.session.destroy();
    }
}

/// Ends a film from another thread.
struct Shutter {
    connection: Connection,
    handle: QueueHandle<State>,
    closed: Mutex<bool>,
    news: Condvar,
}
static SHUTTER: Mutex<Option<Arc<Shutter>>> = Mutex::new(None);
/// This film ends, or the next one if there is none.
static STOPPED: AtomicBool = AtomicBool::new(false);
/// There is no other film after this one.
static OVER: AtomicBool = AtomicBool::new(false);

/// A screen may not go away while someone films it. Hyprland has ended because of
/// that, and everything on this desktop with it. So this only comes back when
/// Hyprland knows that it is over.
pub fn close() {
    OVER.store(true, Ordering::Release);
    stop();
}

/// Ends this film, so that another one can begin.
pub fn stop() {
    STOPPED.store(true, Ordering::Release);
    let Some(shutter) = SHUTTER.lock().unwrap().clone() else {
        return;
    };
    // The answer to this wakes the camera up.
    shutter.connection.display().sync(&shutter.handle, ());
    let _ = shutter.connection.flush();
    let closed = shutter.closed.lock().unwrap();
    let patience = Duration::from_secs(1);
    let _ = shutter
        .news
        .wait_timeout_while(closed, patience, |closed| !*closed);
}

/// The pointer, apart from everything else.
struct Tip {
    take: Take,
    session: Pointing,
}

pub struct Camera {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: WlShm,
    copies: Copies,
    source: Source,
    scene: Take,
    /// The scene has the pointer in it.
    painted: bool,
    pointer: Option<Tip>,
    /// The last shape that the viewer got.
    shape: Vec<u8>,
}
/// Everyone who asks this computer for something waits for a picture. Others hang up
/// after three seconds.
const PATIENCE: Duration = Duration::from_secs(1);

/// Like blocking_dispatch, but comes back by then, even if nothing has happened.
fn dispatch_until<S>(queue: &mut EventQueue<S>, state: &mut S, until: Instant) -> Result<()> {
    if queue.dispatch_pending(state)? > 0 {
        return Ok(());
    }
    if let Some(news) = queue.prepare_read() {
        let left = until.saturating_duration_since(Instant::now());
        let mut poll = libc::pollfd {
            fd: news.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: It points to one entry, whose file stays open meanwhile.
        if unsafe { libc::poll(&mut poll, 1, left.as_millis() as i32 + 1) } <= 0 {
            return Ok(());
        }
        match news.read() {
            // That was half a message, or nothing after all.
            Err(WaylandError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
            read => _ = read?,
        }
    }
    queue.dispatch_pending(state)?;
    Ok(())
}

/// What a window looks like now.
pub fn picture(id: u32) -> Result<(Vec<u8>, usize, usize)> {
    Camera::new(&Subject::Window(id), false)?.picture()
}

impl Camera {
    /// With the pointer in the picture, or apart from it.
    pub fn new(subject: &Subject, apart: bool) -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let mut state = State::default();
        let shm: WlShm = globals.bind(&handle, 1..=1, ())?;
        let copies: Copies = globals.bind(&handle, 1..=1, ())?;
        let source = match subject {
            Subject::Screen(name) => {
                bind(&globals, &handle, &mut state);
                queue.roundtrip(&mut state)?;
                let screen = state.screens.iter().find(|s| s.name == *name);
                let screen = &screen.context("The screen is gone")?.output;
                let descriptions: Descriptions = globals.bind(&handle, 2..=3, ())?;
                descriptions.get_xdg_output(screen, &handle, ());
                let sources: ScreenSources = globals.bind(&handle, 1..=1, ())?;
                sources.create_source(screen, &handle, ())
            }
            Subject::Window(id) => {
                let _list: Toplevels = globals.bind(&handle, 1..=1, ())?;
                // First the windows, and then their names.
                queue.roundtrip(&mut state)?;
                queue.roundtrip(&mut state)?;
                let window = state.windows.iter().find(|(_, known)| *known == Some(*id));
                let sources: WindowSources = globals.bind(&handle, 1..=1, ())?;
                sources.create_source(&window.context(GONE)?.0, &handle, ())
            }
        };
        // Until the pointer turns out to have a shape of its own.
        let film = copies.create_session(&source, Options::PaintCursors, &handle, Of::Scene);
        let pointer = if apart {
            let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
            let pointer = seat.get_pointer(&handle, ());
            let session = copies.create_pointer_cursor_session(&source, &pointer, &handle, ());
            let take = Take::new(
                Of::Pointer,
                session.get_capture_session(&handle, Of::Pointer),
            );
            Some(Tip { take, session })
        } else {
            None
        };
        connection.flush()?;
        Ok(Self {
            connection,
            queue,
            state,
            shm,
            copies,
            source,
            scene: Take::new(Of::Scene, film),
            painted: true,
            pointer,
            shape: vec![],
        })
    }

    /// Waits for news from Hyprland, which may take forever, or until then.
    fn step(&mut self, until: Option<Instant>) -> Result<Option<Arc<Memory>>> {
        let handle = self.queue.handle();
        self.scene.ask(&self.shm, &handle, &mut self.state.scene)?;
        if let Some(Tip { take, .. }) = &mut self.pointer {
            take.ask(&self.shm, &handle, &mut self.state.pointer)?;
        }
        self.connection.flush()?;
        match until {
            Some(until) => dispatch_until(&mut self.queue, &mut self.state, until)?,
            None => _ = self.queue.blocking_dispatch(&mut self.state)?,
        }
        if self.state.scene.over {
            bail!(GONE);
        }
        Ok(self.scene.finish(&mut self.state.scene))
    }

    /// One picture, and nothing else. There is none while the screen is off.
    pub fn picture(mut self) -> Result<(Vec<u8>, usize, usize)> {
        let until = Instant::now() + PATIENCE;
        loop {
            if let Some(memory) = self.step(Some(until))? {
                let pixels = (*memory).as_ref().to_vec();
                return Ok((pixels, memory.width as usize, memory.height as usize));
            }
            if Instant::now() >= until {
                return Err(anyhow!("The window shows nothing"));
            }
        }
    }

    /// Sends every change to the viewer, until someone stops it or there is nothing
    /// left to show.
    pub fn film(mut self) -> Result<()> {
        let shutter = Arc::new(Shutter {
            connection: self.connection.clone(),
            handle: self.queue.handle(),
            closed: Mutex::new(false),
            news: Condvar::new(),
        });
        *SHUTTER.lock().unwrap() = Some(shutter.clone());
        let mut last = None;
        let result = loop {
            if STOPPED.swap(false, Ordering::AcqRel) {
                break Ok(());
            }
            match self.step(None) {
                Err(error) => break Err(error),
                Ok(None) => {}
                Ok(Some(memory)) => {
                    let size = (memory.width, memory.height);
                    // Everything is somewhere else now.
                    if last.replace(size).is_some_and(|last| last != size) {
                        output::geometry_changed();
                    }
                    self.show(memory);
                }
            }
            self.point();
        };
        self.end();
        *SHUTTER.lock().unwrap() = None;
        *shutter.closed.lock().unwrap() = true;
        shutter.news.notify_all();
        while OVER.load(Ordering::Acquire) {
            // The one that waited for this also ends the process.
            thread::park();
        }
        result
    }

    /// Goes on with the pointer in the picture, or without it.
    fn paint(&mut self, painted: bool) {
        let options = if painted {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        self.scene.end();
        self.state.scene = Status {
            size: self.state.scene.size,
            ..Status::default()
        };
        let handle = self.queue.handle();
        let film = (self.copies).create_session(&self.source, options, &handle, Of::Scene);
        self.scene = Take::new(Of::Scene, film);
        self.painted = painted;
    }

    fn show(&self, memory: Arc<Memory>) {
        let (w, h) = (memory.width as usize, memory.height as usize);
        let Size(width, height) = rate::possible(w as i32, h as i32);
        let (width, height) = (width as usize, height as usize);
        let (pixels, stride): (Pixels, _) = if (width, height) == (w & !1, h & !1) {
            (memory, 4 * w)
        } else {
            let screen = picture::Screen {
                pixels: (*memory).as_ref(),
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
            time_us: self.state.scene.time.as_micros() as u64,
            geometry: output::geometry(),
        });
    }

    fn end(&mut self) {
        self.scene.end();
        if let Some(pointer) = &mut self.pointer {
            pointer.take.end();
            pointer.session.destroy();
        }
        let _ = self.queue.roundtrip(&mut self.state);
    }

    /// Tells the viewer what its pointer looks like now.
    fn point(&mut self) {
        let Some(Tip { take: pointer, .. }) = &mut self.pointer else {
            return;
        };
        if let Some(memory) = pointer.finish(&mut self.state.pointer) {
            // The one before is of no use.
            pointer.spare.retain(|m| Arc::ptr_eq(m, &memory));
            self.state.changed = true;
        }
        if !std::mem::take(&mut self.state.changed) || !self.state.inside {
            return;
        }
        let Some(memory) = pointer.spare.first() else {
            return;
        };
        let (width, height) = (memory.width as usize, memory.height as usize);
        let screen = self.state.scene.size;
        let pixels = (**memory).as_ref();
        // Hyprland 0.57 hands out nothing but holes, even for a pointer that is there,
        // and a black box for one that was on another screen. One that the graphics
        // card draws would be nowhere then. Hyprland never paints one twice.
        let painted = blank(pixels);
        let holes = vec![0; pixels.len()];
        let shape = pointer::shape(
            if painted { &holes } else { pixels },
            (width, height),
            self.state.hot,
            screen,
            self.state.points,
        );
        if let Some(shape) = shape.filter(|shape| *shape != self.shape) {
            record(CURSOR, &shape);
            self.shape = shape;
        }
        if painted != self.painted {
            self.paint(painted);
        }
    }
}

/// Whether this has the same color everywhere, which no pointer has.
fn blank(pixels: &[u8]) -> bool {
    let pixels = pixels.as_chunks::<4>().0;
    pixels.iter().all(|pixel| *pixel == pixels[0])
}

pub const GONE: &str = "Window no longer available. Reopen the picker.";
fn bind(globals: &GlobalList, handle: &QueueHandle<State>, state: &mut State) {
    let registry = globals.registry();
    for global in globals.contents().clone_list() {
        // The name comes with the fourth version.
        if global.interface == "wl_output" && global.version >= 4 {
            let output = registry.bind(global.name, 4, handle, state.screens.len());
            state.screens.push(Screen {
                output,
                name: String::new(),
            });
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.screens[*index].name = name;
        }
    }
}
impl Dispatch<Description, ()> for State {
    fn event(
        state: &mut Self,
        _: &Description,
        event: description::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let description::Event::LogicalSize { width, height } = event {
            state.points = (width, height);
        }
    }
}
impl Dispatch<Toplevels, ()> for State {
    fn event(
        state: &mut Self,
        _: &Toplevels,
        event: toplevels::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let toplevels::Event::Toplevel { toplevel } = event {
            state.windows.push((toplevel, None));
        }
    }
    event_created_child!(State, Toplevels, [
        toplevels::EVT_TOPLEVEL_OPCODE => (Toplevel, ()),
    ]);
}
impl Dispatch<Toplevel, ()> for State {
    fn event(
        state: &mut Self,
        window: &Toplevel,
        event: toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Hyprland's number for it, which its own list has as well.
        if let toplevel::Event::Identifier { identifier } = event
            && let Some(known) = state.windows.iter_mut().find(|(w, _)| w == window)
        {
            known.1 = u32::from_str_radix(identifier.trim_start_matches("0x"), 16).ok();
        }
    }
}
impl Dispatch<Session, Of> for State {
    fn event(
        state: &mut Self,
        _: &Session,
        event: session::Event,
        of: &Of,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_shm::Format::{Argb8888, Xrgb8888};
        let status = state.of(*of);
        match event {
            session::Event::BufferSize { width, height } => status.size = (width, height),
            session::Event::ShmFormat {
                format: WEnum::Value(format @ (Argb8888 | Xrgb8888)),
            } => {
                // Only pointers have holes.
                if status.format.is_none() || *of == Of::Pointer && format == Argb8888 {
                    status.format = Some(format);
                }
            }
            session::Event::Done => status.ready = true,
            session::Event::Stopped => status.over = true,
            _ => {}
        }
    }
}
impl Dispatch<Frame, Of> for State {
    fn event(
        state: &mut Self,
        _: &Frame,
        event: frame::Event,
        of: &Of,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let status = state.of(*of);
        match event {
            frame::Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let seconds = u64::from(tv_sec_hi) << 32 | u64::from(tv_sec_lo);
                status.time = Duration::new(seconds, tv_nsec);
            }
            frame::Event::Ready => status.done = Some(true),
            // It may have another size by now, and then says so.
            frame::Event::Failed { .. } => status.done = Some(false),
            _ => {}
        }
    }
}
impl Dispatch<Pointing, ()> for State {
    fn event(
        state: &mut Self,
        _: &Pointing,
        event: pointing::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            pointing::Event::Enter => (state.inside, state.changed) = (true, true),
            pointing::Event::Leave => state.inside = false,
            pointing::Event::Hotspot { x, y } => (state.hot, state.changed) = ((x, y), true),
            _ => {}
        }
    }
}
impl Dispatch<WlPointer, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlPointer,
        _: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore WlCallback);
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: Descriptions);
delegate_noop!(State: Source);
delegate_noop!(State: ScreenSources);
delegate_noop!(State: WindowSources);
delegate_noop!(State: Copies);

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn a_pointer_without_a_shape() {
        assert!(blank(&[0; 16]));
        assert!(blank(&[0, 0, 0, 255].repeat(4)));
        assert!(!blank(&[0, 0, 0, 255, 0, 0, 0, 0]));
    }

    #[test]
    fn a_silent_desktop_holds_nobody_up() -> Result<()> {
        let (ours, theirs) = UnixStream::pair()?;
        let connection = Connection::from_socket(ours)?;
        let mut queue = connection.new_event_queue();
        let begin = Instant::now();
        let brief = Duration::from_millis(50);
        dispatch_until(&mut queue, &mut (), begin + brief)?;
        assert!((brief..PATIENCE).contains(&begin.elapsed()));
        // One that has ended is an error, not silence.
        drop(theirs);
        assert!(dispatch_until(&mut queue, &mut (), Instant::now() + PATIENCE).is_err());
        Ok(())
    }
}
