//! One window of this computer for a viewer that sees it and types there. It stays on its
//! desktop, in the size that the viewer wants, and goes back to its place in the end.
use super::{
    super::{
        output,
        pictures::{rate, video},
        record, send,
    },
    apps::Apps,
    capture::{self, Camera, GONE, Piece, Subject},
    clipboard, desktop, exit, fail, greet,
    hands::{self, Hands},
    keys, pointer,
    windows::{self, Event, Window, frame, handle, number, size},
};
use crate::{
    host::names::clean,
    protocol::{
        COMMAND, Phase, Scale, Size,
        wire::{BLOCKED, CHILD_WINDOW, END, TITLE},
    },
};
use ::windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE,
            DwmSetWindowAttribute,
        },
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    },
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
            EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
            EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MOVESIZESTART, GetForegroundWindow, GetLastActivePopup,
            GetWindowPlacement, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, OBJID_CURSOR,
            OBJID_WINDOW, PostMessageW, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL,
            SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
            SetWindowPlacement, SetWindowPos, ShowWindowAsync, WINDOWPLACEMENT, WM_CANCELMODE,
            WM_CLOSE, WPF_ASYNCWINDOWPLACEMENT,
        },
    },
};
use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeSet,
    convert::Infallible,
    sync::{Mutex, MutexGuard, OnceLock, atomic::Ordering, mpsc::Receiver},
    thread,
    time::{Duration, Instant},
};

struct Session {
    /// The app that the viewer asked for.
    app: String,
    place: Mutex<Place>,
    /// Without them, the viewer only looks.
    hands: Option<Hands>,
    pressed: Mutex<keys::Pressed>,
    /// When the viewer last pressed something in the window.
    touched: Mutex<Option<Instant>>,
    /// When the app was started for this.
    begun: Option<Instant>,
    /// The windows that the viewer knows of.
    known: Mutex<BTreeSet<u32>>,
    front: Mutex<Front>,
    /// The menus and dialogs that opened with ours in front.
    company: Mutex<BTreeSet<u32>>,
    /// Where they are, from front to back.
    parts: Mutex<Vec<Part>>,
    /// How far from there the button went down that is held.
    held: Mutex<Option<(i32, i32)>>,
}
/// A menu or a dialog in the picture.
#[derive(Clone, Copy)]
struct Part {
    window: u32,
    dialog: bool,
    place: RECT,
    /// How far from there the viewer sees it.
    way: (i32, i32),
}
/// Which window is in front.
#[derive(Clone, Copy, PartialEq)]
enum Front {
    Ours,
    /// This one, right after ours.
    Next(u32),
    Other,
}
static SESSION: OnceLock<Session> = OnceLock::new();

/// How long an app may take to open its first window. The viewer waits longer.
const OPENING: Duration = Duration::from_secs(12);
/// V, which pastes.
pub const PASTE: i32 = 9;
/// What appears within this time after a press is what that was for.
const FOLLOWS: Duration = Duration::from_secs(4);
/// How long the next window may take when the first one of an app only said that it starts.
const NEXT: Duration = Duration::from_secs(2);
/// A window is in front after this time, or it doesn't get there.
const FOCUSING: Duration = Duration::from_millis(150);
/// How long the viewer says that something is in the way.
const WARNING: Duration = Duration::from_secs(3);
/// Nobody presses the button that fills the screen again so soon, only an app does.
const INSISTS: Duration = Duration::from_secs(1);
/// A window that hasn't moved for this long has the size that it was meant to get.
const CHANGING: Duration = Duration::from_millis(200);

pub fn window(id: u32, pid: i32, rate: i32, allowed: bool) -> Result<()> {
    desktop::check()?;
    let window = Window::of(handle(id)).filter(|window| window.pid == pid);
    let window = window.context(GONE)?;
    let apps = Apps::installed();
    let bundle = apps.owner(&window).context(GONE)?;
    show(window, bundle, None, rate, allowed)
}

