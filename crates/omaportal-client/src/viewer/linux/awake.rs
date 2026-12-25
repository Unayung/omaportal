// Keep this computer's display on while something plays on the Mac.
//
// SDL can do that too. But on a desktop without a screensaver service on
// D-Bus, SDL 3.4 never lets go again.
use super::{on_wayland, wayland};
use crate::viewer::display::Display;
use sdl3_sys::everything::*;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{self, WlRegistry},
};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1 as Manager,
    zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1 as Inhibitor,
};

struct State;
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: Manager);
delegate_noop!(State: Inhibitor);

pub struct Awake {
    connection: Connection,
    inhibitor: Inhibitor,
    _queue: EventQueue<State>,
}
impl Awake {
    fn new(window: *mut SDL_Window) -> Option<Self> {
        let (connection, surface) = wayland(window)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let manager: Manager = globals.bind(&handle, 1..=1, ()).ok()?;
        let inhibitor = manager.create_inhibitor(&surface, &handle, ());
        manager.destroy();
        connection.flush().ok()?;
        Some(Self {
            connection,
            inhibitor,
            _queue: queue,
        })
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        self.inhibitor.destroy();
        let _ = self.connection.flush();
    }
}

impl Display {
    pub fn keep_awake(&self, on: bool) {
        let mut awake = self.extras.awake.borrow_mut();
        if !on {
            *awake = None;
        } else if awake.is_none() && on_wayland() {
            *awake = Awake::new(self.window);
            if awake.is_none() {
                eprintln!("This desktop can't be kept from locking during a video");
            }
        }
    }
}
