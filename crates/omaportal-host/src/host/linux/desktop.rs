//! Finds the desktop that someone is logged in to. Whoever comes over SSH knows
//! nothing about it.
use super::super::service;
use anyhow::{Context, Result, ensure};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    os::unix::{ffi::OsStrExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Where programs of this user meet.
pub fn runtime() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR").map_or_else(
        || format!("/run/user/{}", service::user()).into(),
        PathBuf::from,
    )
}

/// A Hyprland that answers.
struct Instance {
    signature: OsString,
    process: String,
    display: String,
}

/// The one that this process belongs to, or else the newest.
fn instance(runtime: &Path, ours: Option<OsString>) -> Option<Instance> {
    let all = runtime.join("hypr");
    let answers = |signature: OsString| {
        let folder = all.join(&signature);
        UnixStream::connect(folder.join(".socket.sock")).ok()?;
        // Its process, and then the name of its Wayland socket.
        let lock = fs::read_to_string(folder.join("hyprland.lock")).ok()?;
        let mut lines = lock.lines().map(|line| line.trim().to_owned());
        let (process, display) = (lines.next()?, lines.next()?);
        (!display.is_empty()).then_some(Instance {
            signature,
            process,
            display,
        })
    };
    ours.and_then(answers).or_else(|| {
        let mut found: Vec<_> = fs::read_dir(&all)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let lock = entry.path().join("hyprland.lock").metadata().ok()?;
                Some((lock.modified().ok()?, entry.file_name()))
            })
            .collect();
        found.sort();
        found.into_iter().rev().find_map(|(_, name)| answers(name))
    })
}

/// What tells programs of this desktop where everything is and which language to use.
/// A login over SSH only has a part of it.
fn habits(process: &str) -> Vec<(OsString, OsString)> {
    let all = fs::read(format!("/proc/{process}/environ")).unwrap_or_default();
    let wanted = |name: &[u8]| {
        let starts = |start: &str| name.starts_with(start.as_bytes());
        starts("XDG_") || starts("LC_") || matches!(name, b"LANG" | b"LANGUAGE" | b"PATH")
    };
    let read = |entry: &[u8]| {
        let mut parts = entry.splitn(2, |byte| *byte == b'=');
        let (name, value) = (parts.next()?, parts.next()?);
        let own = |text: &[u8]| OsStr::from_bytes(text).to_owned();
        wanted(name).then(|| (own(name), own(value)))
    };
    all.split(|byte| *byte == 0).filter_map(read).collect()
}

const SIGNATURE: &str = "HYPRLAND_INSTANCE_SIGNATURE";
const DISPLAY: &str = "WAYLAND_DISPLAY";

/// Starts this program again as a part of that desktop, if there is one. It goes on
/// when the connection that asked for it is gone.
pub fn launch(args: &[impl AsRef<OsStr>]) -> Result<()> {
    let runtime = runtime();
    let mut command = Command::new(env::current_exe()?);
    match instance(&runtime, env::var_os(SIGNATURE)) {
        Some(found) => command
            .envs(habits(&found.process))
            .env(SIGNATURE, found.signature)
            .env(DISPLAY, found.display),
        None => command.env_remove(SIGNATURE).env_remove(DISPLAY),
    };
    let bus = runtime.join("bus");
    if env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() && bus.exists() {
        let mut address = OsString::from("unix:path=");
        address.push(bus);
        command.env("DBUS_SESSION_BUS_ADDRESS", address);
    }
    command
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("could not start Omaportal")?;
    Ok(())
}

/// Why there is nothing to see.
pub const BLIND: &str = "Nobody is logged in to Hyprland on that computer";

/// Whether `launch` found a desktop.
pub fn check() -> Result<()> {
    ensure!(env::var_os(SIGNATURE).is_some(), BLIND);
    Ok(())
}

#[test]
fn takes_over_the_habits_of_a_desktop() {
    let habits = habits("self");
    let path = env::var_os("PATH").unwrap();
    assert!(habits.contains(&("PATH".into(), path)));
    let named = |name: &str| habits.iter().any(|(known, _)| known == name);
    assert!(!named("HOME") && !named("CARGO_PKG_NAME"));
    assert!(self::habits("none").is_empty());
}

#[test]
fn finds_a_hyprland_that_answers() {
    use std::os::unix::net::UnixListener;
    let runtime = tempfile::tempdir().unwrap();
    let runtime = runtime.path();
    assert!(instance(runtime, None).is_none());
    let folder = |name: &str, lock: &str| {
        let folder = runtime.join("hypr").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("hyprland.lock"), lock).unwrap();
        folder.join(".socket.sock")
    };
    let display = |ours: Option<&str>| {
        let found = instance(runtime, ours.map(OsString::from));
        found.map(|i| (i.signature.into_string().unwrap(), i.display))
    };
    let _old = UnixListener::bind(folder("old", "12\nwayland-1\n")).unwrap();
    let is = |name: &str, display: &str| Some((name.to_owned(), display.to_owned()));
    assert_eq!(display(None), is("old", "wayland-1"));
    // One that ended without cleaning up, and one that is about to begin.
    drop(UnixListener::bind(folder("gone", "13\nwayland-2\n")).unwrap());
    let _begins = UnixListener::bind(folder("begins", "14\n")).unwrap();
    assert_eq!(display(None), is("old", "wayland-1"));
    assert_eq!(display(Some("gone")), is("old", "wayland-1"));
    let _new = UnixListener::bind(folder("new", "15\nwayland-3\n")).unwrap();
    assert_eq!(display(Some("old")), is("old", "wayland-1"));
}
