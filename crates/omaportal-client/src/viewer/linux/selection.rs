// Follows the Linux clipboard without reading it.
//
// Pasting has to give whatever was copied last, on either computer. The
// compositor's data-control protocol tells when the clipboard changes and
// which formats it holds, even while another window has focus. What was copied
// on a Mac is offered with an extra format naming that Mac. Every mirror of the
// same Mac then knows that its clipboard still has the original, along with the
// formatting that a transfer would lose.
use super::{clipboard, on_wayland};
use crate::{
    protocol::MAX_TRANSFER,
    viewer::{
        clipboard::{Content, Newest},
        errands::PASTES,
    },
};
use anyhow::{Context, Result};
use omaportal_session::formats::CONCEALED;
use std::{
    env,
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsRawFd, OwnedFd},
    process::{self, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

/// What was copied on another computer has this and that one's id as a format.
const ORIGIN: &str = "application/x-omaportal-mac;id=";

fn on_linux(formats: &[String]) -> Newest {
    Newest::Here {
        kind: clipboard::best(|mime| formats.iter().any(|f| f == mime)).map(|(_, kind)| kind),
        concealed: formats.iter().any(|f| f == CONCEALED),
    }
}
fn newest(formats: &[String], mac: &str) -> Newest {
    if formats.iter().any(|f| f == mac) {
        Newest::There
    } else {
        on_linux(formats)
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
    // What there is without the Mac.
    copy: Newest,
    // When that came from another computer.
    came: Option<Instant>,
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
        if !on_wayland() {
            return None;
        }
        let mac = format!("{ORIGIN}{machine}");
        let (selection, mut queue, mut state) = Self::connect(mac).ok()?;
        thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {})
            .ok()?;
        Some(Arc::new(selection))
    }
    fn connect(mac: String) -> Result<(Self, EventQueue<State>, State)> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let manager: Manager = globals.bind(&handle, 1..=2, ())?;
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        let device = manager.get_data_device(&seat, &handle, ());
        let shared = Arc::<Mutex<Shared>>::default();
        let mut state = State {
            shared: shared.clone(),
            mac: mac.clone(),
        };
        queue.roundtrip(&mut state)?;
        let desktop = Some(Desktop {
            connection,
            manager,
            device,
            handle,
        });
        let selection = Self {
            shared,
            mac,
            desktop,
        };
        Ok((selection, queue, state))
    }
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap()
    }
    /// The newest copy, and a number that grows with every change on Linux.
    pub fn newest(&self) -> (u64, Newest) {
        let shared = self.shared();
        (shared.changes, shared.newest)
    }
    /// Something was copied on the Mac. Linux may get it later, or never.
    /// Returns the last change here before that.
    pub fn kept(&self) -> u64 {
        let mut shared = self.shared();
        shared.newest = Newest::There;
        shared.changes
    }
    /// The Mac has nothing at all, perhaps since it was restarted.
    pub fn lost(&self) {
        let mut shared = self.shared();
        if shared.newest == Newest::There {
            shared.newest = shared.copy;
        }
    }
    /// Whether the newest copy came from a third computer a moment ago.
    pub fn has_just_come(&self) -> bool {
        let shared = self.shared();
        let lately = |came: Instant| came.elapsed() < Duration::from_secs(5);
        matches!(shared.newest, Newest::Here { .. }) && shared.came.is_some_and(lately)
    }
    /// Offer what was copied on the Mac to Linux apps, unless something else
    /// was copied here since.
    pub fn publish(&self, content: &Content, since: u64) -> Result<()> {
        let (formats, data) = clipboard::offered(content)?;
        let copied = Copied {
            formats: formats.iter().map(|f| f.to_string()).collect(),
            data: data.into_owned(),
        };
        self.serve(Arc::new(copied), Some(since))
    }
    fn serve(&self, copied: Arc<Copied>, since: Option<u64>) -> Result<()> {
        let mut shared = self.shared();
        if since.is_some_and(|since| since != shared.changes)
            && matches!(shared.newest, Newest::Here { .. })
        {
            return Ok(());
        }
        // Set before the compositor confirms it. A quick paste can't wait.
        shared.newest = Newest::There;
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
    /// Closing the mirror must not take away what was copied in it, nor where it
    /// came from.
    pub fn hand_over(&self) {
        let own = self.shared().own.take();
        if let Some(copied) = own
            && self.desktop.is_some()
            && leave(&self.mac, &copied).is_err()
            && let Some(format) = copied.formats.first()
        {
            let _ = clipboard::serve(format, &copied.data);
        }
    }
}

/// The argument for a process that only keeps the clipboard.
pub const KEEPER: &str = "--keep-clipboard";

fn leave(mac: &str, copied: &Copied) -> Result<()> {
    let mut keeper = Command::new(env::current_exe()?)
        .args([KEEPER, mac])
        .args(&copied.formats)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    keeper.stdin.take().unwrap().write_all(&copied.data)?;
    // It says when it has the clipboard, or ends.
    let mut done = [0];
    keeper.stdout.take().unwrap().read_exact(&mut done)?;
    Ok(())
}

