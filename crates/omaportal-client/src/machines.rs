//! Prints the computers that are saved here, and which of them are connected.
use anyhow::{Context, Result};
use omaportal_session::{
    connection::{
        self,
        client::{self, Request},
    },
    settings::Machines,
};
use serde_json::Value;
use std::{ffi::OsString, time::Duration};

const USAGE: &str = "Usage: omaportal machines [remove HOST | default HOST]";

pub fn run(args: &[OsString]) -> Result<()> {
    match args {
        [] => {}
        [help] if help == "--help" || help == "-h" => {
            println!(
                "{USAGE}\n\nLists the computers that you have saved and whether they are connected \
                 right now. Connects to none of them.\n\n  \
                 remove HOST   forget it here, with its settings and pinned apps. Nothing \
                 changes over there\n  \
                 default HOST  use it whenever a command names no computer"
            );
            return Ok(());
        }
        // The launcher has the list, and a lock for whoever changes it.
        [what, host] if what == "remove" || what == "default" => {
            let what = format!("--{}-machine", what.to_string_lossy());
            return crate::exec_sibling("omaportal-launcher", &[what.into(), host.clone()]);
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let saved = Machines::load()?;
    if saved.machines.is_empty() {
        println!("No computers yet. Connect one with: omaportal setup");
        return Ok(());
    }
    let states = states().ok();
    print!("{}", table(&saved, states.as_ref()));
    if states.is_none() {
        eprintln!("The manager isn't running, so it's unknown which of them are connected.");
    }
    Ok(())
}

/// What the manager knows. This never starts it.
fn states() -> Result<Value> {
    let request = Request {
        op: "summary".into(),
        id: String::new(),
        host: String::new(),
    };
    let answer = client::exchange(client::open(|| false)?, &request, Duration::from_secs(3))?;
    Ok(serde_json::from_slice(
        &answer.context("Manager unavailable")?,
    )?)
}

fn table(saved: &Machines, states: Option<&Value>) -> String {
    let width = saved
        .machines
        .iter()
        .map(|m| m.host.len())
        .max()
        .unwrap_or(0);
    let mut table = String::new();
    for machine in &saved.machines {
        let mut line = format!("{:width$}", machine.host);
        if machine.is_phone() {
            let way = match connection::phone_keys(&machine.id).exists() {
                true => "Cable, Wi-Fi",
                false => "By cable",
            };
            line += &format!("  {way:13}");
        } else if let Some(states) = states {
            let row = states["machines"].as_array().into_iter().flatten();
            let row = row.into_iter().find(|row| row["id"] == *machine.id);
            let row = row.unwrap_or(&Value::Null);
            // As in the tray.
            let state = match row["state"].as_str() {
                Some("connected") => "Connected",
                Some("connecting") => "Connecting…",
                Some("offline") => "Offline",
                _ => "Not connected",
            };
            line += &format!("  {state:13}");
            if let Some(reason) = row["reason"].as_str() {
                line += &format!("  {reason}");
            }
        }
        if machine.id == saved.default {
            line += "  (default)";
        }
        table += line.trim_end();
        table.push('\n');
    }
    table
}

#[test]
fn lists_every_saved_computer() -> Result<()> {
    let saved: Machines = serde_json::from_str(
        r#"{"default":"1","machines":[{"id":"1","host":"studio"},{"id":"2","host":"sam@book"},
            {"id":"3","host":"new"},{"id":"4","host":"iPhone","system":"iphone"}]}"#,
    )?;
    let states = serde_json::json!({ "machines": [
        { "id": "1", "state": "connected" },
        { "id": "2", "state": "offline", "reason": "book doesn’t answer" },
    ]});
    assert_eq!(
        table(&saved, Some(&states)),
        "studio    Connected      (default)\n\
         sam@book  Offline        book doesn’t answer\n\
         new       Not connected\n\
         iPhone    By cable\n"
    );
    assert_eq!(
        table(&saved, None),
        "studio    (default)\nsam@book\nnew\niPhone    By cable\n"
    );
    Ok(())
}