pub fn mirror(bundle: &str, rate: i32, allowed: bool, front: bool) -> Result<()> {
    desktop::check()?;
    let apps = Apps::installed();
    let mut windows = windows::all()?;
    windows.retain(|w| w.worthwhile() && apps.owner(w).as_deref() == Some(bundle));
    if windows.len() > 1 && !front {
        send(b"CHOOSE\n");
        exit(0);
    }
    let mut begun = None;
    let window = match windows.into_iter().next() {
        Some(window) => window,
        None => {
            begun = Some(Instant::now());
            open(&apps, bundle)?
        }
    };
    let (id, pid) = (window.id, window.pid);
    let (name, title) = (apps.name(bundle, &window), clean(window.title_or_class()));
    send(format!("TARGET\t{id}\t{pid}\t{name}\t{title}\n").as_bytes());
    show(window, bundle.to_owned(), begun, rate, allowed)
}

/// Starts an app and waits for its window.
fn open(apps: &Apps, bundle: &str) -> Result<Window> {
    let app = apps
        .get(bundle)
        .context("Application no longer installed")?;
    let before: Vec<_> = windows::all()?.iter().map(|w| w.id).collect();
    hands::touch();
    app.start()?;
    let begin = Instant::now();
    while begin.elapsed() < OPENING {
        thread::sleep(Duration::from_millis(50));
        let mut new = windows::all()?.into_iter();
        let own = |w: &Window| {
            let new = !before.contains(&w.id) && w.worthwhile();
            new && apps.owner(w).as_deref() == Some(bundle)
        };
        if let Some(window) = new.find(own) {
            return Ok(window);
        }
    }
    bail!("App opened without a shareable window. Try Desktop.")
}

fn show(
    window: Window,
    app: String,
    begun: Option<Instant>,
    rate: i32,
    allowed: bool,
) -> Result<()> {
    // The screen stays on for as long as this thread, which films.
    desktop::stay_awake();
    let place = Place::take(&window, allowed)?;
    let session = SESSION.get_or_init(|| Session {
        app,
        place: Mutex::new(place),
        hands: allowed.then(Hands::default),
        pressed: Mutex::default(),
        touched: Mutex::default(),
        begun,
        known: Mutex::new([window.id].into()),
        front: Mutex::new(Front::Other),
        company: Mutex::default(),
        parts: Mutex::default(),
        held: Mutex::default(),
    });
    let Err(error) = session.film(window.handle(), rate);
    // It also puts the window back.
    fail(&error)
}

/// Nothing went wrong, so the viewer doesn't try again.
fn over() -> ! {
    record(END, &[]);
    exit(0)
}

/// How many pixels make a point on the screen of this window.
fn pixels(window: HWND) -> f64 {
    // SAFETY: It only asks.
    let dots = unsafe { GetDpiForWindow(window) };
    f64::from(dots.max(96)) / 96.
}

/// A window, and how it was before.
struct Place {
    window: u32,
    before: WINDOWPLACEMENT,
    /// Where it was. One that sits at a side of the screen has another place without that.
    area: RECT,
    /// The size that the viewer wants, in points.
    wanted: Option<(f64, f64)>,
    /// Where it went for that.
    now: Option<RECT>,
    /// It has yet to do that.
    going: bool,
    /// The size that it took then, with the edge that nobody sees.
    took: (i32, i32),
    /// When it last moved or changed its size, or was told to.
    changed: Instant,
    /// When it last got its own size back.
    kept: Option<Instant>,
    /// It has yet to go there, as soon as it doesn't fill the screen anymore.
    due: bool,
    /// When it was last told not to.
    shrunk: Option<Instant>,
    /// The viewer may change it.
    ours: bool,
}

fn placement(window: HWND) -> Result<WINDOWPLACEMENT> {
    let mut place = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: It only writes there.
    unsafe { GetWindowPlacement(window, &mut place) }.context(GONE)?;
    Ok(place)
}

/// Where a window is, with the edge that nobody sees.
fn whole(window: HWND) -> Result<RECT> {
    let mut all = RECT::default();
    // SAFETY: It only writes there.
    unsafe { GetWindowRect(window, &mut all) }.context(GONE)?;
    Ok(all)
}

/// Its screen, and the part of that for windows.
fn screen(window: HWND) -> (RECT, RECT) {
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: These only ask.
    unsafe {
        let of = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(of, &mut screen);
    }
    (screen.rcMonitor, screen.rcWork)
}

/// How Windows draws the edge of a window.
fn edge(window: HWND, what: DWMWINDOWATTRIBUTE, value: u32) {
    let (from, size) = ((&raw const value).cast(), size_of::<u32>() as u32);
    // SAFETY: It only reads that much. Windows 10 doesn't know these.
    let _ = unsafe { DwmSetWindowAttribute(window, what, from, size) };
}

