//! What it takes on Windows. Its server for SSH isn't there before somebody asks for it.
use crate::settings;
use crate::setup::{
    terminal::{Said, agree, converse, hear},
    windows::quoted,
};
use anyhow::{Result, ensure};
use std::{env, io, process::Command};

/// What the SSH server shows to others, in its short form. Only administrators can read its
/// file, but it tells everybody who asks.
pub fn host_key() -> io::Result<Said> {
    let key = hear(Command::new("ssh-keyscan.exe").args(["-t", "ed25519", "127.0.0.1"]))?;
    let mut short = Command::new("ssh-keygen.exe");
    converse(short.args(["-lf", "-"]), key.out.as_slice(), |_| {})
}

pub fn elsewhere() -> Result<bool> {
    Ok(false)
}

/// What setup does on other computers with Windows is also here, as a file of its own.
fn step(words: &[&str]) -> Command {
    let mut run = Command::new("powershell.exe");
    run.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
    run.arg(settings::resources().join("windows-setup.ps1"));
    run.args(words);
    run
}

fn run(step: &mut Command) -> Result<Said> {
    let said = hear(step)?;
    ensure!(said.status.success(), "{}", said.reason());
    Ok(said)
}

/// In a window of its own, after Windows has asked whether that is alright.
fn as_administrator(words: &[&str]) -> Result<()> {
    let step = step(words);
    let words = step
        .get_args()
        .map(|word| format!("\"{}\"", word.to_string_lossy()));
    let words = words.collect::<Vec<_>>().join(" ");
    let script = format!(
        "try {{ exit (Start-Process powershell.exe -Verb RunAs -Wait -PassThru -ErrorAction Stop \
         -ArgumentList {}).ExitCode }} catch {{ exit 1 }}",
        quoted(&format!("{words} -Window"))
    );
    let said = hear(Command::new("powershell.exe").args(["-NoProfile", "-Command", &script]))?;
    ensure!(
        said.status.success(),
        "Windows didn't do that. Repeat this to try again."
    );
    Ok(())
}

/// Whether there is something to share.
pub fn desktop() -> Result<()> {
    let host = settings::program("omaportal-host");
    let said = hear(Command::new(host).args(["--bridge", "status"]));
    ensure!(
        said.is_ok_and(|said| said.status.success()),
        "The installed files are incomplete. Install Omaportal on this computer again."
    );
    Ok(())
}

pub fn turn_on() -> Result<()> {
    println!(
        "SSH is off on this computer. The others need it to get in. Windows has its own server for \
         that,\nwhich starts by itself from then on. It lets in everybody who has an account with a \
         password here,\nor a key that you accept.\n"
    );
    ensure!(
        agree("Turn it on now? Windows asks for your permission."),
        "Nothing has changed."
    );
    as_administrator(&["serve"])
}

/// Lets in another computer, for those who have no password here.
pub fn accept(key: &str) -> Result<()> {
    let starts = |start: &&str| key.starts_with(start);
    ensure!(
        ["ssh-", "ecdsa-", "sk-"].iter().any(starts)
            && key.split_whitespace().nth(1).is_some()
            && !key.contains('"'),
        "This isn't the key of a computer. It begins with ssh-ed25519."
    );
    // They share one list, which only an administrator can change.
    let groups = hear(Command::new("whoami.exe").args(["/groups", "/fo", "csv"]))?.text();
    if groups.contains("S-1-5-32-544") {
        as_administrator(&["accept", key])?;
    } else {
        run(&mut step(&["accept", key]))?;
    }
    println!("The computer with this key can sign in now.");
    Ok(())
}

pub fn user() -> String {
    env::var("USERNAME").unwrap_or_else(|_| "USER".into())
}

/// Its name and its addresses in their networks, the best one first. Also what else others
/// need to get here.
pub fn places() -> Result<(Vec<String>, String)> {
    let said = run(&mut step(&["places"]))?.text();
    // It would get the passwords of everybody who signs in.
    ensure!(
        said.lines().any(|line| line == "server=on"),
        "Something else answers here in place of the SSH server of Windows. Turn that off, then \
         repeat this."
    );
    let named = |word: &str| -> Vec<&str> {
        let facts = said.lines().filter_map(|line| line.split_once('='));
        facts.filter(|(w, _)| *w == word).map(|(_, v)| v).collect()
    };
    let mut places: Vec<_> = named("address").into_iter().map(str::to_owned).collect();
    if !places.is_empty() {
        places.insert(0, format!("{}.local", settings::computer()));
    }
    let public = named("public").first().map(|network| {
        format!(
            "Windows takes this network (\"{network}\") for a public one and lets nobody in. If it is \
             your\nown, open Settings, Network & internet, its properties, and choose Private \
             network."
        )
    });
    Ok((places, public.unwrap_or_default()))
}