/// Stays until something else is copied.
pub fn keep(args: &[OsString]) -> Result<()> {
    // The terminal of the mirror may close.
    unsafe { libc::setsid() };
    let mut args = args.iter().map(|arg| arg.to_string_lossy().into_owned());
    let mac = args.next().context("Whose clipboard?")?;
    let formats = args.collect();
    let mut data = vec![];
    io::stdin()
        .take(MAX_TRANSFER as u64)
        .read_to_end(&mut data)?;
    let (ready, begun) = mpsc::channel();
    thread::spawn(move || {
        if begun.recv_timeout(Duration::from_secs(4)).is_err() {
            process::exit(1);
        }
    });
    let (selection, mut queue, mut state) = Selection::connect(mac)?;
    selection.serve(Arc::new(Copied { formats, data }), None)?;
    queue.roundtrip(&mut state)?;
    let _ = ready.send(());
    io::stdout().write_all(b".")?;
    io::stdout().flush()?;
    while selection.shared().own.is_some() {
        queue.blocking_dispatch(&mut state)?;
    }
    // Some app may still be reading it.
    PASTES.finish();
    Ok(())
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
                let formats = id.as_ref().map(|offer| {
                    let formats = offer.data::<Mutex<Vec<String>>>().unwrap();
                    formats.lock().unwrap().clone()
                });
                let came = |formats: &Vec<String>| formats.iter().any(|f| f.starts_with(ORIGIN));
                let mut shared = state.shared.lock().unwrap();
                shared.changes += 1;
                shared.came = formats.as_ref().filter(|f| came(f)).map(|_| Instant::now());
                (shared.newest, shared.copy) = formats
                    .map(|f| (newest(&f, &state.mac), on_linux(&f)))
                    .unwrap_or_default();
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
/// Gives all of it to an app that pastes or gets a drop, however slowly it reads.
pub fn hand(fd: OwnedFd, give: impl FnOnce(&mut File) -> io::Result<()> + Send + 'static) {
    // Some apps don't want to wait for their own end, and set that for both.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK);
    }
    // An app may have seen enough before the end.
    PASTES.run(move || drop(give(&mut File::from(fd))));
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
                hand(fd, move |app| app.write_all(&copied.data));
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
        shared.came = None;
    }
    /// The same, but from a third computer.
    pub fn came(&self, newest: Newest) {
        self.changed(newest);
        self.shared().came = Some(Instant::now());
    }
}

#[test]
fn a_late_copy_of_the_mac_never_replaces_a_newer_one() -> Result<()> {
    let linux = Newest::Here {
        kind: Some(b'T'),
        concealed: false,
    };
    let selection = Selection::without_desktop();
    let since = selection.kept();
    selection.changed(linux);
    selection.publish(&Content::Text("late"), since)?;
    assert_eq!(selection.newest().1, linux);
    assert!(selection.shared().own.is_none());
    let since = selection.kept();
    selection.publish(&Content::Text("new"), since)?;
    // Linux confirms it, and the next one is on its way.
    selection.changed(Newest::There);
    selection.publish(&Content::Text("newer"), since)?;
    assert_eq!(selection.newest().1, Newest::There);
    assert_eq!(selection.shared().own.as_ref().unwrap().data, b"newer");
    Ok(())
}

#[test]
fn an_app_can_take_its_time_with_a_paste() -> Result<()> {
    use std::os::fd::FromRawFd;
    let mut ends = [0; 2];
    assert_eq!(
        unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_NONBLOCK) },
        0
    );
    let [reader, writer] = ends.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
    let data = vec![7; 4 << 20];
    let copy = data.clone();
    hand(writer, move |app| app.write_all(&copy));
    // The process doesn't end before the app has all of it.
    let ending = thread::spawn(|| PASTES.finish());
    thread::sleep(Duration::from_millis(50));
    let (mut reader, mut got) = (File::from(reader), Vec::<u8>::new());
    loop {
        // The pipe holds the rest.
        assert!(!ending.is_finished() || got.len() + (1 << 20) >= data.len());
        let mut part = [0; 5000];
        match reader.read(&mut part) {
            Ok(0) => break,
            Ok(n) => got.extend(&part[..n]),
            Err(_) => thread::sleep(Duration::from_millis(1)),
        }
    }
    ending.join().unwrap();
    assert!(got == data, "{} of {} bytes arrived", got.len(), data.len());
    Ok(())
}

#[test]
fn newest_copy_by_its_formats() {
    let mac = "application/x-omaportal-mac;id=studio";
    let formats = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    let linux = |kind, concealed| Newest::Here { kind, concealed };
    for (list, expected) in [
        (&["text/plain", "TEXT"][..], linux(Some(b'T'), false)),
        (
            &["text/html", "text/plain;charset=utf-8", "image/png"],
            linux(Some(b'I'), false),
        ),
        (&["text/plain", "text/uri-list"], linux(Some(b'F'), false)),
        (&["text/plain", CONCEALED], linux(Some(b'T'), true)),
        (&["image/svg+xml"], linux(None, false)),
        (&["text/plain", mac], Newest::There),
        (&[mac], Newest::There),
        // Copied in a mirror of another Mac.
        (
            &["text/plain", "application/x-omaportal-mac;id=mini"],
            linux(Some(b'T'), false),
        ),
    ] {
        assert_eq!(newest(&formats(list), mac), expected, "{list:?}");
    }
}

#[test]
fn a_mac_that_lost_its_copy() {
    let linux = Selection::without_desktop();
    let text = Newest::Here {
        kind: Some(b'T'),
        concealed: false,
    };
    linux.lost();
    assert_eq!(linux.newest().1, Newest::Nowhere);
    linux.changed(text);
    linux.lost();
    assert_eq!(linux.newest().1, text);
    // It was copied there, and what Linux got of it is all that is left.
    linux.changed(Newest::There);
    linux.shared().copy = text;
    linux.lost();
    assert_eq!(linux.newest().1, text);
}
