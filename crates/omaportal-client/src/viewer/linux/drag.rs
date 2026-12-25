// Carries files that are dragged out of a Mac app on to other windows here.
//
// The Mac's pointer can't leave the picture. When ours does, a drag on this
// desktop takes over. It needs the serial number of the press that began it,
// which SDL keeps to itself, so this listens to the pointer on the same
// connection.
use super::{on_wayland, selection, wayland};
use crate::viewer::{display::Display, downloads::Delivery, overlay};
use anyhow::{Context, Result};
use sdl3_sys::everything::*;
use std::{
    io::Write,
    os::fd::AsFd,
    sync::Arc,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};

const LEFT: u32 = 272;
const FILES: &str = "text/uri-list";

#[derive(Default)]
struct State {
    has_pointer: bool,
    // The left button is down since then.
    press: Option<u32>,
    // The drag is over our own window, or just was.
    inside: bool,
    left: bool,
    // The button was released, perhaps there, and nobody needs the files
    // anymore.
    released: bool,
    back: bool,
    done: bool,
    // What our second device was told about. To give one back while the drag is
    // over our window would end it for some compositors.
    offer: Option<WlDataOffer>,
}
impl State {
    fn keep(&mut self, offer: Option<WlDataOffer>) {
        if let Some(last) = std::mem::replace(&mut self.offer, offer) {
            last.destroy();
        }
    }
    fn release(&mut self) {
        if !self.released {
            (self.released, self.back) = (true, self.inside);
        }
    }
}
impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        {
            state.has_pointer = has.contains(wl_seat::Capability::Pointer);
        }
    }
}
impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Button {
                serial,
                button: LEFT,
                state: WEnum::Value(change),
                ..
            } => {
                state.press = (change == wl_pointer::ButtonState::Pressed).then_some(serial);
            }
            wl_pointer::Event::Leave { .. } => state.press = None,
            _ => {}
        }
    }
}
impl Dispatch<WlDataSource, Arc<Delivery>> for State {
    fn event(
        state: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        delivery: &Arc<Delivery>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // Some ask as soon as the pointer is over them.
            wl_data_source::Event::Send { fd, .. } => {
                let delivery = delivery.clone();
                selection::hand(fd, move |app| app.write_all(delivery.uris().as_bytes()));
            }
            wl_data_source::Event::DndDropPerformed => state.release(),
            wl_data_source::Event::Cancelled | wl_data_source::Event::DndFinished => {
                state.release();
                state.done = true;
            }
            _ => {}
        }
    }
}
impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // SDL has a device of its own for what comes to this window.
            wl_data_device::Event::DataOffer { id } => state.keep(Some(id)),
            wl_data_device::Event::Selection { .. } => state.keep(None),
            wl_data_device::Event::Enter { .. } => (state.inside, state.left) = (true, false),
            // Also comes right before the end of a drag that ends here.
            wl_data_device::Event::Leave => {
                state.left = true;
                state.keep(None);
            }
            _ => {}
        }
    }
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}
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
delegate_noop!(State: ignore WlDataOffer);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlDataDeviceManager);

struct Drag {
    label: String,
    delivery: Arc<Delivery>,
    source: WlDataSource,
    device: WlDataDevice,
    icon: WlSurface,
    picture: Option<WlBuffer>,
    // The icon shows that the files are here.
    ready: bool,
    released: Option<Instant>,
    told: bool,
}
impl Drop for Drag {
    fn drop(&mut self) {
        self.source.destroy();
        if self.device.version() >= 2 {
            self.device.release();
        }
        self.icon.destroy();
        if let Some(picture) = &self.picture {
            picture.destroy();
        }
    }
}

