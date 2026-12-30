//! An iPhone instead of the computer that this runs on. It hangs on a cable here, or did so
//! once and is in the same network. To a viewer it is like a computer with a single window,
//! which shows the whole phone.
#![warn(dead_code)]
mod apps;
mod board;
mod copies;
mod flow;
mod frames;
mod hands;
mod keys;
mod network;
mod phone;
mod screen;
mod sequence;

use super::{Desktop, output, output::Feedback};
use crate::protocol::{IPHONE, Phase, Scale, Size, WHOLE_PHONE};
use anyhow::{Context, Result, anyhow, bail};
use board::Board;
use flow::Flow;
use hands::{Deed, Hands};
use idevice::{IdeviceError, xpc::errors::XpcError};
use phone::Phone;
use screen::Screen;
use std::{
    env,
    ffi::OsStr,
    io,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{self, Command, Stdio},
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};
use tokio::{
    runtime,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::timeout,
};

pub const ABILITIES: &str = IPHONE;
pub const NAME: &str = "iphone";
pub const BLIND: &str = "The iPhone doesn’t show its screen";

pub fn folder() -> PathBuf {
    let name = format!("omaportal-iphone-{}", super::near::user());
    env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(env::temp_dir, PathBuf::from)
        .join(name)
}

/// Then a viewer tries again until the phone is back.
const GONE: &str = "The iPhone isn’t connected anymore";

fn run_with<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let mut runtime = runtime::Builder::new_current_thread();
    let done = runtime.enable_all().build()?.block_on(work);
    done.map_err(|e| if broke(&e) { e.context(GONE) } else { e })
}

/// Whether the connection broke. Each of them to the phone says that in its own way, and
/// it depends on what happens at the moment which one notices first.
fn broke(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| match cause.downcast_ref() {
        Some(IdeviceError::UnexpectedResponse(why)) => why.contains("closed by peer"),
        Some(IdeviceError::Xpc(XpcError::HttpStreamReset | XpcError::HttpGoAway(_))) => true,
        _ => cause.is::<io::Error>(),
    })
}

/// The phone needs nobody who stays around to answer questions. Each one gets its own way
/// there, which takes a tenth of a second.
pub fn bridge(words: &[&str]) -> Option<Result<()>> {
    let ask = async {
        match words {
            ["phones"] => Ok(phone::list().await?.to_string()),
            ["status"] => {
                Phone::connect().await?;
                Ok(format!("capture=1 input=1 AX=1 system={NAME}"))
            }
            ["catalog"] => Ok(apps::catalog(&mut Phone::connect().await?)
                .await?
                .to_string()),
            ["meet"] => {
                network::meet().await?;
                Ok(String::new())
            }
            // Its apps have no windows.
            ["targets"] => Ok(String::new()),
            ["open", app] => {
                apps::open(&mut Phone::connect().await?, app).await?;
                Ok(String::new())
            }
            _ => bail!("An iPhone can’t do that"),
        }
    };
    const QUERIES: [&str; 9] = [
        "phones", "status", "catalog", "targets", "open", "meet", "preview", "quit", "test",
    ];
    let query = words.first().is_some_and(|word| QUERIES.contains(word));
    query.then(|| {
        let answer = run_with(ask)?;
        if !answer.is_empty() {
            println!("{answer}");
        }
        Ok(())
    })
}

pub fn run(_: &[String]) -> Result<()> {
    bail!("Omaportal starts this when somebody opens an iPhone")
}

/// A process of its own, which can still let go of the phone when its viewer is gone.
pub fn launch(args: &[impl AsRef<OsStr>]) -> Result<()> {
    let mut command = Command::new(env::current_exe()?);
    command.args(args).process_group(0);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().context("could not start Omaportal")?;
    Ok(())
}

/// What to do for the one that talks to the phone.
static DEEDS: OnceLock<UnboundedSender<Deed>> = OnceLock::new();
fn tell(deed: Deed) -> bool {
    DEEDS.get().is_some_and(|deeds| deeds.send(deed).is_ok())
}