fn within(place: POINT, area: &RECT) -> bool {
    (area.left..area.right).contains(&place.x) && (area.top..area.bottom).contains(&place.y)
}

/// How far something has to move until all of it is in this place, or at least its beginning.
fn inside(what: &RECT, room: &RECT) -> (i32, i32) {
    let way = |(start, end): (i32, i32), (first, last): (i32, i32)| {
        start.min(last - (end - start)).max(first) - start
    };
    (
        way((what.left, what.right), (room.left, room.right)),
        way((what.top, what.bottom), (room.top, room.bottom)),
    )
}

fn moved(area: &RECT, (across, down): (i32, i32)) -> RECT {
    RECT {
        left: area.left + across,
        top: area.top + down,
        right: area.right + across,
        bottom: area.bottom + down,
    }
}

/// Finds a place in the picture for everything on it. A menu stays next to the one that it
/// opened from. Dialogs are in their places already.
fn spread(parts: &mut [Part], room: &RECT) {
    let mut last = (0, 0);
    for part in parts.iter_mut().rev() {
        if part.dialog {
            last = (0, 0);
            continue;
        }
        let (across, down) = inside(&moved(&part.place, last), room);
        last = (last.0 + across, last.1 + down);
        part.way = last;
    }
}

/// Ends that somebody moves it or changes its size with the mouse.
fn leave_it(window: HWND) {
    // SAFETY: It only leaves a message.
    let _ = unsafe { PostMessageW(Some(window), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
}

fn shift(window: HWND, (across, down): (i32, i32)) {
    if (across, down) == (0, 0) {
        return;
    }
    let mut all = RECT::default();
    let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    // SAFETY: It asks, and tells the window something without waiting for it.
    unsafe {
        if GetWindowRect(window, &mut all).is_ok() {
            let (x, y) = (all.left + across, all.top + down);
            let _ = SetWindowPos(window, None, x, y, 0, 0, how);
        }
    }
}

/// The largest size with the proportions of this one that there is room for.
fn fit((w, h): (f64, f64), room: (i32, i32)) -> (i32, i32) {
    let scale = (f64::from(room.0) / w).min(f64::from(room.1) / h).min(1.);
    ((w * scale).round() as i32, (h * scale).round() as i32)
}

impl Place {
    fn take(window: &Window, ours: bool) -> Result<Self> {
        let of = window.handle();
        let before = placement(of)?;
        let place = Self {
            window: window.id,
            before,
            area: whole(of)?,
            wanted: None,
            now: None,
            going: false,
            took: (0, 0),
            changed: Instant::now(),
            kept: None,
            due: false,
            shrunk: None,
            ours,
        };
        place.wake();
        if ours {
            // The viewer's desktop draws its own edges.
            edge(
                of,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                DWMWCP_DONOTROUND.0 as u32,
            );
            edge(of, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        }
        let begin = Instant::now();
        // SAFETY: It only asks.
        while unsafe { IsIconic(of) }.as_bool() && begin.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(10));
        }
        Ok(place)
    }

    fn handle(&self) -> HWND {
        handle(self.window)
    }

    /// Nobody can see a minimized one.
    fn wake(&self) {
        // SAFETY: These only ask Windows to do something later.
        unsafe {
            if IsIconic(self.handle()).as_bool() {
                let _ = ShowWindowAsync(self.handle(), SW_SHOWNOACTIVATE);
            }
        }
    }

    /// Gives the window the size that the viewer wants, or one with the same proportions.
    fn arrange(&mut self) -> Result<()> {
        let Some(wanted) = self.wanted.filter(|_| self.ours) else {
            return Ok(());
        };
        let window = self.handle();
        let (all, seen) = (whole(window)?, frame(window).context(GONE)?);
        let (screen, room) = screen(window);
        // SAFETY: It only asks.
        let zoomed = unsafe { IsZoomed(window) }.as_bool();
        self.due = zoomed || seen == screen;
        if self.due {
            // An app that insists on it can have it.
            if zoomed && self.shrunk.is_none_or(|last| last.elapsed() > INSISTS) {
                self.shrunk = Some(Instant::now());
                // SAFETY: It tells the window something without waiting for it.
                let _ = unsafe { ShowWindowAsync(window, SW_SHOWNOACTIVATE) };
            }
            return Ok(());
        }
        let mut wanted = {
            let scale = pixels(window);
            fit((wanted.0 * scale, wanted.1 * scale), size(&room))
        };
        if !windows::resizable(window) {
            wanted = size(&seen);
        }
        self.put(window, &all, &seen, wanted)
    }

    /// It goes to the lower right corner, where menus have to open inside of it.
    fn put(&mut self, window: HWND, all: &RECT, seen: &RECT, (w, h): (i32, i32)) -> Result<()> {
        let (_, room) = screen(window);
        // Around what people see, there is more that they don't.
        let place = RECT {
            left: room.right - w - (seen.left - all.left),
            top: room.bottom - h - (seen.top - all.top),
            right: room.right + (all.right - seen.right),
            bottom: room.bottom + (all.bottom - seen.bottom),
        };
        // It doesn't want to be there.
        if self.now == Some(place) {
            return Ok(());
        }
        let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let (across, down) = size(&place);
        // SAFETY: It tells the window something without waiting for it.
        unsafe { SetWindowPos(window, None, place.left, place.top, across, down, how) }?;
        self.now = Some(place);
        self.changed = Instant::now();
        (self.going, self.took) = (*all != place, (across, down));
        Ok(())
    }

    /// How large it is is up to the viewer's desktop, unless it fills the whole screen with a
    /// film. Some windows don't become as small as they should, and the mouse can't get to
    /// what is outside of the screen. Says whether to look again once this is over.
    fn settle(&mut self) -> bool {
        let window = self.handle();
        let (Ok(all), Some(seen)) = (whole(window), frame(window)) else {
            return false;
        };
        self.changed = Instant::now();
        let (screen, room) = screen(window);
        let outside = seen.right > room.right || seen.bottom > room.bottom;
        // SAFETY: It only asks.
        if self.due || unsafe { IsZoomed(window) }.as_bool() {
            let _ = self.arrange();
        } else if self.now.is_some() && outside && seen != screen {
            let _ = self.put(window, &all, &seen, size(&seen));
        }
        self.now.is_some() && (self.going || size(&all) != self.took)
    }

    /// A double click at the upper edge changes the size as well, and so do buttons of some
    /// apps. Then it gets its own back. What it makes of that is up to the app.
    fn keep(&mut self, touched: Option<Instant>) {
        let window = self.handle();
        let (Ok(all), Some(seen)) = (whole(window), frame(window)) else {
            return;
        };
        // SAFETY: These only ask.
        let away = unsafe { IsIconic(window).as_bool() || IsZoomed(window).as_bool() };
        let full = self.due || seen == screen(window).0;
        if away || full || self.changed.elapsed() < CHANGING {
            return;
        }
        // If it changes again so soon, and nobody pressed anything, then the app insists on that.
        let insists =
            |last: Instant| last.elapsed() < INSISTS && touched.is_none_or(|at| at < last);
        if self.going || self.kept.is_some_and(insists) {
            (self.going, self.took) = (false, size(&all));
        } else if size(&all) != self.took {
            self.kept = Some(Instant::now());
            self.now = None;
            let _ = self.arrange();
        }
    }

    /// Everything is as before, unless somebody moved the window since.
    fn leave(&self) {
        let window = self.handle();
        if !self.ours {
            return;
        }
        edge(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DEFAULT.0 as u32,
        );
        edge(window, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT);
        let there =
            |now: RECT| whole(window).is_ok_and(|all| (now.left, now.top) == (all.left, all.top));
        if !self.now.is_some_and(there) {
            return;
        }
        // SAFETY: These ask, and tell the window something without waiting for it.
        unsafe {
            let mut before = self.before;
            if before.showCmd == SW_SHOWNORMAL.0 as u32 {
                let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                let ((w, h), RECT { left, top, .. }) = (size(&self.area), self.area);
                let _ = SetWindowPos(window, None, left, top, w, h, how);
                return;
            }
            before.flags |= WPF_ASYNCWINDOWPLACEMENT;
            // Some apps only hide what somebody closes. That isn't ours to show.
            if !IsWindowVisible(window).as_bool() {
                before.showCmd = SW_HIDE.0 as u32;
            }
            let _ = SetWindowPlacement(window, &before);
        }
    }
}

impl Session {
    fn place(&self) -> MutexGuard<'_, Place> {
        self.place.lock().unwrap()
    }
    fn window(&self) -> HWND {
        self.place().handle()
    }

    /// Shows the window to the viewer, until the end.
    fn film(&'static self, window: HWND, rate: i32) -> Result<Infallible> {
        let mut camera = Camera::new(Subject::Window(window))?;
        let (w, h) = frame(window).as_ref().map(size).context(GONE)?;
        let scale = pixels(window);
        let points = |pixels: i32| (f64::from(pixels) / scale).round() as i32;
        let events = windows::events();
        let points = Size(points(w), points(h));
        greet(rate::possible(w, h), points, 0, self.hands.is_some());
        video::start(rate, |error| fail(&error));
        thread::spawn(|| self.follow(events));
        loop {
            camera.film()?;
            let Some(next) = self.next() else {
                over();
            };
            self.name();
            output::geometry_changed();
            camera = Camera::new(Subject::Window(next))?;
        }
    }

    /// Everything that Windows says about its windows, until the end.
    fn follow(&'static self, events: Receiver<Event>) {
        self.point();
        self.name();
        // SAFETY: It only asks.
        self.turn(number(unsafe { GetForegroundWindow() }));
        for Event { kind, window, part } in events {
            if part == OBJID_CURSOR.0 {
                if kind == EVENT_OBJECT_NAMECHANGE {
                    self.point();
                }
                continue;
            }
            if part != OBJID_WINDOW.0 {
                continue;
            }
            let ours = number(self.window()) == window;
            match kind {
                EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => {
                    if ours {
                        capture::stop();
                    } else if self.company.lock().unwrap().remove(&window) {
                        self.look();
                    }
                }
                EVENT_SYSTEM_MINIMIZESTART if ours => self.place().wake(),
                // Its place is up to the viewer's desktop.
                EVENT_SYSTEM_MOVESIZESTART if ours => leave_it(handle(window)),
                EVENT_OBJECT_LOCATIONCHANGE if ours => {
                    if self.place().settle() {
                        thread::spawn(|| {
                            thread::sleep(CHANGING);
                            let touched = *self.touched.lock().unwrap();
                            self.place().keep(touched);
                        });
                    }
                    self.company().for_each(|window| self.gather(window));
                    self.look();
                }
                EVENT_OBJECT_LOCATIONCHANGE => {
                    if self.company.lock().unwrap().contains(&window) {
                        self.look();
                    }
                }
                EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED if !ours => self.opened(window),
                EVENT_OBJECT_NAMECHANGE if ours => self.name(),
                EVENT_SYSTEM_FOREGROUND => self.turn(window),
                _ => {}
            }
        }
    }

    /// Something else came to the front, or ours did.
    fn turn(&self, window: u32) {
        let mut front = self.front.lock().unwrap();
        *front = if self.ours(handle(window)) {
            Front::Ours
        } else if *front == Front::Ours {
            Front::Next(window)
        } else {
            Front::Other
        };
        drop(front);
        self.look();
    }

    /// Whether this is the window, or a menu or a dialog of it.
    fn ours(&self, window: HWND) -> bool {
        let window = windows::root(window);
        windows::belongs(window, self.window())
            || self.company.lock().unwrap().contains(&number(window))
    }

    /// Whether the viewer sees this in a mirror of its own, with everything that belongs to it.
    fn elsewhere(&self, window: HWND) -> bool {
        let main = self.window();
        let known = self.known.lock().unwrap();
        let mut others = known.iter().map(|id| handle(*id)).filter(|id| *id != main);
        others.any(|other| windows::belongs(window, other))
    }

    /// The menus and dialogs of the window.
    fn company(&self) -> impl Iterator<Item = HWND> {
        let main = self.window();
        let all = windows::everything().into_iter();
        all.filter(move |window| *window != main && self.ours(*window))
    }

    /// Sees what else is in the picture, and where.
    fn look(&self) {
        let Some(room) = frame(self.window()) else {
            return;
        };
        let (apart, here): (Vec<_>, Vec<_>) =
            (self.company()).partition(|window| self.elsewhere(*window));
        let mut parts: Vec<_> = (here.into_iter())
            .filter_map(|window| {
                let place = frame(window).filter(|place| size(place).0.min(size(place).1) > 1)?;
                Some(Part {
                    window: number(window),
                    dialog: windows::dialog(window),
                    place,
                    way: (0, 0),
                })
            })
            .collect();
        spread(&mut parts, &room);
        // Windows leaves out what is outside of the window, and nothing else. If that isn't what
        // the viewer should see, everything goes on top of it.
        let extra = !capture::COMPANY.load(Ordering::Relaxed)
            || !apart.is_empty()
            || parts.iter().any(|part| part.way != (0, 0));
        // It can't tell the menus of two windows of the same program apart, so only those of
        // the one in front are in its picture. Dialogs stay.
        let front = *self.front.lock().unwrap() == Front::Ours;
        capture::keep_company(!extra && (front || parts.iter().any(|part| part.dialog)));
        let pieces = parts.iter().rev().filter(|_| extra).map(|part| Piece {
            window: part.window,
            at: (
                part.place.left + part.way.0 - room.left,
                part.place.top + part.way.1 - room.top,
            ),
        });
        capture::put(pieces.collect());
        *self.parts.lock().unwrap() = parts;
    }

    /// What the viewer sees at this place, and how far that is from where it is.
    fn seen(&self, at: POINT) -> (HWND, (i32, i32)) {
        let parts = self.parts.lock().unwrap();
        let mut parts = parts.iter();
        let part = parts.find(|part| within(at, &moved(&part.place, part.way)));
        part.map_or((self.window(), (0, 0)), |part| {
            (handle(part.window), part.way)
        })
    }

    /// Nobody could get to what is outside of the picture. A dialog that is too large for it
    /// gets a mirror of its own.
    fn gather(&self, window: HWND) {
        let (Some(what), Some(room)) = (frame(window), frame(self.window())) else {
            return;
        };
        if self.hands.is_none() || !windows::dialog(window) {
            return;
        }
        let ((w, h), (width, height)) = (size(&what), size(&room));
        if w <= width && h <= height {
            shift(window, inside(&what, &room));
        } else if let Some(new) = Window::of(window) {
            self.add(&new, "float");
        }
    }

    /// What the pointer looks like here.
    fn point(&self) {
        let window = self.window();
        if let Some(screen) = frame(window).as_ref().map(size) {
            let points = |size: i32| (f64::from(size) / pixels(window)).round() as i32;
            pointer::tell(screen, (points(screen.0), points(screen.1)));
        }
    }

    /// What the window is called now.
    fn name(&self) {
        if let Some(window) = Window::of(self.window()) {
            record(TITLE, clean(window.title_or_class()).as_bytes());
        }
    }

    /// A menu or a dialog is in the picture of ours. Another window of the app gets its own
    /// mirror, if the viewer opened it.
    fn opened(&'static self, window: u32) {
        let new = handle(window);
        if windows::root(new) != new {
            return;
        }
        if !windows::free(new) {
            let front = *self.front.lock().unwrap();
            if front == Front::Ours || front == Front::Next(window) {
                self.join(window);
            }
            return;
        }
        let touched = *self.touched.lock().unwrap();
        if self.hands.is_none() || touched.is_none_or(|at| at.elapsed() > FOLLOWS) {
            return;
        }
        // Many appear before they have a size or a title.
        thread::spawn(move || {
            for _ in 0..20 {
                if let Some(new) = windows::choice(handle(window)) {
                    if Apps::installed().owner(&new).as_ref() == Some(&self.app) {
                        self.add(&new, "tile");
                    }
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
    }

    fn join(&self, window: u32) {
        let new = handle(window);
        let pid = |of: HWND| Window::of(of).map(|window| window.pid);
        if pid(new) == pid(self.window()) {
            self.company.lock().unwrap().insert(window);
            *self.front.lock().unwrap() = Front::Ours;
        }
        // Another program may have opened it.
        if self.ours(new) {
            self.gather(new);
        }
        self.look();
    }

    fn add(&self, new: &Window, how: &str) {
        if !self.known.lock().unwrap().insert(new.id) {
            return;
        }
        let apps = Apps::installed();
        let short = |text: String| text.chars().take(160).collect::<String>();
        let name = short(apps.name(&self.app, new));
        let title = short(clean(new.title_or_class()));
        let row = format!("{}\t{}\t{how}\t{name}\t{title}", new.id, new.pid);
        record(CHILD_WINDOW, row.as_bytes());
    }

    /// Some apps begin with a window that only says that they do.
    fn next(&self) -> Option<HWND> {
        self.begun.filter(|begun| begun.elapsed() < OPENING)?;
        let apps = Apps::installed();
        let begin = Instant::now();
        while begin.elapsed() < NEXT {
            let mut all = windows::all().ok()?.into_iter();
            let own = |w: &Window| w.worthwhile() && apps.owner(w).as_ref() == Some(&self.app);
            if let Some(next) = all.find(own) {
                let mut place = self.place();
                let wanted = place.wanted;
                *place = Place::take(&next, place.ours).ok()?;
                place.wanted = wanted;
                let _ = place.arrange();
                self.known.lock().unwrap().insert(next.id);
                return Some(next.handle());
            }
            thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Whether keys get to the window, or to one that belongs to it.
    fn focused(&self) -> bool {
        // SAFETY: It only asks.
        self.ours(unsafe { GetForegroundWindow() })
    }

    /// Makes sure that they do, and don't go to whatever somebody uses here.
    fn focus(&self) -> bool {
        self.focused() || self.bring(self.window(), || self.focused())
    }

    /// Brings one of our windows to the front. Whoever asks says how it is when that is done.
    fn bring(&self, window: HWND, done: impl Fn() -> bool) -> bool {
        hands::touch();
        // SAFETY: Windows may refuse this, and nothing else happens.
        unsafe {
            // A question that the app asks has to be answered first.
            let _ = SetForegroundWindow(GetLastActivePopup(window));
        }
        let begin = Instant::now();
        while !done() {
            if begin.elapsed() > FOCUSING {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        }
        // The first time, Windows may not say so itself.
        *self.front.lock().unwrap() = Front::Ours;
        true
    }

    /// Makes sure that a press gets to what the viewer sees at this place.
    fn reach(&self, place: POINT) -> bool {
        // A dialog is above its window in the picture, but not always on the desktop.
        let (seen, way) = self.seen(place);
        let there = || {
            windows::at(POINT {
                x: place.x - way.0,
                y: place.y - way.1,
            })
        };
        let done = || self.focused() && there() == seen;
        let ours = |window| self.ours(window) && !self.elsewhere(window);
        // Something else may be in front of all that. The viewer doesn't see it.
        done() || self.bring(seen, done) || self.focused() && ours(there())
    }

    /// The app may ask about unsaved work first.
    fn close(&self) -> bool {
        // SAFETY: It only asks, and leaves a message.
        unsafe {
            let front = GetForegroundWindow();
            let front = if self.ours(front) {
                front
            } else {
                GetLastActivePopup(self.window())
            };
            PostMessageW(Some(front), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok()
        }
    }

    /// What the viewer did can't get to the window.
    fn blocked(&self) -> bool {
        record(BLOCKED, &[2]);
        thread::spawn(|| {
            thread::sleep(WARNING);
            record(BLOCKED, &[0]);
        });
        false
    }

    /// Whether the window takes its shortcuts with Shift.
    fn terminal(&self) -> bool {
        Window::of(self.window()).is_some_and(|window| window.terminal())
    }
}

fn control() -> Option<(&'static Session, &'static Hands)> {
    let session = SESSION.get()?;
    Some((session, session.hands.as_ref()?))
}

/// Does what the viewer did, if that gets to the right window.
pub fn post(kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> bool {
    let Some((session, hands)) = control() else {
        return false;
    };
    let terminal = || session.terminal();
    if matches!(kind, b'K' | b'B') {
        *session.touched.lock().unwrap() = Some(Instant::now());
    }
    if kind == b'K' && keys::modifier(a) == Some(COMMAND) {
        return true;
    }
    // What was pressed comes up again, even if the window is gone by now.
    if (kind, b) == (b'K', 0) {
        let key = session.pressed.lock().unwrap().up(a);
        return key.is_none_or(|key| hands.post(None, kind, key, 0, 0, modifiers));
    }
    let Some(area) = frame(session.window()) else {
        *session.held.lock().unwrap() = None;
        return (kind, b) == (b'B', 0) && hands.post(None, kind, a, 0, c, modifiers);
    };
    if kind != b'K' {
        if kind == b'M' {
            hands.keep_place(a, b);
        }
        let at = hands.place(&area);
        let there = match kind {
            // Nobody else's pointer moves just because this one does.
            b'M' if !session.focused() => return true,
            b'W' if matches!(Phase::try_from(c), Ok(Phase::Ended | Phase::Rests)) => return true,
            b'W' => session.reach(at),
            // What was pressed always comes up again.
            b'B' if b != 0 => session.reach(at),
            _ => true,
        };
        if !there {
            return session.blocked();
        }
        let mut held = session.held.lock().unwrap();
        let (across, down) = held.unwrap_or_else(|| session.seen(at).1);
        if kind == b'B' {
            *held = (b != 0).then_some((across, down));
        }
        let area = moved(&area, (-across, -down));
        let modifiers = keys::shortcut(kind, a, modifiers, terminal);
        return hands.post(Some(&area), kind, a, b, c, modifiers);
    }
    if keys::closes(a, modifiers) {
        // Not another one while it is held.
        return c != 0 || session.close();
    }
    clipboard::keyed();
    if !session.focus() {
        return session.blocked();
    }
    let (key, modifiers) = session.pressed.lock().unwrap().down(a, modifiers, terminal);
    hands.post(None, kind, key, b, c, modifiers)
}

pub fn text(text: &str) -> bool {
    control().is_some_and(|(session, hands)| session.focus() && hands.text(text))
}

pub fn focused() -> bool {
    control().is_some_and(|(session, _)| session.focused())
}

/// Whether the window is in front, after a try to get it there.
pub fn focus() -> bool {
    control().is_some_and(|(session, _)| session.focus())
}

/// What is held with the key that pastes.
pub fn paste() -> i32 {
    let terminal = || control().is_some_and(|(session, _)| session.terminal());
    keys::shortcut(b'K', PASTE, COMMAND, terminal)
}

/// A dialog goes with its mirror.
pub fn close() {
    if let Some((session, _)) = control()
        && !windows::free(session.window())
    {
        session.close();
    }
}

/// Windows draws the window once more, even if nothing changed.
pub fn redraw() {
    if let Some(session) = SESSION.get() {
        let place = session.place();
        if place.ours {
            for color in [DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE] {
                edge(place.handle(), DWMWA_BORDER_COLOR, color);
            }
        }
    }
}

pub fn resize(Size(w, h): Size, scale: Scale) {
    let Some(session) = SESSION.get() else {
        return;
    };
    let mut place = session.place();
    let points = |pixels: i32| f64::from(pixels) / scale.pixels();
    place.wanted = Some((points(w), points(h)));
    if let Err(error) = place.arrange() {
        eprintln!("Could not resize: {error}");
    }
}

/// The end of the session, whatever the reason.
pub fn end() {
    if let Some(session) = SESSION.get() {
        session.place().leave();
    }
}

#[test]
fn everything_moves_into_the_picture() {
    let area = |left, top, w, h| RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    let room = area(100, 50, 800, 600);
    let way = |what| inside(&what, &room);
    assert_eq!(way(area(300, 200, 400, 300)), (0, 0));
    assert_eq!(way(area(700, 0, 400, 300)), (-200, 50));
    assert_eq!(way(area(-500, 900, 800, 600)), (600, -850));
    // There isn't room for all of these.
    assert_eq!(way(area(-50, 700, 900, 100)), (150, -150));
    assert_eq!(way(area(500, 100, 900, 700)), (-400, -50));
    assert!(within(POINT { x: 100, y: 50 }, &room));
    assert!(!within(POINT { x: 900, y: 50 }, &room));

    let part = |dialog, place| Part {
        window: 1,
        dialog,
        place,
        way: (0, 0),
    };
    // From front to back: a hint in the dialog, a menu with one more next to it.
    let mut parts = [
        part(false, area(300, 300, 50, 20)),
        part(true, area(200, 200, 400, 300)),
        part(false, area(440, 150, 250, 200)),
        part(false, area(0, 100, 450, 300)),
    ];
    spread(&mut parts, &room);
    let ways = parts.map(|part| part.way);
    assert_eq!(ways, [(0, 0), (0, 0), (100, 0), (100, 0)]);
    parts[2].place = area(440, 150, 400, 200);
    spread(&mut parts, &room);
    assert_eq!(parts[2].way, (60, 0));
}

#[test]
fn a_window_has_the_proportions_of_the_viewers() {
    assert_eq!(fit((800., 600.), (1920, 1032)), (800, 600));
    assert_eq!(fit((3000., 2000.), (1920, 1032)), (1548, 1032));
    assert_eq!(fit((1000., 4000.), (1920, 1000)), (250, 1000));
}
