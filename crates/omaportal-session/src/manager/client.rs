//! How the viewer and the launcher talk to the manager.
use crate::{
    settings::{Machine, Machines},
    system,
};
use anyhow::{Result, bail, ensure};
use omaportal_proto::local::Stream;
use serde::{Deserialize, Serialize};
use std::{
    env,
    io::{self, Read, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod place;
pub use place::{ROOM, check_peer, directory, limit_reads, private_dir, setup_dir, socket_file};

pub const MAX: usize = 32 * 1024 * 1024;

/// For a program that nobody needs without the one that starts it.
pub use crate::system::end_with_us;
/// Whether the manager starts when the user logs in, and how to change that.
pub use crate::system::{start_at_login, starts_at_login};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub op: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub host: String,
}

pub fn metadata(op: &str) -> bool {
    matches!(op, "catalog" | "targets" | "status")
}

// Probe first, including on non-systemd desktops with a foreground manager.
// Only an absent or stale socket justifies checking whether we can autostart.
pub fn open(autostart: impl FnOnce() -> bool) -> Result<Stream> {
    let dir = directory()?;
    match place::connect(&dir) {
        Err(e)
            if e.downcast_ref::<io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                )
            }) && autostart() =>
        {
            system::start_manager(|| place::connect(&dir))
        }
        other => other,
    }
}

pub fn enabled() -> bool {
    env::var_os("OMAPORTAL_MANAGER").as_deref() != Some("0".as_ref())
}

impl Request {
    fn for_machine(machine: &Machine, op: &str) -> Self {
        Self {
            op: op.into(),
            id: machine.id.clone(),
            host: machine.host.clone(),
        }
    }

    fn line(&self) -> Result<Vec<u8>> {
        let mut line = serde_json::to_vec(self)?;
        line.push(b'\n');
        Ok(line)
    }
}

fn prepare(machine: &Machine, op: &str) -> Option<(Stream, Request)> {
    if !enabled() || machine.id.is_empty() || !super::destination(&machine.host) {
        return None;
    }
    let socket = open(|| {
        Machines::load().is_ok_and(|saved| saved.matching(&machine.id, &machine.host).is_some())
    })
    .ok()?;
    Some((socket, Request::for_machine(machine, op)))
}

pub fn exchange(
    mut socket: Stream,
    request: &Request,
    timeout: Duration,
) -> Result<Option<Vec<u8>>> {
    socket.set_nonblocking(false)?;
    socket.set_write_timeout(Some(Duration::from_millis(250)))?;
    socket.write_all(&request.line()?)?;
    let deadline = Instant::now() + timeout;
    let mut read = |mut buf: &mut [u8]| -> Result<()> {
        while !buf.is_empty() {
            limit_reads(
                &socket,
                Some(deadline.saturating_duration_since(Instant::now())),
            )?;
            let n = socket.read(buf)?;
            ensure!(n > 0, "Manager disconnected");
            buf = &mut buf[n..];
        }
        Ok(())
    };
    let mut header = [0; 5];
    read(&mut header)?;
    let size = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
    ensure!(size <= MAX, "Oversized manager reply");
    let mut data = vec![0; size];
    read(&mut data)?;
    match header[0] {
        b'+' => Ok(Some(data)),
        b'-' if size == 0 => Ok(None),
        b'!' => bail!("{}", String::from_utf8_lossy(&data).trim()),
        _ => bail!("Unknown manager reply"),
    }
}

pub fn query(m: &Machine, op: &str) -> Option<Vec<u8>> {
    let (socket, request) = prepare(m, op)?;
    exchange(socket, &request, Duration::from_secs(15)).ok()?
}

pub fn path(m: &Machine, stream: bool) -> Option<PathBuf> {
    let (socket, request) = prepare(m, if stream { "stream" } else { "path" })?;
    let bytes = exchange(socket, &request, Duration::from_millis(450)).ok()??;
    // The manager returns only a random directory name, never an arbitrary path.
    let name = std::str::from_utf8(&bytes).ok()?;
    if !name.starts_with('m') || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let dir = directory().ok()?.join(name);
    private_dir(&dir).ok()?;
    let path = dir.join("s");
    socket_file(&path).ok()?;
    Some(path)
}

pub fn lost(m: &Machine) {
    if enabled()
        && !m.id.is_empty()
        && let Ok(mut socket) = open(|| false)
        && let Ok(line) = Request::for_machine(m, "lost").line()
    {
        let _ = socket.write(&line);
    }
}

#[test]
fn a_reply_counts_even_if_the_manager_hangs_up() -> Result<()> {
    let (ours, mut theirs) = omaportal_proto::local::pair()?;
    theirs.write_all(b"+\0\0\0\x04done")?;
    let request = Request::for_machine(&Machine::default(), "status");
    let (sent, line) = (theirs.try_clone()?, request.line()?);
    let manager = std::thread::spawn(move || {
        let mut heard = vec![0; line.len()];
        (&sent).read_exact(&mut heard).map(|_| heard == line)
    });
    drop(theirs);
    let patience = Duration::from_secs(5);
    assert_eq!(
        exchange(ours, &request, patience)?.as_deref(),
        Some(&b"done"[..])
    );
    assert!(manager.join().unwrap()?);

    let (ours, theirs) = omaportal_proto::local::pair()?;
    drop(theirs);
    limit_reads(&ours, Some(patience))?;
    assert_eq!((&ours).read(&mut [0])?, 0);
    assert!(limit_reads(&ours, Some(Duration::ZERO)).is_err());
    Ok(())
}
