//! One worker serializes a computer's resident protocol, heartbeat and cache.
//! Stream bytes always use separate ssh processes and SSH channels.
use super::{Process, now, reply, ring};
use crate::connection::{client, transport};
use crate::helper::Said;
use crate::settings::Machine;
use crate::trouble::{Kind, Trouble};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const SECOND: Duration = Duration::from_secs(1);
const HEARTBEAT: Duration = Duration::from_secs(10);
const BANNER: &[u8] = b"OMAPORTAL-RESIDENT 1\n";
const CACHE_LIMIT: usize = 8 * 1024 * 1024;

// Reconnect must be able to interrupt a blocked metadata read, even if
// the bounded job queue is full. The queued job also wakes an idle worker.
#[derive(Default)]
struct Signals {
    stop: AtomicBool,
    reconnect: AtomicBool,
}

impl Signals {
    fn check(&self, deadline: Duration) -> Result<()> {
        ensure!(
            !self.stop.load(Ordering::Relaxed) && !self.reconnect.load(Ordering::Relaxed),
            "Resident interrupted"
        );
        ensure!(now() < deadline, "Resident timed out");
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
enum State {
    #[default]
    Connecting,
    /// With the socket for further channels.
    Connected(PathBuf),
    Idle,
    /// Also while trying again, so that the reason stays readable.
    Offline(Trouble),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Op {
    #[default]
    Tick,
    Stop,
    Reconnect,
    Invalidate,
    Lost,
    Path,
    Stream,
    Status,
    Targets,
    Catalog,
}

impl Op {
    pub(super) fn from_request(s: &str) -> Option<Self> {
        match s {
            "lost" => Some(Self::Lost),
            "path" => Some(Self::Path),
            "stream" => Some(Self::Stream),
            "status" => Some(Self::Status),
            "targets" => Some(Self::Targets),
            "catalog" => Some(Self::Catalog),
            _ => None,
        }
    }
    pub(super) fn is_metadata(self) -> bool {
        matches!(self, Self::Status | Self::Targets | Self::Catalog)
    }
    fn wire(self) -> Option<&'static str> {
        match self {
            Self::Status => Some("status"),
            Self::Targets => Some("targets"),
            Self::Catalog => Some("catalog"),
            _ => None,
        }
    }
}

struct Master {
    child: Process,
    socket: UnixStream,
    dir: tempfile::TempDir,
    inode: u64,
    verified: Duration,
    cache: HashMap<Op, (Duration, Vec<u8>)>,
}

// Socket timeouts alone don't bound a peer that trickles a partial frame.
// CLOCK_BOOTTIME counts suspend time, unlike Instant on Linux.
fn read(
    socket: &mut UnixStream,
    mut bytes: &mut [u8],
    deadline: Duration,
    signals: &Signals,
) -> Result<()> {
    while !bytes.is_empty() {
        signals.check(deadline)?;
        match socket.read(bytes) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
            Ok(n) => bytes = &mut bytes[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    // A read started before suspend can return the last bytes after its deadline.
    signals.check(deadline)
}

impl Master {
    // A bridge that returns an ordinary command failure before the greeting
    // predates resident support. ssh transport errors use exit code 255.
    fn connect(machine: &Machine, root: &Path, signals: &Signals) -> Result<Option<Self>> {
        let host = &machine.host;
        let dir = tempfile::Builder::new()
            .prefix("m")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(root)?;
        let path = dir.path().join("s");
        // OpenSSH publishes ControlPath via a temporary random suffix.
        ensure!(
            path.as_os_str().len() + 17 < client::ROOM,
            "ControlPath too long"
        );
        let (mut socket, remote) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_millis(150)))?;
        socket.set_write_timeout(Some(SECOND))?;
        let mut child = Process::spawn(
            transport(host, Some(&path), true)
                .arg(machine.bridge("resident"))
                .stdin(Stdio::from(OwnedFd::from(remote.try_clone()?)))
                .stdout(Stdio::from(OwnedFd::from(remote)))
                .stderr(Stdio::piped()),
        )?;
        let said = Said::listen(child.0.stderr.take().unwrap(), false);
        let mut banner = [0; BANNER.len()];
        if let Err(e) = read(&mut socket, &mut banner, now() + 7 * SECOND, signals) {
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::UnexpectedEof)
            {
                for _ in 0..10 {
                    let Some(status) = child.0.try_wait()? else {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    return match (
                        status.code(),
                        Trouble::ssh(host, status.code(), &said.text()),
                    ) {
                        (Some(126 | 127 | 255), Some(trouble)) => Err(trouble.into()),
                        (None | Some(255), _) => Err(e),
                        _ => Ok(None),
                    };
                }
            }
            return Err(e);
        }
        if banner != BANNER {
            return Ok(None);
        }
        let inode = client::socket_file(&path)?;
        let mut master = Self {
            child,
            socket,
            dir,
            inode,
            verified: Duration::ZERO,
            cache: HashMap::new(),
        };
        master.ping(signals)?;
        Ok(Some(master))
    }

    fn request(&mut self, op: &str, signals: &Signals) -> Result<Vec<u8>> {
        ensure!(
            client::metadata(op) || op == "ping",
            "Invalid resident query"
        );
        let ping = op == "ping";
        let deadline = now() + if ping { 3 } else { 12 } * SECOND;
        writeln!(self.socket, "{op}")?;
        let mut header = [0; 4];
        read(&mut self.socket, &mut header, deadline, signals)?;
        let size = u32::from_be_bytes(header) as usize;
        ensure!(
            size <= client::MAX && (!ping || size == 5),
            "Invalid resident frame"
        );
        let mut bytes = vec![0; size];
        read(&mut self.socket, &mut bytes, deadline, signals)?;
        self.verified = now();
        Ok(bytes)
    }

    fn ping(&mut self, signals: &Signals) -> Result<()> {
        ensure!(
            self.request("ping", signals)? == b"PONG\n",
            "Resident ping failed"
        );
        Ok(())
    }

    fn check(&mut self, op: Op, signals: &Signals) -> Result<()> {
        let path = self.dir.path().join("s");
        ensure!(
            self.child.0.try_wait()?.is_none() && client::socket_file(&path)? == self.inode,
            "Master exited or replaced"
        );
        let age = now().saturating_sub(self.verified);
        if age >= HEARTBEAT
            || op == Op::Lost
            || (matches!(op, Op::Path | Op::Stream) && age >= SECOND)
        {
            self.ping(signals)?;
        }
        Ok(())
    }

    fn respond(&mut self, op: Op, socket: UnixStream, signals: &Signals) -> Result<()> {
        if matches!(op, Op::Stream | Op::Path) {
            let name = self.dir.path().file_name().unwrap().as_encoded_bytes();
            reply(socket, b'+', name);
        } else if let Some((_, bytes)) = self.cache.get(&op) {
            reply(socket, b'+', bytes);
        } else if let Some(wire) = op.wire() {
            let bytes = self.request(wire, signals)?;
            reply(socket, b'+', &bytes);
            if !bytes.starts_with(b"ERROR ") && bytes.len() <= CACHE_LIMIT {
                let ttl = if op == Op::Catalog {
                    SECOND
                } else {
                    SECOND / 2
                };
                if self.cache.values().map(|(_, b)| b.len()).sum::<usize>() + bytes.len()
                    > CACHE_LIMIT
                {
                    self.cache.clear();
                }
                self.cache.insert(op, (self.verified + ttl, bytes));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Job {
    op: Op,
    socket: Option<UnixStream>,
}

pub struct Link {
    tx: SyncSender<Job>,
    state: Arc<Mutex<State>>,
    signals: Arc<Signals>,
    thread: Option<JoinHandle<()>>,
}

impl Link {
    pub fn new(machine: Machine, dir: PathBuf) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(24);
        let state = Arc::<Mutex<State>>::default();
        let signals = Arc::<Signals>::default();
        let (s, cancel) = (state.clone(), signals.clone());
        let worker = thread::Builder::new().spawn(move || run(&machine, &dir, &s, &cancel, rx))?;
        Ok(Self {
            tx,
            state,
            signals,
            thread: Some(worker),
        })
    }
    pub fn state(&self) -> (&'static str, Option<Trouble>) {
        match &*self.state.lock().unwrap() {
            State::Connecting => ("connecting", None),
            State::Connected(_) => ("connected", None),
            State::Idle => ("idle", None),
            State::Offline(reason) => ("offline", Some(reason.clone())),
        }
    }
    pub fn socket(&self) -> Option<PathBuf> {
        match &*self.state.lock().unwrap() {
            State::Connected(path) => Some(path.clone()),
            _ => None,
        }
    }
    pub fn send(&self, op: Op, socket: Option<UnixStream>) {
        if op == Op::Reconnect {
            self.signals.reconnect.store(true, Ordering::Relaxed);
        }
        if let Err(mpsc::TrySendError::Full(err) | mpsc::TrySendError::Disconnected(err)) =
            self.tx.try_send(Job { op, socket })
            && let Some(socket) = err.socket
        {
            reply(socket, b'-', &[]);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.signals.stop.store(true, Ordering::Relaxed);
        self.send(Op::Stop, None);
        let _ = self.thread.take().unwrap().join();
    }
}

fn run(machine: &Machine, root: &Path, state: &Mutex<State>, signals: &Signals, rx: Receiver<Job>) {
    let host = &machine.host;
    let show = |next| {
        *state.lock().unwrap() = next;
        ring();
    };
    let mut master: Option<Master> = None;
    let mut retry = Some(Duration::ZERO);
    let mut delay = SECOND;
    while !signals.stop.load(Ordering::Relaxed) {
        let next = retry.filter(|_| master.is_none());
        let patience = next.map_or(SECOND, |at| at.saturating_sub(now()).min(SECOND));
        let Job { op, socket } = rx.recv_timeout(patience).unwrap_or_default();
        if signals.stop.load(Ordering::Relaxed) {
            break;
        }
        if signals.reconnect.swap(false, Ordering::Relaxed) {
            master = None;
            retry = Some(Duration::ZERO);
            delay = SECOND;
            show(State::Connecting);
        }
        if master.is_none() && retry.is_some_and(|at| now() >= at) {
            match Master::connect(machine, root, signals) {
                Ok(Some(m)) => {
                    show(State::Connected(m.dir.path().join("s")));
                    master = Some(m);
                    delay = SECOND;
                }
                Ok(None) => {
                    retry = None;
                    show(State::Idle);
                }
                Err(e) => {
                    retry = Some(now() + delay);
                    delay = (delay * 2).min(60 * SECOND);
                    let silent = || Trouble::new(Kind::Silent, host, "");
                    let reason = e.downcast_ref().cloned().unwrap_or_else(silent);
                    show(State::Offline(reason));
                }
            }
        }
        let Some(m) = master.as_mut() else {
            if let Some(socket) = socket {
                reply(socket, b'-', &[]);
            }
            continue;
        };
        if matches!(op, Op::Stream | Op::Lost | Op::Invalidate) {
            m.cache.clear();
        }
        let healthy = m.check(op, signals).and_then(|_| {
            m.cache.retain(|_, (until, _)| *until > now());
            if let Some(socket) = socket {
                m.respond(op, socket, signals)?;
            }
            Ok(())
        });
        if healthy.is_err() {
            master = None;
            retry = Some(now() + SECOND);
            show(State::Offline(Trouble::new(Kind::Dropped, host, "")));
        }
    }
}
