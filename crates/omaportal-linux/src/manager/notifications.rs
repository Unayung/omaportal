//! One helper shows the notifications of all connected Macs. It has its own
//! channels to them, and learns here which command opens one.
use super::{Listener, now};
use crate::{
    connection::{BRIDGE, transport},
    settings::{Machine, Notifications},
};
use serde_json::{Value, json};
use std::{path::Path, process::Command, time::Duration};

const HOUR: Duration = Duration::from_secs(3600);

/// What the helper has to know about a Mac, if its notifications are wanted.
/// Without a socket, there is no connection.
pub(super) fn source(machine: &Machine, socket: Option<&Path>) -> Option<Value> {
    let settings = &machine.settings;
    let access = if settings.view_only {
        "view"
    } else {
        "control"
    };
    let command = socket.map(|path| {
        let mut ssh = transport(&machine.host, Some(path), false);
        ssh.arg(format!("{BRIDGE} wire2 {access} notifications"));
        [ssh.get_program()]
            .into_iter()
            .chain(ssh.get_args())
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    });
    (settings.notifications != Notifications::Off).then(|| {
        json!({
            "id": machine.id,
            "host": machine.host,
            "all": settings.notifications == Notifications::All,
            "command": command,
        })
    })
}

/// It stays while a Mac is out of reach, since what it has shown can still be
/// clicked.
#[derive(Default)]
pub(super) struct Helper {
    /// Since when.
    running: Option<(Listener, Duration)>,
    /// Without a session bus or its libraries, it ends right away.
    next: Duration,
}

impl Helper {
    pub(super) fn update(&mut self, program: &Path, sources: Vec<Value>) {
        if let Some((helper, since)) = &mut self.running
            && !helper.listens()
        {
            let lasted = now().saturating_sub(*since);
            self.next = if lasted > HOUR { now() } else { now() + HOUR };
            self.running = None;
        }
        if sources.is_empty() {
            self.running = None;
            return;
        }
        if self.running.is_none() {
            if now() < self.next || sources.iter().all(|s| s["command"].is_null()) {
                return;
            }
            self.running = Listener::start(&mut Command::new(program))
                .inspect_err(|e| eprintln!("Could not start {}: {e}", program.display()))
                .ok()
                .map(|helper| (helper, now()));
        }
        let told = |(helper, _): &mut (Listener, _)| helper.tell(sources.into());
        if !self.running.as_mut().is_some_and(told) {
            self.running = None;
            self.next = now() + HOUR;
        }
    }
}
