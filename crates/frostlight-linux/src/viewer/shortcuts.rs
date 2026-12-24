// Shortcut sharing for app mirrors.
//
// Super is both the desktop's modifier and the Mac's Cmd. While Super alone is
// held over a mirror, the viewer inhibits the compositor's shortcuts and picks
// an owner for the next key. Super+C belongs to the app and goes to the Mac.
// Super+2 belongs to the desktop: the viewer steps aside, presses the key on a
// virtual keyboard and takes the shortcuts back. All of that happens on SDL's
// Wayland connection, which keeps the requests in order. The rest of the time
// the compositor is in charge, so media keys, hold-to-talk and longer
// shortcuts work as they do in any other window.
use super::{
    display::{Display, wayland},
    keys::mac_key,
};
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use crate::settings::{Settings, ShortcutOwner};
use sdl3_sys::everything::*;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_keyboard,
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry, wl_seat,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Keyboards,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as VirtualKeyboard,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Pointers,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as VirtualPointer,
};

// X11's Mod4, where every keymap has Super.
const SUPER: u32 = 64;
// A key the desktop doesn't use returns within a round trip. Key repeat starts
// later than this.
const RETURNED: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trigger {
    Key(u32),
    Code(u16),
    Button(u8),
    Wheel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bind {
    trigger: Trigger,
    held: i32,
    repeat: bool,
    // The compositor acts on it and still sends it to the window.
    passes: bool,
    input_method: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Mac,
    Linux,
    /// Offer it to the desktop. The Mac gets it if it comes back.
    Ask,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Forward,
    Consumed,
}

struct Lent {
    raw: u16,
    at: Instant,
    ask: bool,
    returned: bool,
    repeat: bool,
}

pub struct Shortcuts {
    owners: BTreeMap<(Trigger, i32), ShortcutOwner>,
    // Hyprland can list its shortcuts. Others only answer by using a key.
    binds: Option<Vec<Bind>>,
    scroll_delay: Duration,
    lent: Vec<Lent>,
}

// The Mac equivalents switch away from, hide or minimize the only window a
// mirror can show.
fn window_key(key: SDL_Keycode) -> bool {
    matches!(key, SDLK_TAB | SDLK_SPACE | SDLK_GRAVE | SDLK_H | SDLK_M)
}
fn app_key(key: SDL_Keycode) -> bool {
    (SDLK_A.0..=SDLK_Z.0).contains(&key.0)
        || matches!(
            key,
            SDLK_COMMA
                | SDLK_PERIOD
                | SDLK_SLASH
                | SDLK_SEMICOLON
                | SDLK_APOSTROPHE
                | SDLK_LEFTBRACKET
                | SDLK_RIGHTBRACKET
                | SDLK_BACKSLASH
                | SDLK_MINUS
                | SDLK_EQUALS
                | SDLK_BACKSPACE
                | SDLK_DELETE
        )
}
pub fn modifier(key: SDL_Keycode) -> Option<SDL_Keymod> {
    Some(match key {
        SDLK_LSHIFT => SDL_KMOD_LSHIFT,
        SDLK_RSHIFT => SDL_KMOD_RSHIFT,
        SDLK_LCTRL => SDL_KMOD_LCTRL,
        SDLK_RCTRL => SDL_KMOD_RCTRL,
        SDLK_LALT => SDL_KMOD_LALT,
        SDLK_RALT => SDL_KMOD_RALT,
        SDLK_LGUI => SDL_KMOD_LGUI,
        SDLK_RGUI => SDL_KMOD_RGUI,
        _ => return None,
    })
}

impl Shortcuts {
    pub fn new(settings: &Settings) -> Self {
        let mut owners = BTreeMap::new();
        for (text, owner) in &settings.shortcut_owners {
            match chord(text) {
                Some((_, held)) if *owner == ShortcutOwner::Mac && held & !SHIFT == 0 => {
                    eprintln!("{text:?} can't be given to the Mac without Super, Ctrl or Alt");
                }
                Some(chord) => {
                    owners.insert(chord, *owner);
                }
                None => eprintln!("Ignoring unknown shortcut {text:?}"),
            }
        }
        let mut shortcuts = Self {
            owners,
            binds: None,
            scroll_delay: Duration::ZERO,
            lent: vec![],
        };
        shortcuts.refresh();
        shortcuts
    }
    #[cfg(test)]
    pub fn listed(binds: serde_json::Value) -> Self {
        Self {
            owners: BTreeMap::new(),
            binds: Some(parse_binds(&binds)),
            scroll_delay: Duration::ZERO,
            lent: vec![],
        }
    }
    #[cfg(test)]
    pub fn give(&mut self, text: &str) {
        self.owners.insert(chord(text).unwrap(), ShortcutOwner::Mac);
    }
    /// Pick up shortcuts changed while another window had focus.
    pub fn refresh(&mut self) {
        self.binds = hyprland("j/binds").map(|list| parse_binds(&list));
        let delay = hyprland("j/getoption binds:scroll_event_delay");
        let delay = delay.and_then(|o| o["int"].as_u64()).unwrap_or(300);
        self.scroll_delay = Duration::from_millis(delay);
    }
    /// How long after a scroll event Hyprland ignores the next one, even if it
    /// left the first to a window.
    pub fn scroll_delay(&self) -> Duration {
        self.scroll_delay
    }
    pub fn reset(&mut self) {
        self.lent.clear();
    }
    /// Whether one with these modifiers was given to the Mac. Super alone needs
    /// no such wish.
    pub fn claims(&self, held: i32) -> bool {
        let mut owners = self.owners.iter();
        owners.any(|((_, with), owner)| *with == held && *owner == ShortcutOwner::Mac)
    }
    pub fn uses(&self, trigger: Trigger, held: i32) -> bool {
        self.bind(&[trigger], held).is_some()
    }
    fn bind(&self, triggers: &[Trigger], held: i32) -> Option<&Bind> {
        self.binds
            .iter()
            .flatten()
            .find(|b| b.held == held && triggers.contains(&b.trigger))
    }
    /// Whether it isn't for this window, whatever it would mean here.
    pub fn taken(&self, k: &SDL_KeyboardEvent, held: i32) -> bool {
        self.wish(k, held).is_some() || self.owner(k, held) == Owner::Linux
    }
    fn wish(&self, k: &SDL_KeyboardEvent, held: i32) -> Option<ShortcutOwner> {
        self.owners.get(&(Trigger::Key(k.key.0), held)).copied()
    }
    fn owner(&self, k: &SDL_KeyboardEvent, held: i32) -> Owner {
        match self.wish(k, held) {
            Some(ShortcutOwner::Mac) => return Owner::Mac,
            Some(ShortcutOwner::Linux) => return Owner::Linux,
            None => {}
        }
        let bind = self.bind(&[Trigger::Key(k.key.0), Trigger::Code(k.raw)], held);
        if held != COMMAND {
            // The compositor had first pick, unless another key is the Mac's, or
            // this one followed Super so closely that the shortcuts were still
            // inhibited.
            return match bind {
                Some(bind) if !bind.passes => Owner::Linux,
                None if self.binds.is_none() && self.claims(held) => Owner::Ask,
                _ => Owner::Mac,
            };
        }
        // Without its own input method switch there would be no way to start
        // typing Chinese, whatever letter it is on.
        if window_key(k.key) || bind.is_some_and(|b| b.input_method) {
            Owner::Linux
        } else if app_key(k.key) {
            Owner::Mac
        } else if self.binds.is_none() {
            Owner::Ask
        } else if bind.is_some() || mac_key(k.key).is_none() {
            Owner::Linux
        } else {
            Owner::Mac
        }
    }
    pub fn route(
        &mut self,
        k: &mut SDL_KeyboardEvent,
        held: i32,
        now: Instant,
        mut lend: impl FnMut(u16, i32) -> bool,
    ) -> Verdict {
        if let Some(i) = self.lent.iter().position(|l| l.raw == k.raw) {
            let lent = &mut self.lent[i];
            // Hyprland merges both keyboards and never returns a key.
            if k.down && self.binds.is_none() && now.duration_since(lent.at) < RETURNED {
                if !lent.ask || lent.returned {
                    return Verdict::Consumed;
                }
                // SDL reports it as a repeat of the physical key.
                lent.returned = true;
                k.repeat = false;
                return Verdict::Forward;
            }
            if k.down && k.repeat && !lent.repeat {
                return Verdict::Consumed;
            }
            let lent = self.lent.remove(i);
            if !k.down {
                return if lent.returned {
                    Verdict::Forward
                } else {
                    Verdict::Consumed
                };
            }
        } else if k.down && k.repeat {
            return Verdict::Forward;
        }
        let ours = held & COMMAND != 0 || self.claims(held);
        if !k.down || !ours || modifier(k.key).is_some() {
            return Verdict::Forward;
        }
        let owner = self.owner(k, held);
        if owner == Owner::Mac || (!lend(k.raw, held) && owner == Owner::Ask) {
            return Verdict::Forward;
        }
        let triggers = [Trigger::Key(k.key.0), Trigger::Code(k.raw)];
        self.lent.push(Lent {
            raw: k.raw,
            at: now,
            ask: owner == Owner::Ask,
            returned: false,
            repeat: self.binds.is_none() || self.bind(&triggers, held).is_some_and(|b| b.repeat),
        });
        Verdict::Consumed
    }
}

// Hyprland names keys as X does. SDL agrees on the rest.
fn key_named(name: &str) -> Option<Trigger> {
    let name = match name.to_ascii_lowercase().as_str() {
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "semicolon" => ";",
        "apostrophe" => "'",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        "prior" | "page_up" => "PageUp",
        "next" | "page_down" => "PageDown",
        "print" => "PrintScreen",
        _ => name,
    };
    let name = std::ffi::CString::new(name).ok()?;
    let key = unsafe { SDL_GetKeyFromName(name.as_ptr()) };
    (key != SDLK_UNKNOWN).then_some(Trigger::Key(key.0))
}
fn chord(text: &str) -> Option<(Trigger, i32)> {
    let mut held = 0;
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "cmd" | "command" => held |= COMMAND,
            "shift" => held |= SHIFT,
            "ctrl" | "control" => held |= CONTROL,
            "alt" | "option" => held |= OPTION,
            _ if key.is_none() => key = Some(key_named(part)?),
            _ => return None,
        }
    }
    Some((key?, held))
}

