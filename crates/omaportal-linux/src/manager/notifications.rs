//! One helper shows the notifications of all connected Macs. It has its own
//! channels to them, and learns here which command opens one.
use super::{Process, now};
use crate::{
    connection::{BRIDGE, transport},
    settings::{Machine, Notifications},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    io::Write,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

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

struct Running {
    process: Process,
    pipe: UnixStream,
    since: Duration,
}

impl Running {
    fn start(program: &Path) -> Result<Self> {
        let (pipe, stdin) = UnixStream::pair()?;
        pipe.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut command = Command::new(program);
        command
            .stdin(Stdio::from(OwnedFd::from(stdin)))
            .stdout(Stdio::null());
        Ok(Self {
            process: Process::spawn(&mut command)?,
            pipe,
            since: now(),
        })
    }
}

/// It stays while a Mac is out of reach, since what it has shown can still be
/// clicked.
#[derive(Default)]
pub(super) struct Helper {
    running: Option<Running>,
    told: Vec<Value>,
    /// Without a session bus or its libraries, it ends right away.
    next: Duration,
}

impl Helper {
    pub(super) fn update(&mut self, program: &Path, sources: Vec<Value>) {
        if let Some(helper) = &mut self.running
            && !matches!(helper.process.0.try_wait(), Ok(None))
        {
            let lasted = now().saturating_sub(helper.since);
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
            self.told.clear();
            self.running = Running::start(program)
                .inspect_err(|e| eprintln!("Could not start {}: {e}", program.display()))
                .ok();
        }
        let Some(helper) = &mut self.running else {
            self.next = now() + HOUR;
            return;
        };
        if self.told == sources {
            return;
        }
        let line = format!("{}\n", Value::from(sources.clone()));
        if helper.pipe.write_all(line.as_bytes()).is_err() {
            self.running = None;
            self.next = now() + HOUR;
        }
        self.told = sources;
    }
}
