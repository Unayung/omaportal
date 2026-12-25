//! User-scoped control socket. The listener never waits for the Mac.
mod notifications;
mod resident;
#[cfg(test)]
mod tests;

use crate::{
    clock::boottime as now,
    connection::client::{self, Request},
    settings::{self, Machine, Machines},
};
use anyhow::{Context, Result, bail, ensure};
use resident::{Link, Op};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::Entry},
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, AtomicI32, Ordering},
    time::Duration,
};

const SERVICE: &str = "omaportal-manager.service";

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn terminate(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
    ring();
}

/// Wakes the manager when a connection has news.
static BELL: AtomicI32 = AtomicI32::new(-1);
fn ring() {
    let one = 1u64;
    // SAFETY: An eventfd takes eight bytes. Signal handlers may write, too.
    unsafe { libc::write(BELL.load(Ordering::Relaxed), (&raw const one).cast(), 8) };
}
fn hang_bell() -> Result<fs::File> {
    // SAFETY: The descriptor is new and belongs to nobody else.
    let bell = unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
        ensure!(fd >= 0, io::Error::last_os_error());
        fs::File::from_raw_fd(fd)
    };
    BELL.store(bell.as_raw_fd(), Ordering::Relaxed);
    Ok(bell)
}

// Keep the child in the foreground and own its process group, including
// ProxyCommand helpers. No ControlPersist daemon to outlive this manager.
struct Process(Child);
impl Process {
    fn spawn(cmd: &mut Command) -> Result<Self> {
        cmd.process_group(0);
        let parent = std::process::id();
        // SAFETY: only async-signal-safe syscalls after fork.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                    || libc::getppid() != parent as i32
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(Self(cmd.spawn()?))
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            unsafe {
                libc::kill(-(self.0.id() as i32), libc::SIGKILL);
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// A helper that shows what it gets told, one line of JSON at a time.
struct Listener {
    process: Process,
    pipe: UnixStream,
    told: Value,
}
impl Listener {
    fn start(helper: &mut Command) -> Result<Self> {
        let (pipe, stdin) = UnixStream::pair()?;
        pipe.set_write_timeout(Some(Duration::from_secs(1)))?;
        helper
            .stdin(Stdio::from(OwnedFd::from(stdin)))
            .stdout(Stdio::null());
        Ok(Self {
            process: Process::spawn(helper)?,
            pipe,
            told: Value::Null,
        })
    }
    fn listens(&mut self) -> bool {
        matches!(self.process.0.try_wait(), Ok(None))
    }
    /// Only what is new. Returns whether anybody listens.
    fn tell(&mut self, news: Value) -> bool {
        if self.told != news {
            if self.pipe.write_all(format!("{news}\n").as_bytes()).is_err() {
                return false;
            }
            self.told = news;
        }
        self.listens()
    }
}

fn reply(mut socket: UnixStream, kind: u8, data: &[u8]) {
    if data.len() > client::MAX {
        return;
    }
    let len = (data.len() as u32).to_be_bytes();
    let header = [kind, len[0], len[1], len[2], len[3]];
    if socket.write_all(&header).is_ok() {
        let _ = socket.write_all(data);
    }
}

// Wait for a whole, bounded local request without blocking other clients or
// the helper on a client that has connected but not finished writing.
struct Pending {
    socket: UnixStream,
    deadline: Duration,
    line: Vec<u8>,
}

impl Pending {
    fn new(socket: UnixStream) -> Result<Self> {
        client::check_peer(&socket)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            deadline: now() + Duration::from_secs(1),
            line: Vec::new(),
        })
    }

    fn read(&mut self) -> Result<Option<Request>> {
        let mut buf = [0; 1024];
        let n = self.socket.read(&mut buf)?;
        ensure!(
            n > 0 && self.line.len() + n <= buf.len(),
            "Invalid manager request"
        );
        self.line.extend_from_slice(&buf[..n]);
        if !self.line.ends_with(b"\n") {
            return Ok(None);
        }
        self.socket.set_nonblocking(false)?;
        self.socket
            .set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(Some(serde_json::from_slice(&self.line)?))
    }
}

fn readable(socket: &impl AsRawFd) -> libc::pollfd {
    libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }
}

#[derive(Default)]
struct Manager {
    saved: Machines,
    links: HashMap<String, Link>,
}