fn hyprland(request: &str) -> Option<serde_json::Value> {
    let socket = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?)
        .join("hypr")
        .join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?)
        .join(".socket.sock");
    let mut socket = UnixStream::connect(socket).ok()?;
    let patience = Some(Duration::from_millis(500));
    socket.set_read_timeout(patience).ok()?;
    socket.set_write_timeout(patience).ok()?;
    socket.write_all(request.as_bytes()).ok()?;
    let mut reply = vec![];
    socket.read_to_end(&mut reply).ok()?;
    serde_json::from_slice(&reply).ok()
}
fn parse_binds(list: &serde_json::Value) -> Vec<Bind> {
    let parse = |bind: &serde_json::Value| {
        let text = |field: &str| bind[field].as_str().unwrap_or_default();
        let flag = |field: &str| bind[field].as_bool().unwrap_or_default();
        if !text("submap").is_empty() && !flag("submap_universal") {
            return None;
        }
        let trigger = match (text("key"), bind["keycode"].as_u64()) {
            ("", Some(code)) => Trigger::Code(code.checked_sub(8)?.try_into().ok()?),
            ("mouse:272", _) => Trigger::Button(1),
            ("mouse:274", _) => Trigger::Button(2),
            ("mouse:273", _) => Trigger::Button(3),
            ("mouse_up" | "mouse_down", _) => Trigger::Wheel,
            (name, _) => key_named(name)?,
        };
        let mask = bind["modmask"].as_u64()?;
        let held = [(1, SHIFT), (4, CONTROL), (8, OPTION), (64, COMMAND)]
            .iter()
            .fold(
                0,
                |held, (bit, m)| if mask & bit != 0 { held | m } else { held },
            );
        let about = format!("{} {}", text("description"), text("arg")).to_ascii_lowercase();
        Some(Bind {
            trigger,
            held,
            repeat: flag("repeat"),
            passes: flag("non_consuming"),
            input_method: [
                "input language",
                "input method",
                "keyboard layout",
                "fcitx5-remote",
                "switchxkblayout",
            ]
            .iter()
            .any(|name| about.contains(name)),
        })
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse)
        .collect()
}

