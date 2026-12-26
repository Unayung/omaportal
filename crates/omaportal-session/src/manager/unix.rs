//! Where the manager and the viewers meet, and who may be there.
use crate::system;
use anyhow::{Context, Result, ensure};
use omaportal_proto::local::Stream;
use std::{
    fs, io,
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

/// How long the name of a socket can be, with the zero at its end.
pub const ROOM: usize =
    size_of::<libc::sockaddr_un>() - std::mem::offset_of!(libc::sockaddr_un, sun_path);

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

pub fn check_peer(socket: &Stream) -> Result<()> {
    let user = system::peer(socket)?;
    ensure!(user == unsafe { libc::geteuid() }, "Wrong Omaportal peer");
    Ok(())
}

// A full Unix listen backlog can otherwise block even a recovery hint.
pub fn connect(dir: &Path) -> Result<Stream> {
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
    let socket = Stream::from(system::socket()?);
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

/// Limits how long each read can take. macOS refuses that once the other end has
/// hung up. By then nothing has to wait, and what has arrived can still be read.
pub fn limit_reads(socket: &Stream, patience: Option<Duration>) -> io::Result<()> {
    match socket.set_read_timeout(patience) {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        done => done,
    }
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
