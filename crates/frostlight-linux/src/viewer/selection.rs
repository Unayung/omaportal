// Follows the Linux clipboard without reading it.
//
// Pasting has to give whatever was copied last, on either computer. The
// compositor's data-control protocol tells when the clipboard changes and
// which formats it holds, even while another window has focus. What was copied
// on a Mac is offered with an extra format naming that Mac. Every mirror of the
// same Mac then knows that its clipboard still has the original, along with the
// formatting that a transfer would lose.
use super::clipboard;
use anyhow::Result;
use std::{
    fs::File,
    io::Write,
    sync::{Arc, Mutex, MutexGuard},
    thread,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

/// Which computer has the newest copy, as far as this viewer can tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Newest {
    /// The Linux clipboard is empty.
    #[default]
    Nowhere,
    /// The kind of packet it would become, if any.
    Linux { kind: Option<u8>, concealed: bool },
    /// The Mac still has the original.
    Mac,
}

// Password managers add this to what they copy.
const CONCEALED: &str = "x-kde-passwordManagerHint";

fn newest(formats: &[String], mac: &str) -> Newest {
    if formats.iter().any(|f| f == mac) {
        Newest::Mac
    } else {
        Newest::Linux {
            kind: clipboard::best(|mime| formats.iter().any(|f| f == mime)).map(|(_, kind)| kind),
            concealed: formats.iter().any(|f| f == CONCEALED),
        }
    }
}

struct Copied {
    formats: Vec<String>,
    data: Vec<u8>,
}
#[derive(Default)]
struct Shared {
    changes: u64,
    newest: Newest,
    // Served by this process until something else is copied.
    own: Option<Arc<Copied>>,
}
struct State {
    shared: Arc<Mutex<Shared>>,
    mac: String,
}

struct Desktop {
    connection: Connection,
    manager: Manager,
    device: Device,
    handle: QueueHandle<State>,
}

/// The clipboard of the desktop this viewer runs on.
pub struct Selection {
    shared: Arc<Mutex<Shared>>,
    mac: String,
    // Tests have none.
    desktop: Option<Desktop>,
}
impl Selection {
    /// None if the desktop doesn't let a window follow its clipboard.
    pub fn open(machine: &str) -> Option<Arc<Self>> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let manager: Manager = globals.bind(&handle, 1..=2, ()).ok()?;
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
        let device = manager.get_data_device(&seat, &handle, ());
        let shared = Arc::<Mutex<Shared>>::default();
        let mac = format!("application/x-frostlight-mac;id={machine}");
        let mut state = State {
            shared: shared.clone(),
            mac: mac.clone(),
        };
        queue.roundtrip(&mut state).ok()?;
        thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {})
            .ok()?;
        Some(Arc::new(Self {
            shared,
            mac,
            desktop: Some(Desktop {
                connection,
                manager,
                device,
                handle,
            }),
        }))
    }
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap()
    }
    /// The newest copy, and a number that grows with every change on Linux.
    pub fn newest(&self) -> (u64, Newest) {
        let shared = self.shared();
        (shared.changes, shared.newest)
    }
    /// Something was copied on the Mac that Linux doesn't get.
    pub fn kept(&self) {
        self.shared().newest = Newest::Mac;
    }
    /// Offer what was copied on the Mac to Linux apps.
    pub fn publish(&self, formats: &[&str], data: &[u8]) -> Result<()> {
        let copied = Arc::new(Copied {
            formats: formats.iter().map(|f| f.to_string()).collect(),
            data: data.to_vec(),
        });
        // Set before the compositor confirms it. A quick paste can't wait.
        let mut shared = self.shared();
        shared.newest = Newest::Mac;
        shared.own = Some(copied.clone());
        if let Some(d) = &self.desktop {
            let source = d.manager.create_data_source(&d.handle, copied.clone());
            for format in &copied.formats {
                source.offer(format.clone());
            }
            source.offer(self.mac.clone());
            d.device.set_selection(Some(&source));
            d.connection.flush()?;
        }
        Ok(())
    }
    /// Closing the mirror must not take away what was copied in it.
    pub fn hand_over(&self) {
        let own = self.shared().own.take();
        if let Some(copied) = own
            && let Some(format) = copied.formats.first()
        {
            let _ = clipboard::copy(format, &copied.data);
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
impl Dispatch<Device, ()> for State {
    fn event(
        state: &mut Self,
        device: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::Selection { id } => {
                let mut shared = state.shared.lock().unwrap();
                shared.changes += 1;
                shared.newest = id.as_ref().map_or(Newest::Nowhere, |offer| {
                    let formats = offer.data::<Mutex<Vec<String>>>().unwrap();
                    newest(&formats.lock().unwrap(), &state.mac)
                });
                if let Some(offer) = id {
                    offer.destroy();
                }
            }
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            device::Event::Finished => device.destroy(),
            _ => {}
        }
    }
    event_created_child!(State, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, Mutex::default()),
    ]);
}
impl Dispatch<Offer, Mutex<Vec<String>>> for State {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: offer::Event,
        formats: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            formats.lock().unwrap().push(mime_type);
        }
    }
}
impl Dispatch<Source, Arc<Copied>> for State {
    fn event(
        state: &mut Self,
        source: &Source,
        event: source::Event,
        copied: &Arc<Copied>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } if copied.formats.contains(&mime_type) => {
                // A slow reader must not hold up the next change.
                let copied = copied.clone();
                thread::spawn(move || {
                    let _ = File::from(fd).write_all(&copied.data);
                });
            }
            source::Event::Cancelled => {
                source.destroy();
                let mut shared = state.shared.lock().unwrap();
                shared.own.take_if(|own| Arc::ptr_eq(own, copied));
            }
            _ => {}
        }
    }
}
delegate_noop!(State: Manager);
delegate_noop!(State: ignore wl_seat::WlSeat);

#[cfg(test)]
impl Selection {
    pub fn without_desktop() -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::default(),
            mac: String::new(),
            desktop: None,
        })
    }
    pub fn changed(&self, newest: Newest) {
        let mut shared = self.shared();
        shared.changes += 1;
        shared.newest = newest;
    }
}

#[test]
fn newest_copy_by_its_formats() {
    let mac = "application/x-frostlight-mac;id=studio";
    let formats = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    let linux = |kind, concealed| Newest::Linux { kind, concealed };
    for (list, expected) in [
        (&["text/plain", "TEXT"][..], linux(Some(b'T'), false)),
        (
            &["text/html", "text/plain;charset=utf-8", "image/png"],
            linux(Some(b'I'), false),
        ),
        (&["text/plain", "text/uri-list"], linux(Some(b'F'), false)),
        (&["text/plain", CONCEALED], linux(Some(b'T'), true)),
        (&["image/svg+xml"], linux(None, false)),
        (&["text/plain", mac], Newest::Mac),
        (&[mac], Newest::Mac),
        // Copied in a mirror of another Mac.
        (
            &["text/plain", "application/x-frostlight-mac;id=mini"],
            linux(Some(b'T'), false),
        ),
    ] {
        assert_eq!(newest(&formats(list), mac), expected, "{list:?}");
    }
}