fn reconnect_targets<'a>(saved: &'a Machines, id: &str) -> Result<&'a [Machine]> {
    if id.is_empty() {
        ensure!(!saved.machines.is_empty(), "Unknown Mac");
        Ok(&saved.machines)
    } else {
        Ok(std::slice::from_ref(
            saved.by_id(id).context("Unknown Mac")?,
        ))
    }
}

impl Manager {
    fn link(&mut self, id: &str, host: &str, dir: &Path) -> Result<&Link> {
        let count = self.links.len();
        match self.links.entry(id.to_owned()) {
            Entry::Occupied(e) => Ok(e.into_mut()),
            Entry::Vacant(e) => {
                ensure!(count < 16, "Too many active Macs");
                Ok(e.insert(Link::new(host.to_owned(), dir.into())?))
            }
        }
    }

    fn refresh(&mut self) -> Result<()> {
        // On a malformed or unreadable config, retire every connection.
        let next = Machines::load().inspect_err(|_| {
            self.links.clear();
            self.saved = Machines::default();
        })?;
        if next != self.saved {
            self.links.retain(|id, link| {
                let (Some(old), Some(new)) = (self.saved.by_id(id), next.by_id(id)) else {
                    return false;
                };
                if old.host != new.host {
                    return false;
                }
                if old.settings != new.settings {
                    link.send(Op::Invalidate, None);
                }
                true
            });
            self.saved = next;
        }
        Ok(())
    }

    /// Nobody has opened anything yet, but the default Mac may have news.
    fn begin(&mut self, dir: &Path) -> Result<()> {
        self.refresh()?;
        if let Some(Machine { id, host, .. }) = self.saved.by_id(&self.saved.default).cloned() {
            self.link(&id, &host, dir)?;
        }
        Ok(())
    }

    /// The Macs whose notifications are wanted here.
    fn sources(&self) -> Vec<Value> {
        let source = |m: &Machine| {
            let link = self.links.get(&m.id)?;
            notifications::source(m, link.socket().as_deref())
        };
        self.saved.machines.iter().filter_map(source).collect()
    }

    fn summary(&self) -> Value {
        let machines: Vec<_> = self
            .saved
            .machines
            .iter()
            .map(|m| {
                let (state, reason) = match self.links.get(&m.id) {
                    Some(link) => link.state(),
                    None => ("idle", None),
                };
                let mut row = json!({ "id": m.id, "host": m.host, "state": state });
                if let Some(reason) = reason {
                    row["reason"] = reason.title().into();
                    row["hint"] = reason.hint().into();
                }
                row
            })
            .collect();
        json!({ "machines": machines, "autostart": starts_at_login() })
    }

    fn handle(&mut self, socket: UnixStream, dir: &Path, request: Request) -> Result<()> {
        let Request { op, id, host } = request;
        if op == "stop" {
            STOP.store(true, Ordering::Relaxed);
            reply(socket, b'+', &[]);
            return Ok(());
        }
        self.refresh()?;
        if op == "summary" {
            reply(socket, b'+', self.summary().to_string().as_bytes());
            return Ok(());
        }
        if op == "reconnect" {
            let targets: Vec<(String, String)> = reconnect_targets(&self.saved, &id)?
                .iter()
                .map(|m| (m.id.clone(), m.host.clone()))
                .collect();
            for (mid, mhost) in targets {
                self.link(&mid, &mhost, dir)?.send(Op::Reconnect, None);
            }
            reply(socket, b'+', &[]);
            return Ok(());
        }
        let _ = self.saved.matching(&id, &host).context("Unknown Mac")?;
        match Op::from_request(&op) {
            Some(Op::Lost) => {
                if let Some(link) = self.links.get(&id) {
                    link.send(Op::Lost, None);
                }
                reply(socket, b'+', &[]);
            }
            Some(parsed @ (Op::Path | Op::Stream)) => {
                self.link(&id, &host, dir)?.send(parsed, Some(socket));
            }
            Some(parsed) if parsed.is_metadata() => {
                self.link(&id, &host, dir)?.send(parsed, Some(socket));
            }
            _ => reply(socket, b'-', &[]),
        }
        Ok(())
    }
}

struct Endpoint(PathBuf);
impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Where systemd keeps what `systemctl enable` decided.
fn starts_at_login() -> bool {
    settings::config_home()
        .join("systemd/user/graphical-session.target.wants")
        .join(SERVICE)
        .symlink_metadata()
        .is_ok()
}

