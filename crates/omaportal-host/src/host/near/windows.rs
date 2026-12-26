use super::super::service;
use anyhow::{Context, Result, bail, ensure};
use omaportal_proto::local::Stream;
use std::{
    env,
    ffi::OsStr,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener},
    os::windows::{
        fs::MetadataExt,
        io::{AsHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempPath;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

/// What SSH starts. The same program has another name on the desktop, where a console would
/// be in the way.
pub const BRIDGE: &str = "omaportal-host.exe";
pub const WORKER: &str = "omaportal-share.exe";

/// This program for whoever asks which one it is.
pub fn program() -> io::Result<PathBuf> {
    let own = env::current_exe()?;
    let bridge = own.with_file_name(BRIDGE);
    Ok(if bridge.is_file() { bridge } else { own })
}

/// It is in a folder of the user's own, so it is private, too.
pub fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    let folder = path.symlink_metadata()?.is_dir();
    ensure!(folder, "omaportal IPC directory is not private");
    Ok(())
}

/// Opens a file to lock it, and makes it if there is none.
pub fn private_file(path: &Path) -> io::Result<File> {
    let mut file = File::options();
    file.create(true).truncate(false).write(true).open(path)
}

/// No other file has this, not even the next one at the same place.
pub fn stamp(file: &Path) -> io::Result<String> {
    let m = file.metadata()?;
    let (created, written) = (m.creation_time(), m.last_write_time());
    Ok(format!("{created:x}-{written:x}-{:x}", m.file_size()))
}

/// Whether this is what a listener leaves in its folder.
pub fn is_listener(m: &Metadata) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    !m.is_dir() && m.file_attributes() & REPARSE_POINT != 0
}

/// Nobody else gets into the folder that a listener is in.
pub fn check_peer(_: &Stream) -> Result<()> {
    Ok(())
}

/// Where the worker of a bridge comes in. It is on the loopback network, since Windows'
/// other sockets lose hang-ups. Everybody on this computer gets there, so both ends say
/// a word that only this user can read.
pub struct Door {
    listener: TcpListener,
    words: [String; 2],
    note: TempPath,
}
impl Door {
    pub fn open() -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let words = [word()?, word()?];
        let mut note = tempfile::Builder::new()
            .prefix("door-")
            .tempfile_in(service::folder()?)?;
        write!(note, "{port} {} {}", words[0], words[1])?;
        Ok(Self {
            listener,
            words,
            note: note.into_temp_path(),
        })
    }
    /// What the worker has to know.
    pub fn sign(&self) -> &OsStr {
        self.note.as_os_str()
    }
    pub fn wait(self, patience: Duration) -> Result<Stream> {
        let start = Instant::now();
        while start.elapsed() < patience {
            match self.listener.accept() {
                // Whoever doesn't know the word was only curious.
                Ok((caller, _)) => {
                    if let Ok(line) = self.admit(caller) {
                        return Ok(line);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        }
        bail!("Omaportal startup timed out")
    }
    fn admit(&self, mut line: Stream) -> Result<Stream> {
        line.set_nonblocking(false)?;
        line.set_nodelay(true)?;
        hear(&mut line, &self.words[0], Duration::from_secs(2))?;
        line.write_all(self.words[1].as_bytes())?;
        Ok(line)
    }
}

pub fn knock(sign: &str) -> Result<Stream> {
    let note = fs::read_to_string(sign)?;
    let mut parts = note.split(' ');
    let mut part = || parts.next().context("Incomplete invitation");
    let (port, ours, theirs) = (part()?.parse()?, part()?, part()?);
    let mut line = Stream::connect((Ipv4Addr::LOCALHOST, port))?;
    line.set_nodelay(true)?;
    line.write_all(ours.as_bytes())?;
    // Somebody curious may come first.
    hear(&mut line, theirs, Duration::from_secs(10))?;
    Ok(line)
}

/// Somebody else could send it byte by byte, to keep us busy.
fn hear(line: &mut Stream, word: &str, patience: Duration) -> Result<()> {
    let start = Instant::now();
    let mut said = vec![0; word.len()];
    let mut heard = 0;
    while heard < said.len() {
        let left = patience.saturating_sub(start.elapsed());
        ensure!(!left.is_zero(), "No word");
        line.set_read_timeout(Some(left))?;
        let more = line.read(&mut said[heard..])?;
        ensure!(more > 0, "No word");
        heard += more;
    }
    ensure!(said == word.as_bytes(), "Wrong word");
    line.set_read_timeout(None)?;
    Ok(())
}

/// One that nobody can guess.
pub fn word() -> Result<String> {
    let mut bytes = [0; 32];
    // SAFETY: It fills exactly these.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether all of it is on its way. There is room for it, unless the viewer stopped to
/// listen. Then this gives up as soon as every other write does.
pub fn send_now(socket: &Stream, data: &[u8]) -> bool {
    let mut socket = socket;
    socket.write_all(data).is_ok()
}

/// The end of a line, just before that of this process. Windows would forget what is still on
/// its way as soon as there is something that nobody read here.
pub fn hang_up(mut line: &Stream) {
    let patience = Duration::from_millis(300);
    let begin = Instant::now();
    let _ = line.shutdown(Shutdown::Write);
    let _ = line.set_read_timeout(Some(patience));
    while begin.elapsed() < patience && matches!(line.read(&mut [0; 4096]), Ok(1..)) {}
}

/// The standard output, but without the buffer that waits for the end of a line.
pub fn output() -> io::Result<File> {
    let own: OwnedHandle = io::stdout().as_handle().try_clone_to_owned()?;
    Ok(own.into())
}

#[test]
fn strangers_stay_outside() {
    let door = Door::open().unwrap();
    let note = fs::read_to_string(door.sign()).unwrap();
    let port: u16 = note.split(' ').next().unwrap().parse().unwrap();
    let sign = door.sign().to_str().unwrap().to_owned();
    let callers = thread::spawn(move || {
        let mut slow = Stream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let begin = Instant::now();
        while slow.write_all(b"0").is_ok() && begin.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(100));
        }
        assert!(begin.elapsed() < Duration::from_secs(4));
        let mut stranger = Stream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stranger.write_all(&[b'0'; 64]).unwrap();
        // Nobody answers, and the line is dead.
        assert!(!matches!(stranger.read(&mut [0]), Ok(1..)));
        knock(&sign).unwrap()
    });
    door.wait(Duration::from_secs(10)).unwrap();
    callers.join().unwrap();
}

#[test]
fn the_last_words_arrive() {
    let door = Door::open().unwrap();
    let sign = door.sign().to_str().unwrap().to_owned();
    let worker = thread::spawn(move || {
        let mut line = knock(&sign).unwrap();
        thread::sleep(Duration::from_millis(50));
        line.write_all(&[7; 100_000]).unwrap();
        hang_up(&line);
    });
    let mut line = door.wait(Duration::from_secs(5)).unwrap();
    line.write_all(b"nobody reads this").unwrap();
    thread::sleep(Duration::from_millis(150));
    let mut all = vec![];
    line.read_to_end(&mut all).unwrap();
    assert_eq!(all.len(), 100_000);
    drop(line);
    worker.join().unwrap();
}

#[test]
fn a_listener_is_no_file() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("listener");
    let _listener = omaportal_proto::local::Listener::bind(&path)?;
    assert!(is_listener(&path.symlink_metadata()?));
    let file = folder.path().join("file");
    fs::write(&file, "")?;
    assert!(!is_listener(&file.symlink_metadata()?));
    assert!(!is_listener(&folder.path().symlink_metadata()?));
    Ok(())
}