/// The end of the session, from any thread but the one that talks to the phone. That one
/// has to let go of it first.
pub fn exit(code: i32) -> ! {
    super::release();
    if tell(Deed::End(code)) {
        thread::sleep(Duration::from_secs(6));
    }
    process::exit(code)
}

static FLOW: Mutex<Flow> = Mutex::new(Flow::new(|data, time| {
    super::media(data, time, output::geometry(), false);
}));
/// Whoever wants a picture that needs no other.
static WANTED: OnceLock<UnboundedSender<()>> = OnceLock::new();

/// Shows the phone, with this app if it isn't there already.
fn show(app: Option<&str>, allowed: bool) -> Result<()> {
    let (tell, mut deeds) = unbounded_channel();
    DEEDS.get_or_init(|| tell);
    let code = run_with(session(app, allowed, &mut deeds))?;
    process::exit(code)
}

async fn session(
    app: Option<&str>,
    allowed: bool,
    deeds: &mut UnboundedReceiver<Deed>,
) -> Result<i32> {
    let mut phone = Phone::connect().await?;
    if phone.is_wired() {
        // Even if they have met before, the phone may have forgotten this computer.
        let _ = launch(&["--bridge", "meet"]);
    }
    let (Size(w, h), scale) = phone.screen().await?;
    if app.is_some() {
        // To come back to this, a viewer asks for the window. That shows whatever is there.
        super::send(b"TARGET\t1\t1\tiPhone\tiPhone\n");
    }
    let size = Size(w & !1, h & !1);
    let allowed_ = i32::from(allowed);
    let ready = format!(
        "READY {} {} {allowed_} {} {}\n",
        size.0,
        size.1,
        w / scale,
        h / scale
    );
    super::send(ready.as_bytes());
    thread::spawn(move || super::read(0, allowed));

    let mut display = Screen::open(&mut phone, (w, h)).await?;
    let (ask, asked) = unbounded_channel();
    let ask = WANTED.get_or_init(|| ask);
    let watching = display.watch(asked, |picture| {
        if !FLOW.lock().unwrap().push(picture) {
            let _ = ask.send(());
        }
    });
    let work = async {
        let app = app.unwrap_or(WHOLE_PHONE);
        if !allowed {
            return tokio::select! {
                code = end(deeds) => code,
                Err(e) = apps::open(&mut phone, app) => Err(e),
            };
        }
        let board = tokio::sync::Mutex::new(Board::open(&mut phone).await?);
        let mut hands = Hands::new(&mut phone, &board, (Size(w, h), scale)).await?;
        let mut other = phone.clone();
        let done = tokio::select! {
            code = hands.work(deeds) => code,
            Err(e) = apps::open(&mut phone, app) => Err(e),
            Err(e) = copies::share(&mut other, &board) => Err(e),
        };
        let _ = timeout(Duration::from_secs(2), hands.leave()).await;
        done
    };
    let done = tokio::select! {
        done = work => done,
        () = watching => Err(anyhow!(GONE)),
    };
    display.close().await;
    done
}

/// How this process should end, once the viewer has seen enough.
async fn end(deeds: &mut UnboundedReceiver<Deed>) -> Result<i32> {
    loop {
        if let Some(Deed::End(code)) = deeds.recv().await {
            return Ok(code);
        }
    }
}

/// Whatever is on the phone, it is in the one window that there is.
pub fn window(_id: u32, _pid: i32, _rate: i32, allowed: bool) -> Result<()> {
    show(None, allowed)
}
pub fn mirror(bundle: &str, _rate: i32, allowed: bool, _front: bool) -> Result<()> {
    show(Some(bundle), allowed)
}
pub fn desktop(desktop: Desktop) -> Result<()> {
    show(None, desktop.allowed)
}
pub fn pattern(_size: Size, _rate: i32, _sound: bool) -> Result<()> {
    bail!("An iPhone has no test pattern")
}
pub fn notifications() -> Result<()> {
    bail!("Notifications of an iPhone don’t come along yet")
}
pub fn open_notification(_: u32) {}
pub fn query(_kind: &str, _id: u32, _pid: i32) -> Result<Vec<u8>> {
    bail!("An iPhone answers for itself")
}
pub fn quit(_app: &str) -> Result<()> {
    bail!("An iPhone can’t do that")
}
pub fn run_queries() -> Result<()> {
    bail!("An iPhone answers for itself")
}
/// Whether the phone lets anybody in is only known once somebody asks for it.
pub fn status() -> u32 {
    7
}
pub fn test_input() -> bool {
    false
}

