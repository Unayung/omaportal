//! The windows on the desktop, and what Windows tells about them.
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            WindowsAndMessaging::{
                DispatchMessageW, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE,
                EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_UNCLOAKED,
                EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZESTART,
                EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
                GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowTextW,
                GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MSG, PostMessageW,
                WINDOW_EX_STYLE, WINDOW_STYLE, WINDOWPLACEMENT, WINEVENT_OUTOFCONTEXT, WM_CLOSE,
                WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
                WS_THICKFRAME, WindowFromPoint,
            },
        },
    },
    core::BOOL,
};
use anyhow::Result;
use std::{
    ffi::c_void,
    sync::{
        OnceLock,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// Its handle. After it closed, another one may get that some day.
    pub id: u32,
    pub pid: i32,
    pub class: String,
    pub title: String,
    /// In pixels.
    pub size: (i32, i32),
}

/// Only the lower half of a handle means anything.
pub fn handle(id: u32) -> HWND {
    HWND(id as i32 as isize as *mut c_void)
}
pub fn number(window: HWND) -> u32 {
    window.0 as usize as u32
}

/// What a function writes that takes a buffer for text.
fn text(write: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buffer = [0; 512];
    let len = write(&mut buffer).max(0) as usize;
    String::from_utf16_lossy(&buffer[..len.min(buffer.len())])
}

/// What people see of a window. Windows itself also counts an edge that nobody sees, where
/// the mouse can take hold of it.
pub fn frame(window: HWND) -> Option<RECT> {
    let mut frame = RECT::default();
    let (into, size) = ((&raw mut frame).cast(), size_of::<RECT>() as u32);
    // SAFETY: There is room for this much.
    let known = unsafe { DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, into, size) };
    known.is_ok().then_some(frame)
}
pub fn size(of: &RECT) -> (i32, i32) {
    (of.right - of.left, of.bottom - of.top)
}

/// Some windows are there but not shown, such as those of apps that rest.
fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let (into, size) = ((&raw mut cloaked).cast(), size_of::<u32>() as u32);
    // SAFETY: There is room for this much.
    let known = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, into, size) };
    known.is_ok() && cloaked != 0
}

/// What the desktop is made of.
const DESKTOP: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];
const TERMINALS: [&str; 3] = [
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "ConsoleWindowClass",
    "mintty",
];

impl Window {
    /// None if there is no such window.
    pub fn of(window: HWND) -> Option<Self> {
        // SAFETY: All of these only ask, and take any number for a window.
        unsafe {
            if !IsWindow(Some(window)).as_bool() {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let size = if IsIconic(window).as_bool() {
                let mut place = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                GetWindowPlacement(window, &mut place).ok()?;
                size(&place.rcNormalPosition)
            } else {
                size(&frame(window)?)
            };
            Some(Self {
                id: number(window),
                pid: pid as i32,
                class: text(|buffer| GetClassNameW(window, buffer)),
                title: text(|buffer| GetWindowTextW(window, buffer)),
                size,
            })
        }
    }

    pub fn handle(&self) -> HWND {
        handle(self.id)
    }

    /// The app may ask about unsaved work first.
    pub fn close(&self) -> Result<()> {
        // SAFETY: It only leaves a message.
        unsafe { PostMessageW(Some(self.handle()), WM_CLOSE, WPARAM(0), LPARAM(0)) }?;
        Ok(())
    }

    /// What is too small is a helper that nobody wants to see.
    pub fn worthwhile(&self) -> bool {
        self.size.0 >= 100 && self.size.1 >= 60 && !DESKTOP.contains(&&*self.class)
    }

    pub fn terminal(&self) -> bool {
        TERMINALS.contains(&&*self.class)
    }

    /// Some windows have no title.
    pub fn title_or_class(&self) -> &str {
        if self.title.trim().is_empty() {
            &self.class
        } else {
            &self.title
        }
    }
}

fn styles(window: HWND) -> (WINDOW_STYLE, WINDOW_EX_STYLE) {
    // SAFETY: They only ask.
    unsafe {
        (
            WINDOW_STYLE(GetWindowLongPtrW(window, GWL_STYLE) as u32),
            WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32),
        )
    }
}

