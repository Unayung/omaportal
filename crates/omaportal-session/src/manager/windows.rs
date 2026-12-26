//! Where the manager and the viewers meet. Only this user gets into that folder.
use anyhow::{Context, Result, ensure};
use omaportal_proto::local::{self, Stream};
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

/// How long the name of a socket can be, with the zero at its end.
pub const ROOM: usize = 108;

pub fn private_dir(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "Unsafe Omaportal runtime directory"
    );
    Ok(())
}

/// Makes it if there is none.
pub fn setup_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    private_dir(dir)
}

pub fn directory() -> Result<PathBuf> {
    let root = crate::settings::runtime().context("Missing runtime directory")?;
    private_dir(&root)?;
    Ok(root.join("omaportal"))
}

pub fn socket_file(path: &Path) -> Result<u64> {
    const SOCKET: u32 = 0x400;
    let m = path.symlink_metadata()?;
    // As other things that are neither files nor folders.
    ensure!(
        m.file_attributes() & SOCKET != 0 && !m.is_symlink() && !m.is_dir(),
        "Invalid Omaportal socket"
    );
    Ok(m.creation_time())
}

pub fn check_peer(_: &Stream) -> Result<()> {
    Ok(())
}

pub fn connect(dir: &Path) -> Result<Stream> {
    let path = dir.join("manager.sock");
    socket_file(&path)?;
    Ok(local::connect(path)?)
}

/// Limits how long each read can take.
pub fn limit_reads(socket: &Stream, patience: Option<Duration>) -> io::Result<()> {
    socket.set_read_timeout(patience)
}
