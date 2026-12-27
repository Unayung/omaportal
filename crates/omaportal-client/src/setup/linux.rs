//! What another computer with Linux needs. Its programs fit any of the same processor,
//! unless its libraries are much older. Otherwise it builds them itself.
use super::{
    computer::{Computer, Facts},
    here,
    terminal::{agree, hear},
};
use anyhow::{Result, bail, ensure};
use std::{io, process::Command};

/// Offers to get what it lacks. That takes the password of its user.
fn get(linux: &Computer, found: &Facts, purpose: &str) -> Result<()> {
    let name = &linux.name;
    match found.get("rust").map(String::as_str) {
        Some("rustup") => {
            bail!(
                "The Rust on {name} is too old for this version. Run rustup update there, then repeat this."
            )
        }
        Some(_) => bail!(
            "{name} needs Rust 1.100 or newer to {purpose}. Get it from https://rustup.rs there, then repeat this."
        ),
        None => {}
    }
    if let Some(lacks) = found.get("lacks") {
        bail!("{name} lacks some things to {purpose}. Get them there, then repeat this: {lacks}");
    }
    let Some(command) = found.get("get") else {
        return Ok(());
    };
    println!("\n{name} lacks some things to {purpose}. This gets them:\n\n    {command}\n");
    ensure!(
        agree("Run it there now? It may ask for your password there."),
        "Nothing was installed."
    );
    ensure!(
        linux.hand_over(command)?,
        "That didn't work. Run it on {name} itself, then repeat this."
    );
    Ok(())
}

fn build(linux: &Computer) -> Result<Facts> {
    let id = linux.source.id.as_str();
    let mut found = Facts::new();
    linux.work("getting the source", |work| {
        work.step(&["unpack", id], linux.source.archive()?)?;
        found = super::computer::facts(&work.step(&["needs", "build"], io::empty())?.text());
        Ok(())
    })?;
    get(linux, &found, "build Omaportal")?;
    linux.work("building Omaportal, which takes some minutes", |work| {
        work.step(&["build", id], io::empty()).map(drop)
    })?;
    Ok(Facts::new())
}

/// Puts the programs there: those of this computer, those of the same release for the
/// other processor, or else what it builds.
pub fn install(linux: &Computer) -> Result<Option<Facts>> {
    let name = &linux.name;
    if linux.known("place").starts_with("/usr/") {
        println!("{name}: its package manager updates Omaportal there.");
        return Ok(None);
    }
    ensure!(
        !linux.known("python").is_empty(),
        "{name} needs Python 3.9 or newer. Get it there, then repeat this."
    );
    let arch = linux.known("arch");
    let ready = match linux.source.programs(arch) {
        Some(names) => {
            let mut tar = Command::new("tar");
            tar.arg("-czf")
                .arg("-")
                .arg("-C")
                .arg(&linux.source.folder)
                .args(names);
            let said = hear(&mut tar)?;
            ensure!(
                said.status.success(),
                "Could not pack the programs of this computer. {}",
                said.last()
            );
            Some(said.out)
        }
        None => here::released(linux.source, "linux", arch)?,
    };
    if let Some(programs) = ready {
        linux.give(&["receive"], &[], programs.as_slice())?;
        get(linux, &linux.facts(&["needs", "run"])?, "run Omaportal")?;
        let result = linux.facts(&["adopt"])?;
        if result.get("fits").is_some_and(|fits| fits == "yes") {
            return Ok(Some(result));
        }
        println!("{name}: its system is older, so it has to build Omaportal itself.");
    }
    build(linux).map(Some)
}

/// Says whether its own windows can be opened from elsewhere.
pub fn prepare(linux: &Computer) -> Result<()> {
    let (name, found) = (&linux.name, linux.facts(&["desktop"])?);
    match found.get("desktop").map(String::as_str) {
        Some("yes") => {}
        Some("later") => println!(
            "\nNobody is logged in to {name}. Its apps and its desktop are there as soon as somebody has."
        ),
        _ => println!(
            "\n{name} doesn't have Hyprland, which it takes to share windows. It can open those of \
             other computers."
        ),
    }
    Ok(())
}
