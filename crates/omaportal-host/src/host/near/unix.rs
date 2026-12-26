use anyhow::{Result, ensure};
use omaportal_proto::local::{Listener, Stream};
use std::{
    env,
    ffi::OsStr,
    fs::{self, File, Metadata},
    io,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub fn user() -> u32 {
    // SAFETY: It always succeeds.
    unsafe { libc::geteuid() }
}

/// This program for whoever asks which one it is.
pub fn program() -> io::Result<PathBuf> {
    env::current_exe()
}

pub fn private_dir(path: &Path) -> Result<()> {
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_dir() && m.uid() == user() && m.mode() & 0o077 == 0,
        "omaportal IPC directory is not private"
    );
    Ok(())
}

/// Opens a file to lock it, and makes it if there is none.
pub fn private_file(path: &Path) -> io::Result<File> {
    let mut file = File::options();
    file.create(true).truncate(false).write(true).mode(0o600);
    file.open(path)
}

/// No other file has this, not even the next one at the same place.
pub fn stamp(file: &Path) -> io::Result<String> {
    let m = file.metadata()?;
    let (device, inode) = (m.dev(), m.ino());
    let (seconds, rest) = (m.mtime(), m.mtime_nsec());
    Ok(format!("{device:x}-{inode:x}-{seconds:x}-{rest:x}"))
}

/// Whether this is what a listener leaves in its folder.
pub fn is_listener(m: &Metadata) -> bool {
    m.file_type().is_socket()
}

pub fn check_peer(socket: &Stream) -> Result<()> {
    ensure!(peer(socket)? == user(), "Wrong omaportal socket owner");
    Ok(())
}

/// The user at the other end.
#[cfg(target_os = "macos")]
fn peer(socket: &Stream) -> io::Result<u32> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: The socket is open, and both numbers outlive the call.
    match unsafe { libc::getpeereid(socket.as_raw_fd(), &mut uid, &mut gid) } {
        0 => Ok(uid),
        _ => Err(io::Error::last_os_error()),
    }
}
#[cfg(target_os = "linux")]
fn peer(socket: &Stream) -> io::Result<u32> {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = size_of_val(&peer) as libc::socklen_t;
    let into = std::ptr::from_mut(&mut peer).cast();
    let (level, name) = (libc::SOL_SOCKET, libc::SO_PEERCRED);
    // SAFETY: The socket is open, and the size is that of the place for the answer.
    match unsafe { libc::getsockopt(socket.as_raw_fd(), level, name, into, &mut size) } {
        0 => Ok(peer.uid),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Where the worker of a bridge comes in.
pub struct Door {
    listener: Listener,
    path: PathBuf,
    _folder: TempDir,
}
impl Door {
    pub fn open() -> Result<Self> {
        let folder = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        private_dir(folder.path())?;
        let path = folder.path().join("omaportal");
        let listener = Listener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            _folder: folder,
        })
    }
    /// What the worker has to know.
    pub fn sign(&self) -> &OsStr {
        self.path.as_os_str()
    }
    pub fn wait(self, patience: Duration) -> Result<Stream> {
        let start = Instant::now();
        let socket = loop {
            match self.listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    ensure!(start.elapsed() < patience, "Omaportal startup timed out");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        };
        check_peer(&socket)?;
        socket.set_nonblocking(false)?;
        Ok(socket)
    }
}

pub fn knock(sign: &str) -> Result<Stream> {
    let socket = omaportal_proto::local::connect(sign)?;
    check_peer(&socket)?;
    Ok(socket)
}

/// One system call that never waits. Whether all of it is on its way.
pub fn send_now(socket: &Stream, data: &[u8]) -> bool {
    let (start, flags) = (data.as_ptr().cast(), libc::MSG_DONTWAIT);
    // SAFETY: The socket stays open, and the bytes are borrowed until it returns.
    let sent = unsafe { libc::send(socket.as_raw_fd(), start, data.len(), flags) };
    sent == data.len() as isize
}

/// The system passes on what this process said, even after its end.
pub fn hang_up(_: &Stream) {}

/// The standard output, but without the buffer that waits for the end of a line.
pub fn output() -> io::Result<File> {
    let own: OwnedFd = io::stdout().as_fd().try_clone_to_owned()?;
    Ok(own.into())
}

#[test]
fn private_directory_rejects_links_and_shared_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("user");
    private_dir(&path)?;
    private_dir(&path)?;
    assert_eq!(path.metadata()?.mode() & 0o777, 0o700);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link)?;
    assert!(private_dir(&link).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    assert!(private_dir(&path).is_err());
    Ok(())
}
