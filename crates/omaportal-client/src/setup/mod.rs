//! `omaportal setup` and `omaportal update`. They connect another computer, from the
//! first SSH connection to its permissions, and bring all of them to one version.
mod computer;
mod here;
mod keys;
mod line;
mod linux;
mod mac;
mod share;
mod terminal;
mod windows;

use crate::settings::{self, Machine, Machines, System};
use crate::trouble;
use anyhow::{Context, Result, bail, ensure};
use computer::Computer;
use here::Source;
use line::Line;
use std::{ffi::OsString, process::Command};

const SETUP: &str = "\
Usage: omaportal setup [USER@HOST]

Connects another computer, from the first SSH connection to its permissions. It goes
step by step and skips what is done already, so you can stop it at any time and run it
again.";

const UPDATE: &str = "\
Usage: omaportal update [--machine HOST] [--others]

Brings this computer and all others that you have saved to the same version.

  --machine HOST  only this one and the computer here
  --others        leave this computer as it is and bring its version to the others,
                  even if theirs is newer";

const SHARE: &str = "\
Usage: omaportal share

Lets other computers open the windows of this one: says what is missing for that, turns
on SSH if you want, and names the command for the other computers. On Windows,
omaportal share KEY lets in a computer without the password of your account.";

/// `--updated` comes from the version before, once it has replaced itself.
#[derive(Default)]
struct Wish {
    machine: Option<String>,
    others: bool,
    updated: bool,
}

pub fn run(args: &[OsString]) -> Result<()> {
    let words: Vec<_> = args.iter().map(|word| word.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
    match words.as_slice() {
        ["setup", "-h" | "--help"] => println!("{SETUP}"),
        ["update", "-h" | "--help"] => println!("{UPDATE}"),
        ["share", "-h" | "--help"] => println!("{SHARE}"),
        ["share"] => share::run()?,
        ["share", key @ ..] => share::accept(&key.join(" "))?,
        ["setup"] => setup(None)?,
        ["setup", host] => setup(Some(host))?,
        ["update", options @ ..] => {
            let mut wish = Wish::default();
            let mut options = options.iter();
            while let Some(option) = options.next() {
                match (*option, option.strip_prefix("--machine=")) {
                    (_, Some(host)) => wish.machine = Some(host.into()),
                    ("--machine", _) => {
                        let host = options.next().context(UPDATE)?;
                        wish.machine = Some((*host).into());
                    }
                    ("--others", _) => wish.others = true,
                    ("--updated", _) => wish.updated = true,
                    _ => bail!(UPDATE),
                }
            }
            update(&wish)?;
        }
        _ => bail!(SETUP),
    }
    Ok(())
}

fn setup(host: Option<&str>) -> Result<()> {
    let source = Source::here()?;
    let host = match host {
        Some(host) => host.to_owned(),
        None => {
            terminal::ask("Which computer? Its name or address, for example sam@studio.local: ")?
        }
    };
    let line = Line::open(&host)?;
    println!("Connected to {host}.");
    let computer = Computer::meet(line, &source)?;
    let saved = Machines::load()?.machines;
    // Another Mac may have to build the app for this one.
    let others = saved
        .iter()
        .filter(|m| computer.lacks_tools() && m.host != host && !m.is_phone());
    let others: Vec<_> = others.filter_map(|m| meet(m, &source).ok()).collect();
    computer.install(&others.iter().collect::<Vec<_>>(), false)?;
    let allowed = computer.prepare()?;
    let system = match computer.is(computer::System::Windows) {
        true => System::Windows,
        false => System::Unix,
    };
    if !saved.iter().any(|m| m.host == host && m.system == system) {
        let mut launcher = Command::new(settings::program("omaportal-launcher"));
        launcher.args(["--add-machine", &host]);
        if system == System::Windows {
            launcher.arg("windows");
        }
        let added = launcher.output()?;
        let said = String::from_utf8_lossy(&added.stderr);
        ensure!(added.status.success(), "Could not save it. {}", said.trim());
    }
    let name = &computer.name;
    let when = if allowed {
        ""
    } else {
        " as soon as you have allowed that"
    };
    println!("\n{name} is ready{when}. Open its apps with omaportal launcher.");
    Ok(())
}

/// Without a question, so only if it is there and knows this computer.
fn meet<'s>(machine: &Machine, source: &'s Source) -> Result<Computer<'s>> {
    Computer::meet(Line::reach(&machine.host)?, source)
}

fn update(wish: &Wish) -> Result<()> {
    if !(wish.others || wish.updated) {
        here::update()?;
    }
    let source = Source::here()?;
    let saved = Machines::load()?.machines;
    let wanted = |m: &&Machine| {
        let named = |name: &String| *name == m.host || *name == m.selector();
        wish.machine.as_ref().is_none_or(named)
    };
    let machines: Vec<_> = saved.iter().filter(wanted).collect();
    if let (Some(host), []) = (&wish.machine, machines.as_slice()) {
        bail!("{host} isn't saved. Run omaportal setup with its name first.");
    }
    // Everything for a phone is on this computer.
    let machines: Vec<_> = machines.into_iter().filter(|m| !m.is_phone()).collect();
    if machines.is_empty() {
        println!("No other computer to update. Run omaportal setup to add one.");
        return Ok(());
    }
    let mut failed = false;
    let mut found = vec![];
    for machine in machines {
        match meet(machine, &source) {
            Ok(computer) => found.push(computer),
            Err(problem) => {
                println!("{}: {problem}", trouble::name(&machine.host));
                failed = true;
            }
        }
    }
    for (i, computer) in found.iter().enumerate() {
        let others = found.iter().enumerate().filter(|(j, _)| *j != i);
        let others: Vec<_> = others.map(|(_, other)| other).collect();
        if let Err(problem) = computer.update(&others, wish.others) {
            println!("{}: {problem:#}", computer.name);
            failed = true;
        }
    }
    ensure!(!failed, "Not all computers have this version now.");
    Ok(())
}
