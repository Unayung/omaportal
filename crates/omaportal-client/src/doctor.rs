//! Goes to another computer the way a mirror does, and says what is in between.
use crate::viewer;
use anyhow::{Context, Result, bail, ensure};
use omaportal_session::{
    connection::destination,
    settings::{Machine, Machines, machine_args},
    trouble::{Kind, Trouble},
};
use std::{collections::HashMap, ffi::OsString};

const USAGE: &str = "Usage: omaportal doctor [SSH_ALIAS_OR_USER@HOST | --machine HOST]";

pub fn run(args: &[OsString]) -> Result<()> {
    let args = args.iter().map(|arg| arg.to_string_lossy().into_owned());
    let (selector, args) = machine_args(args)?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let machine = match args[..] {
        ["--help" | "-h"] => {
            println!(
                "{USAGE}\nChecks this computer and the way to another one, which is your default \
                 computer unless you name one. Changes nothing."
            );
            return Ok(());
        }
        [host] if selector.is_none() && destination(host) => {
            let saved = Machines::load()?.machines;
            let saved = saved.into_iter().find(|machine| machine.host == host);
            saved.unwrap_or_else(|| Machine {
                host: host.into(),
                ..Machine::default()
            })
        }
        [] => Machines::load()?.resolve(selector.as_deref())?.clone(),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    let here = viewer::run(vec!["--test".into()]);
    here.context("This computer can't show any video. See docs/decoder.md")?;
    let host = &machine.host;
    let phone = machine.is_phone();
    println!(
        "Connecting to {host}{}…",
        if phone { "" } else { " by SSH" }
    );
    let answer = machine.ask("status")?;
    let answer = String::from_utf8_lossy(&answer);
    let Some(status) = read(&answer) else {
        bail!(
            "SSH works, but the answer doesn't come from Omaportal alone. If your shell on {} \
             prints something when it starts, let it do so only in a terminal.",
            machine.name()
        );
    };
    let (name, mac) = (machine.name(), status["system"] == "mac");
    let may = |what: &str| status[what] == "1";
    let trouble = |kind| Trouble::new(kind, host, "");
    ensure!(
        may("capture"),
        trouble(if mac { Kind::Capture } else { Kind::Empty })
    );
    if may("input") && may("AX") {
        println!("Everything on {name} can be shown and controlled.");
    } else {
        println!(
            "{name} can only be watched. To control it, allow Accessibility for Omaportal \
             there. Run: omaportal setup {host}"
        );
    }
    if !phone && !machine.try_udp() {
        println!(
            "Mirrors use SSH alone, because nothing came back by UDP. The next one tries it again."
        );
        match mac {
            true => println!(
                "If the firewall of {name} is on, allow incoming connections for omaportal there: \
                 System Settings, Network, Firewall, Options."
            ),
            false => println!("A firewall between both computers may be in the way."),
        }
        machine.note_udp(true);
    }
    Ok(())
}

/// The words of a host about itself. Everything else means that somebody interrupts it.
fn read(answer: &str) -> Option<HashMap<&str, &str>> {
    let [line] = answer.lines().collect::<Vec<_>>()[..] else {
        return None;
    };
    let status: HashMap<_, _> = line
        .split(' ')
        .map(|word| word.split_once('='))
        .collect::<Option<_>>()?;
    let all = ["capture", "input", "AX", "system"];
    let known = status.len() == all.len() && all.iter().all(|word| status.contains_key(word));
    known.then_some(status)
}

#[test]
fn reads_only_what_a_host_says() {
    let status = read("capture=1 input=0 AX=1 system=mac\n").unwrap();
    assert_eq!((status["input"], status["system"]), ("0", "mac"));
    for noise in [
        "",
        "Welcome!\ncapture=1 input=1 AX=1 system=mac\n",
        "capture=1 input=1 AX=1 system=mac\nBye=1\n",
        "capture=1 input=1",
    ] {
        assert_eq!(read(noise), None, "{noise:?}");
    }
}
