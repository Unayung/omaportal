// Presses keys for the desktop that this is a window of. shortcuts.rs decides
// which ones.
use super::wayland;
use crate::protocol::{COMMAND, CONTROL, OPTION, SHIFT};
use crate::viewer::display::Display;
use sdl3_sys::everything::*;
use std::os::fd::{AsFd, OwnedFd};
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
        self.extras
            .desktop
            .borrow_mut()
            .get_or_insert_with(|| Desktop::new(self.window))
            .as_mut()
            .is_some_and(act)
    }
    /// Whether this desktop lets the viewer hand shortcuts back.
    pub fn shares_shortcuts(&self) -> bool {
        self.with_desktop(|_| true)
    }
    pub fn lend_key(&self, _: SDL_Keycode, raw: u16, held: i32) -> bool {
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
