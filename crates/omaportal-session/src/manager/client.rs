//! How the viewer and the launcher talk to the manager.
use crate::{
    settings::{Machine, Machines},
    system,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const MAX: usize = 32 * 1024 * 1024;
/// How long the name of a socket can be, with the zero at its end.
pub const ROOM: usize =
    size_of::<libc::sockaddr_un>() - std::mem::offset_of!(libc::sockaddr_un, sun_path);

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

pub fn private_dir(path: &Path) -> Result<()> {
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0,
        "Unsafe Omaportal runtime directory"
    );
    Ok(())
}

/// Makes it if there is none.
pub fn setup_dir(dir: &Path) -> Result<()> {
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    // Older metric writers created this directory with the default umask.
    // Tighten only an owned, non-writable-by-others directory, by fd.
    let fd = fs::File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let m = fd.metadata()?;
    ensure!(
        m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o022 == 0,
        "Unsafe manager directory"
    );
    if m.mode() & 0o077 != 0 {
        fd.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    private_dir(dir)
}

pub fn directory() -> Result<PathBuf> {
    let root = crate::settings::runtime().context("Missing runtime directory")?;
    // ssh expands tokens in ControlPath even when specified with -S.
    ensure!(
        root.canonicalize()? == root
            && !root
                .to_str()
                .context("Invalid runtime directory")?
                .contains(['%', '$', '\n', '\r']),
        "Invalid runtime directory"
    );
    private_dir(&root)?;
    Ok(root.join("omaportal"))
}

pub fn socket_file(path: &Path) -> Result<u64> {
    let m = path.symlink_metadata()?;
    ensure!(
        m.file_type().is_socket() && m.uid() == unsafe { libc::geteuid() },
        "Invalid Omaportal socket"
    );
    Ok(m.ino())
}

pub fn check_peer(socket: &UnixStream) -> Result<()> {
    let user = system::peer(socket)?;
    ensure!(user == unsafe { libc::geteuid() }, "Wrong Omaportal peer");
    Ok(())
}

// A full Unix listen backlog can otherwise block even a recovery hint.
fn connect(dir: &Path) -> Result<UnixStream> {
    let path = dir.join("manager.sock");
    socket_file(&path)?;
    private_dir(dir)?;
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as _;
    ensure!(bytes.len() < addr.sun_path.len(), "Manager path too long");
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *src as _;
    }
    let socket = UnixStream::from(system::socket()?);
    // SAFETY: sockaddr_un is initialized and NUL terminated.
    if unsafe {
        let size = size_of_val(&addr) as _;
        libc::connect(socket.as_raw_fd(), (&raw const addr).cast(), size)
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    check_peer(&socket)?;
    Ok(socket)
}

// Probe first, including on non-systemd desktops with a foreground manager.
// Only an absent or stale socket justifies checking whether we can autostart.
pub fn open(autostart: impl FnOnce() -> bool) -> Result<UnixStream> {
    let dir = directory()?;
    match connect(&dir) {
        Err(e)
            if e.downcast_ref::<io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                )
            }) && autostart() =>
        {
            system::start_manager(|| connect(&dir))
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

fn prepare(machine: &Machine, op: &str) -> Option<(UnixStream, Request)> {
    if !enabled() || machine.id.is_empty() || !super::destination(&machine.host) {
        return None;
    }
    let socket = open(|| {
        Machines::load().is_ok_and(|saved| saved.matching(&machine.id, &machine.host).is_some())
    })
    .ok()?;
    Some((socket, Request::for_machine(machine, op)))
}

/// Limits how long each read can take. macOS refuses that once the other end has
/// hung up. By then nothing has to wait, and what has arrived can still be read.
pub fn limit_reads(socket: &UnixStream, patience: Option<Duration>) -> io::Result<()> {
    match socket.set_read_timeout(patience) {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        done => done,
    }
}

pub fn exchange(
    mut socket: UnixStream,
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
    let (ours, mut theirs) = UnixStream::pair()?;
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

    let (ours, theirs) = UnixStream::pair()?;
    drop(theirs);
    limit_reads(&ours, Some(patience))?;
    assert_eq!((&ours).read(&mut [0])?, 0);
    assert!(limit_reads(&ours, Some(Duration::ZERO)).is_err());
    Ok(())
}

#[test]
fn upgrade_owned_runtime_directory_only() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("omaportal");
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&dir, &link)?;
    assert!(setup_dir(&link).is_err());
    assert_eq!(dir.metadata()?.mode() & 0o777, 0o755);
    setup_dir(&dir)?;
    assert_eq!(dir.metadata()?.mode() & 0o777, 0o700);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o777))?;
    assert!(setup_dir(&dir).is_err());
    Ok(())
}