fn autostart(on: bool) -> Result<()> {
    let verb = if on { "enable" } else { "disable" };
    let done = Command::new("systemctl")
        .args(["--user", "--quiet", verb, SERVICE])
        .status()
        .context("Starting at login needs systemd")?;
    ensure!(done.success(), "Could not {verb} {SERVICE}");
    Ok(())
}

fn tray() -> Option<Listener> {
    if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("DISPLAY").is_none() {
        return None;
    }
    let program = env::current_exe().ok()?.with_file_name("omaportal-tray");
    Listener::start(Command::new(program).stderr(Stdio::null())).ok()
}

pub(crate) fn setup_dir(dir: &Path) -> Result<()> {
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
    client::private_dir(dir)
}

fn serve() -> Result<()> {
    let dir = client::directory()?;
    setup_dir(&dir)?;
    let owner = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(dir.join("manager.lock"))?;
    owner.try_lock().context("Manager already running")?;
    let path = dir.join("manager.sock");
    if path.symlink_metadata().is_ok() {
        client::socket_file(&path)?;
        fs::remove_file(&path)?;
    }
    let mut bell = hang_bell()?;
    unsafe {
        libc::umask(0o077);
        libc::signal(libc::SIGTERM, terminate as *const () as _);
        libc::signal(libc::SIGINT, terminate as *const () as _);
    }
    let listener = UnixListener::bind(&path)?;
    let _endpoint = Endpoint(path);
    listener.set_nonblocking(true)?;
    let mut tray = tray();
    let mut notifications = notifications::Helper::default();
    let shows_them = crate::sibling("omaportal-notifications");
    let mut manager = Manager::default();
    if starts_at_login() {
        let _ = manager.begin(&dir);
    }
    let mut refresh = Duration::ZERO;
    let mut pending: Vec<Pending> = vec![];
    let mut fds = Vec::with_capacity(34);
    while !STOP.load(Ordering::Relaxed) {
        if now() >= refresh {
            let _ = manager.refresh();
            refresh = now() + Duration::from_secs(1);
        }
        notifications.update(&shows_them, manager.sources());
        if tray.as_mut().is_some_and(|tray| !tray.tell(manager.summary())) {
            tray = None;
        }
        fds.clear();
        fds.extend([readable(&listener), readable(&bell)]);
        fds.extend(pending.iter().map(|p| readable(&p.socket)));
        let next = pending.iter().map(|p| p.deadline).fold(refresh, Ord::min);
        let patience = next.saturating_sub(now()).as_millis() as i32 + 1;
        // SAFETY: fds is contiguous and lives until poll returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, patience) } < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }
        if fds[1].revents != 0 {
            let _ = bell.read(&mut [0; 8]);
        }
        for i in (0..pending.len()).rev() {
            if now() >= pending[i].deadline {
                pending.swap_remove(i);
            } else if fds[i + 2].revents != 0 {
                let request = pending[i].read();
                if matches!(request, Ok(None)) {
                    continue;
                }
                let client = pending.swap_remove(i);
                if let Ok(Some(request)) = request {
                    let _ = manager.handle(client.socket, &dir, request);
                }
            }
        }
        if fds[0].revents != 0
            && let Ok((socket, _)) = listener.accept()
            && pending.len() < 32
            && let Ok(client) = Pending::new(socket)
        {
            pending.push(client);
        }
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let args: Vec<_> = env::args().skip(2).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (op, id) = match args.as_slice() {
        ["serve"] => return serve(),
        ["status", "--json"] | ["status"] => ("summary", ""),
        ["stop"] => ("stop", ""),
        ["autostart", "on"] => return autostart(true),
        ["autostart", "off"] => return autostart(false),
        ["reconnect"] => ("reconnect", ""),
        ["reconnect", "--machine", id] if !id.is_empty() && *id != "id:" => {
            ("reconnect", id.strip_prefix("id:").unwrap_or(id))
        }
        _ => bail!(
            "Usage: omaportal manager serve | status --json | reconnect [--machine ID] | autostart on|off | stop"
        ),
    };
    if op == "reconnect" {
        ensure!(client::enabled(), "Manager disabled");
        reconnect_targets(&Machines::load()?, id)?;
    }
    let socket = client::open(|| op == "reconnect").context("Omaportal manager is not running")?;
    let request = Request {
        op: op.into(),
        id: id.into(),
        host: String::new(),
    };
    let bytes = client::exchange(socket, &request, Duration::from_secs(3))?
        .context("Manager unavailable")?;
    if op == "summary" {
        println!("{}", std::str::from_utf8(&bytes)?);
    }
    Ok(())
}
