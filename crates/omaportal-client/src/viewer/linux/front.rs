//! The compositor wants to know why a window should come to the front.
use super::{on_wayland, wayland};
use sdl3_sys::everything::*;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{self, WlRegistry},
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

/// What whoever started this process got for that.
pub fn token() -> String {
    std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default()
}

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
delegate_noop!(State: XdgActivationV1);

/// The desktop decides where a new window goes.
pub fn take_the_front() {}
/// So it does for this one.
pub fn arrive(_: *mut SDL_Window, _: bool) {}

/// SDL only activates with tokens of its own. They prove that this window was
/// used, but the click was on a notification.
pub fn activate(window: *mut SDL_Window, token: String) -> Option<()> {
    if !on_wayland() {
        return None;
    }
    let (connection, surface) = wayland(window)?;
    let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    activation.activate(token, &surface);
    activation.destroy();
    connection.flush().ok()
}