pub fn admit_blocked() {}
pub fn close() {}
pub fn post(_screen: u32, kind: u8, a: i32, b: i32, c: i32, modifiers: i32) -> bool {
    tell(match kind {
        // The phone repeats a key that stays down by itself.
        b'K' if c != 0 => return true,
        b'K' => Deed::Key(a, b != 0, modifiers),
        b'B' => Deed::Button(a, b != 0),
        b'W' => Deed::Wheel(a, b, Phase::try_from(c).unwrap_or(Phase::Wheel)),
        _ => Deed::Move(a, b),
    })
}
pub fn text(_screen: u32, text: &[u8]) -> bool {
    str::from_utf8(text).is_ok_and(|text| tell(Deed::Text(text.into())))
}
pub fn caret(_screen: u32, _wait_ms: i32) {}
pub fn menu(_row: u32) {}
pub fn focused() -> bool {
    true
}
pub fn focus() {}
/// The phone keeps its size, and the viewer makes it fit.
pub fn resize(_size: Size, _scale: Scale) {}
pub fn introduced(_system: &str, _name: &str) {}

pub fn paste() -> (i32, i32) {
    hands::PASTE
}
/// How long a large picture may take there. A viewer that hears nothing for a little longer
/// gives up.
const TAKE: Duration = Duration::from_secs(6);
pub fn import(packet: &[u8]) -> bool {
    let things = match packet.split_first() {
        Some((b'T' | b'P', text)) => {
            let text = str::from_utf8(text).ok();
            text.map(|text| vec![board::text(text)])
        }
        Some((b'I', picture)) => Some(vec![vec![("public.png".into(), picture.into())]]),
        Some((b'F', files)) => board::pictures(files),
        _ => None,
    };
    let (told, there) = mpsc::channel();
    things.is_some_and(|things| tell(Deed::Take(things, told))) && there.recv_timeout(TAKE).is_ok()
}
pub fn watch_clipboard() {
    copies::WANTED.notify_one();
}
pub fn begin_copy() {}
pub fn follow_drag(_down: bool) {}
pub fn export_drag() -> bool {
    false
}
pub fn offer(_kinds: u32, _change: u32, _heard: u32) {}
pub fn clipboard_arrives() {}
pub fn provide(_change: u32, _packet: &[u8]) {}

pub fn acknowledge(_: Feedback) {
    FLOW.lock().unwrap().landed();
}
pub fn mute(_: bool) {}
/// There is only HEVC.
pub fn picture(_: i32) {}

pub fn opened_by_mirror(_pid: i32) -> bool {
    false
}
pub fn open_here(_link: &str) -> Result<()> {
    bail!("Links stay on the iPhone")
}

#[test]
fn a_broken_connection_is_worth_another_try() {
    use idevice::core_device::CoreDeviceServiceClient;
    use omaportal_session::trouble::Trouble;
    use tokio::io::{AsyncWriteExt, duplex};

    let again = |ask: Result<()>| {
        let why = run_with(async { ask }).unwrap_err().to_string();
        assert_eq!(why, GONE);
        assert!(Trouble::told("iPhone", "failed", &why).delay(9).is_some());
    };
    // The phone hangs up, before or after somebody says something.
    for listens in [false, true] {
        again(run_with(async {
            let (here, mut phone) = duplex(4096);
            match listens {
                true => phone.shutdown().await?,
                false => drop(phone),
            }
            let mut service = CoreDeviceServiceClient::new(here).await?;
            service.invoke_with_plist("", Default::default()).await?;
            Ok(())
        }));
    }
    let reset = IdeviceError::from(XpcError::HttpStreamReset);
    again(Err(reset).context("The iPhone doesn’t open this app"));
    // Everything else has to be read by somebody.
    let other = async { Err::<(), _>(IdeviceError::NotFound.into()) };
    assert_eq!(run_with(other).unwrap_err().to_string(), "not found");
}