pub struct Drags {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    manager: WlDataDeviceManager,
    compositor: WlCompositor,
    shm: WlShm,
    surface: WlSurface,
    drag: Option<Drag>,
}
impl Drags {
    fn new(window: *mut SDL_Window) -> Option<Self> {
        let (connection, surface) = wayland(window)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        Some(Self {
            seat: globals.bind(&handle, 3..=5, ()).ok()?,
            manager: globals.bind(&handle, 1..=3, ()).ok()?,
            compositor: globals.bind(&handle, 3..=4, ()).ok()?,
            shm: globals.bind(&handle, 1..=1, ()).ok()?,
            pointer: None,
            state: State::default(),
            drag: None,
            surface,
            queue,
            connection,
        })
    }
    // SDL reads the connection. This only looks at what came for us.
    fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut self.state);
        if self.state.left {
            (self.state.inside, self.state.left) = (false, false);
        }
        // It comes and goes with the devices. Asking a seat without one is an
        // error.
        if self.pointer.is_some() != self.state.has_pointer {
            if let Some(gone) = self.pointer.take() {
                gone.release();
            } else {
                self.pointer = Some(self.seat.get_pointer(&self.queue.handle(), ()));
            }
            let _ = self.connection.flush();
        }
    }
    // Some windows take only what is here when it is dropped on them, so the
    // icon tells.
    fn picture(&self, label: &str, ready: bool) -> Result<WlBuffer> {
        let mut image = overlay::dragged(label, ready)?;
        let (w, h, stride) = (image.width(), image.height(), image.stride());
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("No runtime directory")?;
        let mut file = tempfile::tempfile_in(runtime)?;
        file.write_all(&image.data()?)?;
        let handle = self.queue.handle();
        let pool = self.shm.create_pool(file.as_fd(), h * stride, &handle, ());
        let buffer = pool.create_buffer(0, w, h, stride, wl_shm::Format::Argb8888, &handle, ());
        pool.destroy();
        Ok(buffer)
    }
    fn draw(&mut self) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match self.picture(&drag.label, drag.ready) {
            Ok(picture) => {
                drag.icon.set_buffer_scale(2);
                drag.icon.attach(Some(&picture), 0, 0);
                drag.icon.damage(0, 0, i32::MAX, i32::MAX);
                drag.icon.commit();
                if let Some(before) = drag.picture.replace(picture) {
                    before.destroy();
                }
            }
            Err(e) => eprintln!("Could not draw what is dragged: {e}"),
        }
        self.drag = Some(drag);
    }
    fn start(&mut self, label: &str, delivery: &Arc<Delivery>) -> bool {
        self.dispatch();
        let Some(serial) = self.state.press else {
            return false;
        };
        let handle = self.queue.handle();
        let source = self.manager.create_data_source(&handle, delivery.clone());
        source.offer(FILES.into());
        if source.version() >= 3 {
            source.set_actions(DndAction::Copy);
        }
        let device = self.manager.get_data_device(&self.seat, &handle, ());
        let icon = self.compositor.create_surface(&handle, ());
        device.start_drag(Some(&source), &self.surface, Some(&icon), serial);
        self.state.keep(None);
        self.state = State {
            has_pointer: true,
            ..Default::default()
        };
        self.drag = Some(Drag {
            label: label.to_owned(),
            delivery: delivery.clone(),
            source,
            device,
            icon,
            picture: None,
            ready: delivery.settled(),
            released: None,
            told: false,
        });
        self.draw();
        // Our own window doesn't want them.
        accept_drops(false);
        self.connection.flush().is_ok()
    }
    /// Whether somebody may still ask for the files.
    fn follow(&mut self, window: *mut SDL_Window) -> bool {
        self.dispatch();
        let Some(drag) = &mut self.drag else {
            return false;
        };
        if self.state.released && !drag.told {
            // Not every compositor tells a second device about the drag, but then
            // the pointer enters the window below it once that has ended.
            let since = *drag.released.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(60) {
                drag.told = true;
                let back = self.state.back || unsafe { SDL_GetMouseFocus() } == window;
                drag.delivery.over(!back);
                accept_drops(true);
            }
        }
        if self.state.done && drag.told {
            self.state.keep(None);
            self.drag = None;
            let _ = self.connection.flush();
        } else if !drag.ready && drag.delivery.settled() {
            drag.ready = true;
            self.draw();
            let _ = self.connection.flush();
        }
        self.drag.is_some()
    }
}
impl Drop for Drags {
    fn drop(&mut self) {
        self.state.keep(None);
        if let Some(drag) = self.drag.take()
            && !drag.told
        {
            drag.delivery.over(true);
            accept_drops(true);
        }
        if let Some(pointer) = &self.pointer {
            pointer.release();
        }
        self.seat.release();
        let _ = self.connection.flush();
    }
}
fn accept_drops(on: bool) {
    for kind in [SDL_EVENT_DROP_FILE, SDL_EVENT_DROP_TEXT] {
        unsafe { SDL_SetEventEnabled(kind.0, on) };
    }
}

impl Display {
    /// Files can be dragged out of this window from now on.
    pub fn allow_drags(&self) {
        if on_wayland() {
            *self.extras.drags.borrow_mut() = Drags::new(self.window);
        }
    }
    /// Lets the drag that just left the window go on as one of this desktop.
    pub fn drag_out(&self, label: &str, delivery: &Arc<Delivery>) -> bool {
        let mut drags = self.extras.drags.borrow_mut();
        drags.as_mut().is_some_and(|d| d.start(label, delivery))
    }
    /// Whether such a drag needs attention soon.
    pub fn follow_drags(&self) -> bool {
        let mut drags = self.extras.drags.borrow_mut();
        drags.as_mut().is_some_and(|d| d.follow(self.window))
    }
}