#[derive(Default)]
struct State {
    keyboard: bool,
    keymap: Option<(u32, OwnedFd, u32)>,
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
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = event
        {
            state.keyboard = c.contains(wl_seat::Capability::Keyboard);
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Keymap { format, fd, size } = event {
            state.keymap = Some((format.into(), fd, size));
        }
    }
}
delegate_noop!(State: Keyboards);
delegate_noop!(State: VirtualKeyboard);
delegate_noop!(State: Pointers);
delegate_noop!(State: VirtualPointer);

/// Presses keys and buttons for the desktop on SDL's own Wayland connection.
pub struct Desktop {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    seat: wl_seat::WlSeat,
    keyboards: Keyboards,
    // Created on first use. A keyboard can be connected later.
    keyboard: Option<VirtualKeyboard>,
    pointer: Option<VirtualPointer>,
    buttons: u8,
    // Hyprland matches shortcuts against the modifiers of every keyboard, so
    // the held Super key already counts. Others only look at this one.
    own_modifiers: bool,
}
impl Desktop {
    pub fn new(window: *mut SDL_Window) -> Option<Self> {
        let (connection, _) = wayland(window)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let keyboards = globals.bind(&handle, 1..=1, ()).ok()?;
        let seat = globals.bind(&handle, 3..=5, ()).ok()?;
        let pointer = globals
            .bind(&handle, 1..=2, ())
            .ok()
            .map(|p: Pointers| p.create_virtual_pointer(Some(&seat), &handle, ()));
        Some(Self {
            connection,
            queue,
            state: State::default(),
            seat,
            keyboards,
            keyboard: None,
            pointer,
            buttons: 0,
            own_modifiers: std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none(),
        })
    }
    // Share the seat's keymap, so a key code means the same as on the keyboard
    // the shortcut was typed on.
    fn connect_keyboard(&mut self) -> Option<()> {
        self.queue.roundtrip(&mut self.state).ok()?;
        if !self.state.keyboard {
            return None;
        }
        let handle = self.queue.handle();
        let source = self.seat.get_keyboard(&handle, ());
        self.queue.roundtrip(&mut self.state).ok()?;
        source.release();
        let (format, fd, size) = self.state.keymap.take()?;
        let keyboard = self
            .keyboards
            .create_virtual_keyboard(&self.seat, &handle, ());
        keyboard.keymap(format, fd.as_fd(), size);
        self.keyboard = Some(keyboard);
        Some(())
    }
    fn key(&mut self, window: *mut SDL_Window, raw: u16, held: i32) -> bool {
        if self.keyboard.is_none() {
            self.connect_keyboard();
        }
        let Some(keyboard) = &self.keyboard else {
            return false;
        };
        let mask = [(SHIFT, 1), (CONTROL, 4), (OPTION, 8), (COMMAND, SUPER)]
            .iter()
            .fold(
                0,
                |mask, (m, bit)| if held & m != 0 { mask | bit } else { mask },
            );
        let time = unsafe { SDL_GetTicks() } as u32;
        // A longer shortcut can get here without it.
        let grab = unsafe { SDL_GetWindowKeyboardGrab(window) };
        if !unsafe { SDL_SetWindowKeyboardGrab(window, false) } {
            return false;
        }
        if self.own_modifiers {
            keyboard.modifiers(mask, 0, 0, 0);
        }
        keyboard.key(time, raw.into(), 1);
        keyboard.key(time, raw.into(), 0);
        if self.own_modifiers {
            keyboard.modifiers(0, 0, 0, 0);
        }
        unsafe { SDL_SetWindowKeyboardGrab(window, grab) };
        self.connection.flush().is_ok()
    }
    // The desktop keeps the physical button's release for itself. Give SDL one
    // first, or it would ignore the next press as a duplicate. Our own button
    // stays down until next time, because letting go would end the drag.
    fn button(&mut self, window: *mut SDL_Window, button: u8) -> bool {
        let (Some(pointer), Some(code)) = (
            &self.pointer,
            [272, 274, 273].get(usize::from(button).wrapping_sub(1)),
        ) else {
            return false;
        };
        let time = unsafe { SDL_GetTicks() } as u32;
        let send = |state| {
            pointer.button(time, *code, state);
            pointer.frame();
        };
        if self.buttons & (1 << button) != 0 {
            send(ButtonState::Released);
        }
        send(ButtonState::Pressed);
        send(ButtonState::Released);
        unsafe { SDL_SetWindowKeyboardGrab(window, false) };
        send(ButtonState::Pressed);
        self.buttons |= 1 << button;
        self.connection.flush().is_ok()
    }
    fn wheel(&mut self, window: *mut SDL_Window, steps: i32) {
        if self.keyboard.is_none() {
            self.connect_keyboard();
        }
        let (Some(keyboard), Some(pointer)) = (&self.keyboard, &self.pointer) else {
            return;
        };
        let time = unsafe { SDL_GetTicks() } as u32;
        let grab = unsafe { SDL_GetWindowKeyboardGrab(window) };
        unsafe { SDL_SetWindowKeyboardGrab(window, false) };
        // Super may have been released while we waited.
        keyboard.modifiers(SUPER, 0, 0, 0);
        pointer.axis_source(AxisSource::Wheel);
        pointer.axis_discrete(time, Axis::VerticalScroll, f64::from(-steps) * 15., -steps);
        pointer.frame();
        keyboard.modifiers(0, 0, 0, 0);
        unsafe { SDL_SetWindowKeyboardGrab(window, grab) };
        let _ = self.connection.flush();
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        if let Some(keyboard) = &self.keyboard {
            keyboard.destroy();
        }
        if let Some(pointer) = &self.pointer {
            pointer.destroy();
        }
        let _ = self.connection.flush();
    }
}

