// Files that are dragged out of a Mac app. They land in the Downloads folder,
// and whatever they are dropped on gets them from there.
use super::clipboard;
use anyhow::{Context, Result};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Condvar, Mutex},
    thread,
    time::Duration,
};
use url::Url;

// The Mac gives an app half a minute without news to write what it promised.
const PATIENCE: Duration = Duration::from_secs(120);

/// A drag that left the window, until its files are here and it has ended.
#[derive(Default)]
pub struct Delivery {
    progress: Mutex<Progress>,
    news: Condvar,
}
#[derive(Default)]
struct Progress {
    // None until they are here, empty if they never will be.
    files: Option<Vec<PathBuf>>,
    // Whether they stay.
    over: Option<bool>,
}
impl Delivery {
    /// The files are here, or none if they don't come.
    pub fn arrived(&self, files: Vec<PathBuf>) {
        self.change(|p| p.files = Some(files));
        self.news.notify_all();
    }
    /// The drag has ended. The files go again if it came back to where it began.
    pub fn over(&self, stay: bool) {
        self.change(|p| p.over = Some(stay));
    }
    fn change(&self, change: impl FnOnce(&mut Progress)) {
        let mut p = self.progress.lock().unwrap();
        let settled = p.files.is_some() && p.over.is_some();
        change(&mut p);
        match (&p.files, p.over) {
            _ if settled => {}
            (Some(files), Some(true)) if !files.is_empty() => tell(files),
            (Some(files), Some(false)) => {
                for file in files {
                    let _ = fs::remove_file(file);
                }
            }
            _ => {}
        }
    }
    /// Nothing is on its way anymore.
    pub fn settled(&self) -> bool {
        self.progress.lock().unwrap().files.is_some()
    }
    /// What a window gets when they are dropped on it. Waits for the files.
    pub fn uris(&self) -> String {
        let p = self.progress.lock().unwrap();
        let (p, _) = self
            .news
            .wait_timeout_while(p, PATIENCE, |p| p.files.is_none())
            .unwrap();
        let files = p.files.iter().flatten();
        files
            .filter_map(|file| Url::from_file_path(file).ok())
            .map(|url| format!("{url}\r\n"))
            .collect()
    }
}

/// Puts the files of a packet into the Downloads folder.
pub fn save(packet: &[u8]) -> Result<Vec<PathBuf>> {
    let files = packet.strip_prefix(b"F").context("Not a file")?;
    save_in(files, &folder()?)
}
fn folder() -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").context("No home directory")?);
    let named = Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|said| String::from_utf8(said.stdout).ok())
        .map(|path| PathBuf::from(path.trim_end_matches('\n')))
        // It names the home directory if there is no such folder.
        .filter(|path| path.is_absolute() && *path != home);
    Ok(named.unwrap_or_else(|| home.join("Downloads")))
}
fn save_in(files: &[u8], folder: &Path) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(folder)?;
    let mut saved = vec![];
    for (name, data) in clipboard::unpack(files)? {
        let written = create(folder, name).and_then(|(path, mut file)| {
            saved.push(path);
            file.write_all(data)
        });
        if let Err(e) = written {
            // Nobody would look for just a part of them.
            for path in saved {
                let _ = fs::remove_file(path);
            }
            return Err(e.into());
        }
    }
    Ok(saved)
}
// Never replaces what is there. Browsers count the same way.
fn create(folder: &Path, name: &str) -> io::Result<(PathBuf, fs::File)> {
    let dot = name.rfind('.').filter(|&at| at > 0).unwrap_or(name.len());
    let (stem, extension) = name.split_at(dot);
    let mut path = folder.join(name);
    let mut count = 0;
    loop {
        match fs::File::create_new(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                count += 1;
                path = folder.join(format!("{stem} ({count}){extension}"));
            }
            result => return Ok((path, result?)),
        }
    }
}
// The notification may outlive this window.
fn tell(files: &[PathBuf]) {
    let helper = std::env::current_exe().map(|exe| exe.with_file_name("frostlight-saved"));
    match helper.and_then(|helper| {
        Command::new(helper)
            .args(files)
            .stdin(Stdio::null())
            .spawn()
    }) {
        Ok(mut child) => {
            thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("Saved {files:?}, but could not say so: {e}"),
    }
}

#[test]
fn downloads_replace_nothing() -> Result<()> {
    let root = tempfile::tempdir()?;
    let folder = root.path().join("new/Downloads");
    let packet = b"\x00\x05\x00\x00\x00\x02a.pdf12\x00\x04\x00\x00\x00\x00.git";
    for names in [
        ["a.pdf", ".git"],
        ["a (1).pdf", ".git (1)"],
        ["a (2).pdf", ".git (2)"],
    ] {
        let paths = names.map(|name| folder.join(name));
        assert_eq!(save_in(packet, &folder)?, paths);
        assert_eq!(fs::read(&paths[0])?, b"12");
    }
    assert!(save_in(b"\x00\x04\x00\x00\x00\x00../x", &folder).is_err());
    assert!(save(b"Ttext").is_err());
    // If one can't be saved, there are none.
    let long = "x".repeat(255);
    fs::write(folder.join(&long), "")?;
    let before = fs::read_dir(&folder)?.count();
    let mut files = b"\x00\x05\x00\x00\x00\x02b.pdf12\x00\xff\x00\x00\x00\x00".to_vec();
    files.extend(long.as_bytes());
    assert!(save_in(&files, &folder).is_err());
    assert_eq!(fs::read_dir(&folder)?.count(), before);
    Ok(())
}
#[test]
fn a_drop_waits_for_its_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("a b.pdf");
    fs::write(&file, "x")?;
    let delivery = std::sync::Arc::new(Delivery::default());
    let asked = thread::spawn({
        let delivery = delivery.clone();
        move || delivery.uris()
    });
    thread::sleep(Duration::from_millis(50));
    assert!(!asked.is_finished() && !delivery.settled());
    delivery.arrived(vec![file.clone()]);
    assert!(delivery.settled());
    let uris = asked.join().unwrap();
    assert!(uris.starts_with("file:///") && uris.ends_with("/a%20b.pdf\r\n"));
    // Brought back, so nobody wanted it. Later news change nothing.
    delivery.over(false);
    assert!(!file.exists());
    fs::write(&file, "y")?;
    delivery.over(false);
    assert!(file.exists());
    let nothing = Delivery::default();
    nothing.arrived(vec![]);
    nothing.over(true);
    assert_eq!(nothing.uris(), "");
    Ok(())
}