fn shown(window: HWND) -> bool {
    // SAFETY: It only asks.
    unsafe { IsWindowVisible(window) }.as_bool() && !cloaked(window)
}

/// Whether this has a place in the taskbar, or would have one.
fn listed(window: HWND) -> bool {
    let (_, style) = styles(window);
    let free = owner(window).is_none() && !style.contains(WS_EX_NOACTIVATE);
    shown(window)
        && root(window) == window
        && !style.contains(WS_EX_TOOLWINDOW)
        && (style.contains(WS_EX_APPWINDOW) || free)
}

/// Whether people take it for a window of its own, and not for a part of another one.
pub fn free(window: HWND) -> bool {
    owner(window).is_none() && titled(window)
}

fn titled(window: HWND) -> bool {
    styles(window).0.contains(WS_CAPTION)
}

/// Whether people can change its size.
pub fn resizable(window: HWND) -> bool {
    styles(window).0.contains(WS_THICKFRAME)
}

/// Whether it wants an answer or has tools. A menu or a hint goes by itself.
pub fn dialog(window: HWND) -> bool {
    let passing = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let large = || Window::of(window).is_some_and(|window| window.worthwhile());
    (titled(window) || (styles(window).1 & passing).0 == 0) && large()
}

/// Everything on the desktop that a press can get to, from front to back.
pub fn everything() -> Vec<HWND> {
    let through = |window: &HWND| styles(*window).1.contains(WS_EX_TRANSPARENT);
    let mut all = there().unwrap_or_default();
    all.retain(|window| shown(*window) && !through(window));
    all
}

/// Those that people can choose from. The one in front comes first.
pub fn all() -> Result<Vec<Window>> {
    let shown = there()?.into_iter().filter(|window| listed(*window));
    Ok(shown.filter_map(Window::of).collect())
}

fn there() -> Result<Vec<HWND>> {
    unsafe extern "system" fn note(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: It is the list below.
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    // SAFETY: The list outlives the call.
    unsafe { EnumWindows(Some(note), LPARAM(&raw mut all as isize)) }?;
    Ok(all)
}

pub fn choice(window: HWND) -> Option<Window> {
    let window = Some(window).filter(|window| listed(*window))?;
    Window::of(window).filter(Window::worthwhile)
}

/// The window on the desktop that this is a part of, or the window itself.
pub fn root(window: HWND) -> HWND {
    // SAFETY: It only asks.
    unsafe { GetAncestor(window, GA_ROOT) }
}

/// The one that a dialog or a menu belongs to.
pub fn owner(window: HWND) -> Option<HWND> {
    // SAFETY: It only asks.
    let owner = unsafe { GetWindow(window, GW_OWNER) }.ok()?;
    Some(owner).filter(|owner| !owner.0.is_null())
}

/// Whether the first one belongs to the other, even through more of them.
pub fn belongs(window: HWND, to: HWND) -> bool {
    let mut chain = std::iter::successors(Some(window), |window| owner(*window));
    chain.any(|window| window == to)
}

/// What a press at this place gets to, whatever people see.
pub fn at(place: POINT) -> HWND {
    // SAFETY: It only asks.
    root(unsafe { WindowFromPoint(place) })
}

/// Something happened to a window, or to a part of it.
pub struct Event {
    pub kind: u32,
    pub window: u32,
    /// Zero for the window itself.
    pub part: i32,
}

/// Everything that concerns the windows of this desktop. There is only one listener.
pub fn events() -> Receiver<Event> {
    static HEARD: OnceLock<Sender<Event>> = OnceLock::new();
    unsafe extern "system" fn hear(
        _: HWINEVENTHOOK,
        kind: u32,
        window: HWND,
        part: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if let Some(tell) = HEARD.get() {
            let window = number(window);
            let _ = tell.send(Event { kind, window, part });
        }
    }
    let (tell, events) = mpsc::channel();
    let _ = HEARD.set(tell);
    thread::spawn(|| {
        for (first, last) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZESTART),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART),
            // One that is shown comes between these.
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            // SAFETY: The function stays, and the messages below bring the events.
            unsafe { SetWinEventHook(first, last, None, Some(hear), 0, 0, WINEVENT_OUTOFCONTEXT) };
        }
        let mut message = MSG::default();
        // SAFETY: Nothing else belongs to this thread.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
    });
    events
}
