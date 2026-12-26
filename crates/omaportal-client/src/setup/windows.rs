//! What another computer with Windows needs: the package of the same release. Nobody can
//! build Omaportal there.
use super::{
    computer::{Computer, Facts},
    here,
};
use anyhow::{Result, bail};
use std::{io, process};

/// What SSH runs. It works in both shells that Windows may have for that, and begins with
/// the first line of what it gets. With another format, PowerShell itself would take what
/// is meant for the step.
pub const SHELL: &str = "powershell -NoProfile -NonInteractive -InputFormat None \
                         -ExecutionPolicy Bypass \
                         -Command \"[Console]::In.ReadLine() | Invoke-Expression\"";
pub const STEPS: &str = include_str!("../../../../packaging/windows-setup.ps1");

pub fn quoted(word: &str) -> String {
    let mut quoted = String::from("'");
    for letter in word.chars() {
        // PowerShell takes all of these for the same.
        if "'‘’‚‛".contains(letter) {
            quoted.push(letter);
        }
        quoted.push(letter);
    }
    quoted + "'"
}

/// A step as PowerShell takes it. The first line reads the others.
pub fn script(step: &[&str]) -> String {
    let words: Vec<_> = step.iter().map(|word| quoted(word)).collect();
    let (count, words) = (STEPS.lines().count(), words.join(" "));
    format!(
        "$lines = 1..{count} | ForEach-Object {{ [Console]::In.ReadLine() }}; \
         & ([ScriptBlock]::Create($lines -join \"`n\")) {words}\n{STEPS}"
    )
}

/// Unpacks what SSH gets into a new folder. A step can't take a file, because PowerShell
/// stops reading in the middle of a long input.
fn unpack(folder: &str) -> String {
    let gone = format!("rmdir /s /q {folder}");
    format!(
        "cmd /c \"{gone} 2>nul & mkdir {folder} & tar -xzf - -C {folder} || ({gone} & exit 1)\""
    )
}

pub fn install(windows: &Computer) -> Result<Option<Facts>> {
    let (name, theirs) = (&windows.name, windows.known("version"));
    match here::released(windows.source, "windows", windows.known("arch"))? {
        Some(package) => {
            windows.work("installing", |work| {
                let folder = format!("omaportal-setup-{}", process::id());
                work.send(&unpack(&folder), package.as_slice())?;
                work.step(&["install", &folder], io::empty()).map(drop)
            })?;
            Ok(Some(Facts::new()))
        }
        None if theirs.is_empty() => bail!(
            "This version was built here, so there is no package of it for {name}. Install \
             Omaportal on {name} itself, then repeat this."
        ),
        None => {
            println!("{name}: keeps version {theirs}, because there is no package of this one.");
            Ok(None)
        }
    }
}

/// Says whether its windows can be opened from elsewhere by now.
pub fn prepare(windows: &Computer) -> Result<()> {
    let found = windows.facts(&["desktop"])?;
    if found.get("desktop").is_none_or(|desktop| desktop != "yes") {
        println!(
            "\nNobody is logged in to {}. Its apps and its desktop are there as soon as somebody has.",
            windows.name
        );
    }
    Ok(())
}

#[test]
fn steps_arrive_line_by_line() {
    // Consoles have their own ideas about everything else.
    assert!(STEPS.is_ascii());
    let script = script(&["accept", "it's a “key’"]);
    let (first, rest) = script.split_once('\n').unwrap();
    assert!(first.ends_with(" 'accept' 'it''s a “key’’'"));
    let count = format!("1..{} ", rest.lines().count());
    assert!(first.contains(&count), "{first}");
}