impl Display {
    fn with_desktop(&self, act: impl FnOnce(&mut Desktop) -> bool) -> bool {
        self.desktop
            .borrow_mut()
            .get_or_insert_with(|| Desktop::new(self.window))
            .as_mut()
            .is_some_and(act)
    }
    /// Whether this desktop lets the viewer hand shortcuts back.
    pub fn shares_shortcuts(&self) -> bool {
        self.with_desktop(|_| true)
    }
    pub fn lend_key(&self, raw: u16, held: i32) -> bool {
        self.with_desktop(|d| d.key(self.window, raw, held))
    }
    /// Turn a held mouse button into the desktop's. Leaves shortcuts to it.
    pub fn lend_button(&self, button: u8) -> bool {
        self.with_desktop(|d| d.button(self.window, button))
    }
    /// Scroll the desktop instead of the app.
    pub fn lend_wheel(&self, steps: i32) {
        self.with_desktop(|d| {
            d.wheel(self.window, steps);
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Verdict::*;

    // The shapes a real Hyprland 0.57 prints.
    fn hyprland_binds() -> Vec<Bind> {
        parse_binds(&serde_json::json!([
            {"modmask": 64, "key": "", "keycode": 11, "description": "Switch to workspace 2"},
            {"modmask": 64, "key": "RIGHT", "keycode": 0},
            {"modmask": 64, "key": "C", "keycode": 0, "description": "Universal copy"},
            {"modmask": 64, "key": "I", "keycode": 0, "description": "Switch input language"},
            {"modmask": 65, "key": "T", "keycode": 0},
            {"modmask": 65, "key": "P", "keycode": 0, "non_consuming": true},
            {"modmask": 64, "key": "F5", "keycode": 0, "repeat": true},
            {"modmask": 64, "key": "mouse:272", "keycode": 0, "mouse": true},
            {"modmask": 64, "key": "mouse_down", "keycode": 0},
            {"modmask": 64, "key": "END", "keycode": 0, "submap": "resize"},
            {"modmask": 64, "key": "no such key", "keycode": 0},
        ]))
    }
    fn shortcuts(binds: Option<Vec<Bind>>) -> Shortcuts {
        Shortcuts {
            owners: BTreeMap::new(),
            binds,
            scroll_delay: Duration::ZERO,
            lent: vec![],
        }
    }
    fn event(key: SDL_Keycode, raw: u16, down: bool, repeat: bool) -> SDL_KeyboardEvent {
        SDL_KeyboardEvent {
            key,
            raw,
            down,
            repeat,
            ..Default::default()
        }
    }
    // Press, hold and release a key. `returns` plays a compositor that hands
    // back a key nothing is bound to.
    fn press(s: &mut Shortcuts, key: SDL_Keycode, held: i32, returns: bool) -> (Vec<Verdict>, u32) {
        let raw = if key == SDLK_2 { 3 } else { 999 };
        let start = Instant::now();
        let mut lent = 0;
        let mut lend = |code, mask| {
            assert_eq!((code, mask), (raw, held));
            lent += 1;
            true
        };
        let mut seen = vec![s.route(&mut event(key, raw, true, false), held, start, &mut lend)];
        if returns && seen[0] == Consumed {
            let mut echo = event(key, raw, true, true);
            seen.push(s.route(&mut echo, held, start + Duration::from_millis(3), &mut lend));
            assert_eq!(echo.repeat, seen[1] == Consumed);
        } else {
            let later = start + Duration::from_millis(400);
            seen.push(s.route(&mut event(key, raw, true, true), held, later, &mut lend));
        }
        seen.push(s.route(&mut event(key, raw, false, false), held, start, &mut lend));
        assert!(s.lent.is_empty());
        (seen, lent)
    }

    #[test]
    fn super_letters_belong_to_the_app() {
        for binds in [None, Some(hyprland_binds())] {
            let mut s = shortcuts(binds);
            for key in [
                SDLK_C,
                SDLK_V,
                SDLK_W,
                SDLK_T,
                SDLK_COMMA,
                SDLK_MINUS,
                SDLK_BACKSPACE,
            ] {
                assert_eq!(
                    press(&mut s, key, COMMAND, false),
                    (vec![Forward; 3], 0),
                    "{:#x}",
                    key.0
                );
            }
            // Typing and the app's other shortcuts never wait for the desktop.
            for (key, held) in [
                (SDLK_A, 0),
                (SDLK_2, 0),
                (SDLK_C, CONTROL),
                (SDLK_RIGHT, OPTION),
            ] {
                assert_eq!(
                    press(&mut s, key, held, false),
                    (vec![Forward; 3], 0),
                    "{:#x}",
                    key.0
                );
            }
            assert_eq!(
                press(&mut s, SDLK_LGUI, COMMAND, false),
                (vec![Forward; 3], 0)
            );
        }
    }

    #[test]
    fn listed_desktop_shortcuts_stay_on_linux() {
        let mut s = shortcuts(Some(hyprland_binds()));
        for key in [SDLK_2, SDLK_RIGHT, SDLK_I, SDLK_TAB, SDLK_SPACE, SDLK_H] {
            assert_eq!(
                press(&mut s, key, COMMAND, false),
                (vec![Consumed; 3], 1),
                "{:#x}",
                key.0
            );
        }
        // Only shortcuts that repeat on the desktop repeat here.
        assert_eq!(
            press(&mut s, SDLK_F5, COMMAND, false),
            (vec![Consumed; 3], 2)
        );
        // Nothing uses these, so the app may.
        for key in [SDLK_LEFT, SDLK_RETURN, SDLK_3, SDLK_END] {
            assert_eq!(
                press(&mut s, key, COMMAND, false),
                (vec![Forward; 3], 0),
                "{:#x}",
                key.0
            );
        }
        // A longer shortcut only gets here if it is free, if the desktop
        // passes it on, or if it was typed faster than we could step aside.
        for (key, lent) in [(SDLK_Z, 0), (SDLK_P, 0), (SDLK_T, 1)] {
            assert_eq!(
                press(&mut s, key, COMMAND | SHIFT, false).1,
                lent,
                "{:#x}",
                key.0
            );
        }
        assert!(s.uses(Trigger::Button(1), COMMAND) && s.uses(Trigger::Wheel, COMMAND));
        assert!(!s.uses(Trigger::Button(3), COMMAND) && !s.uses(Trigger::Button(1), 0));
    }

    #[test]
    fn unlisted_shortcuts_are_offered_to_the_desktop_first() {
        let mut s = shortcuts(None);
        assert_eq!(
            press(&mut s, SDLK_LEFT, COMMAND, true),
            (vec![Consumed, Forward, Forward], 1)
        );
        assert_eq!(
            press(&mut s, SDLK_LEFT, COMMAND, false),
            (vec![Consumed; 3], 2)
        );
        // Hiding the only window helps nobody, even if the desktop is fine
        // with it.
        assert_eq!(press(&mut s, SDLK_H, COMMAND, true), (vec![Consumed; 3], 1));
        // Without a way to ask, the Mac gets the key.
        let mut left = event(SDLK_LEFT, 105, true, false);
        assert_eq!(
            s.route(&mut left, COMMAND, Instant::now(), |_, _| false),
            Forward
        );
        assert!(s.lent.is_empty());
    }

    #[test]
    fn owners_override_the_defaults() {
        let mut s = shortcuts(Some(hyprland_binds()));
        for (text, owner) in [
            ("Super+J", ShortcutOwner::Linux),
            ("cmd + right", ShortcutOwner::Mac),
        ] {
            s.owners.insert(chord(text).unwrap(), owner);
        }
        assert_eq!(press(&mut s, SDLK_J, COMMAND, false).1, 1);
        assert_eq!(press(&mut s, SDLK_RIGHT, COMMAND, false).1, 0);
        // The desktop doesn't see any of those with the same modifiers, so it
        // gets back what it uses.
        let long = COMMAND | SHIFT;
        s.owners
            .insert(chord("super+shift+j").unwrap(), ShortcutOwner::Linux);
        assert!(!s.claims(long) && !s.claims(CONTROL | OPTION));
        s.give("super+shift+t");
        s.give("ctrl+alt+delete");
        assert!(s.claims(long) && s.claims(CONTROL | OPTION) && !s.claims(CONTROL));
        s.binds
            .as_mut()
            .unwrap()
            .extend(parse_binds(&serde_json::json!([
                {"modmask": 65, "key": "2"}, {"modmask": 12, "key": "2"},
            ])));
        for listed in [true, false] {
            if !listed {
                s.binds = None;
            }
            for held in [long, CONTROL | OPTION] {
                assert_eq!(
                    press(&mut s, SDLK_2, held, false),
                    (vec![Consumed; 3], 2 - u32::from(listed))
                );
                let unused = press(&mut s, SDLK_Y, held, true);
                let asked = (vec![Consumed, Forward, Forward], 1);
                assert_eq!(unused, if listed { (vec![Forward; 3], 0) } else { asked });
            }
            assert_eq!(press(&mut s, SDLK_T, long, false).1, 0);
            assert_eq!(press(&mut s, SDLK_DELETE, CONTROL | OPTION, false).1, 0);
        }
        assert_eq!(
            chord("super+shift+page_up"),
            Some((Trigger::Key(SDLK_PAGEUP.0), COMMAND | SHIFT))
        );
        for bad in ["", "super", "super+nope", "a+b"] {
            assert_eq!(chord(bad), None, "{bad}");
        }
        // Without modifiers, it would be all the time.
        let owners = [("f5", ShortcutOwner::Mac), ("shift+f6", ShortcutOwner::Mac)];
        let s = Shortcuts::new(&Settings {
            shortcut_owners: owners.map(|(text, owner)| (text.into(), owner)).into(),
            ..Default::default()
        });
        assert!(!s.claims(0) && !s.claims(SHIFT));
    }
}
