//! The connection to another computer that setup works through. It goes from a mere
//! name to one that needs no questions, and says on the way what is missing.
//!
//! Firewalls such as Omarchy's take five connections within half a minute and refuse
//! the next ones. So whatever comes after signing in goes through the same one, or takes
//! its time where ssh can't share it.
use super::{
    keys,
    terminal::{Said, converse, hear, pause, start_of_line},
    windows,
};
use crate::connection::destination;
use crate::settings;
use crate::trouble::{Kind, Trouble, name};
use anyhow::{Context, Result, bail, ensure};
use omaportal_session::system::{SHARES, private_tempdir};
use std::{
    collections::VecDeque,
    env,
    io::{self, Read},
    mem,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Instant,
};
use tempfile::TempDir;

/// Who still has something to say about a connection.
#[derive(Clone, Copy)]
enum Ask {
    Nobody,
    /// Whether the other computer's key is the right one.
    Key,
}
impl Ask {
    fn options(self) -> &'static [&'static str] {
        match self {
            Self::Nobody => &["-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes"],
            // The key that people compare. ssh never asks for a passphrase here, since
            // nothing else could sign in with that later.
            Self::Key => &[
                "-T",
                "-oStrictHostKeyChecking=ask",
                "-oHostKeyAlgorithms=ssh-ed25519",
                "-oPreferredAuthentications=publickey",
                "-oNumberOfPasswordPrompts=0",
            ],
        }
    }
}

pub struct Line {
    pub host: String,
    /// What it calls its system, once there was a connection.
    system: OnceLock<String>,
    folder: TempDir,
    /// When the last connections began, if there has to be one for each command.
    begun: Mutex<VecDeque<Instant>>,
}

/// Why there is no connection, with all that ssh said about it.
struct Obstacle(Trouble, String);

impl Line {
    /// Ends when this computer can sign in over there without a question.
    pub fn open(host: &str) -> Result<Self> {
        ensure!(
            destination(host),
            "Expected a name like sam@studio.local. Ports and keys belong in ~/.ssh/config."
        );
        let line = Self::new(host)?;
        line.clear_the_way()?;
        Ok(line)
    }

    /// Only takes what is there already.
    pub fn reach(host: &str) -> Result<Self> {
        let line = Self::new(host)?;
        match line.obstacle(Ask::Nobody)? {
            Some(Obstacle(trouble, _)) => bail!(trouble),
            None => Ok(line),
        }
    }

    fn new(host: &str) -> Result<Self> {
        // As short as possible, since the name of a socket has little room.
        let runtime = settings::runtime().filter(|folder| folder.is_dir());
        let folder = private_tempdir("om", &runtime.unwrap_or_else(env::temp_dir))
            .context("Could not make a folder for the connection")?;
        Ok(Self {
            host: host.into(),
            system: OnceLock::new(),
            folder,
            begun: Mutex::default(),
        })
    }

    pub fn system(&self) -> &str {
        self.system.get().map_or("", String::as_str)
    }

    fn socket(&self) -> PathBuf {
        self.folder.path().join("s")
    }

    fn ssh(&self, options: &[&str]) -> Command {
        let mut ssh = Command::new("ssh");
        if SHARES {
            let shared = ["-oControlMaster=auto", "-oControlPersist=60"];
            ssh.arg("-S").arg(self.socket()).args(shared);
        } else {
            self.take_time();
        }
        ssh.args([
            "-oForwardAgent=no",
            "-oForwardX11=no",
            "-oClearAllForwardings=yes",
            "-oPermitLocalCommand=no",
            "-oConnectTimeout=8",
            "-oServerAliveInterval=15",
        ]);
        ssh.args(options).args(["--", &self.host]);
        ssh
    }

    /// Waits until another connection is welcome.
    fn take_time(&self) {
        let mut begun = self.begun.lock().unwrap();
        if begun.len() == 5
            && let Some(first) = begun.pop_front()
        {
            let rest = 31_u64.saturating_sub(first.elapsed().as_secs());
            if rest > 1 {
                start_of_line();
                println!(
                    "Waiting {rest} seconds, because firewalls may block whoever connects more often."
                );
            }
            pause(rest);
        }
        begun.push_back(Instant::now());
    }

    /// Runs a command over there with this as its input. Nothing asks a question.
    pub fn run(
        &self,
        command: &str,
        input: impl Read + Send,
        heard: impl FnMut(&str),
    ) -> Result<Said> {
        self.talk(self.ssh(Ask::Nobody.options()).arg(command), input, heard)
    }

    fn talk(
        &self,
        ssh: &mut Command,
        input: impl Read + Send,
        heard: impl FnMut(&str),
    ) -> Result<Said> {
        match converse(ssh, input, heard) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                bail!(Trouble::new(Kind::Client, &self.host, ""))
            }
            said => Ok(said?),
        }
    }

    /// Lets the user do something over there that needs a terminal, such as sudo.
    pub fn hand_over(&self, command: &str) -> Result<bool> {
        let options = ["-t", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes"];
        Ok(self.ssh(&options).arg(command).status()?.success())
    }

    fn obstacle(&self, ask: Ask) -> Result<Option<Obstacle>> {
        // Then ssh also says whose server it has found. With -v, the shared connection would
        // go on saying things.
        let mut ssh = self.ssh(&[&["-oLogLevel=DEBUG1"], ask.options()].concat());
        let mut said = self.talk(ssh.arg("uname -s || exit 0"), io::empty(), |_| {})?;
        if served_by_windows(&mut said.lines) {
            let _ = self.system.set(WINDOWS.into());
        }
        // Some of its shells don't even understand that. Only ssh itself ends with 255.
        let windows = self.system() == WINDOWS && said.status.code() != Some(255);
        if said.status.success() || windows {
            let _ = self.system.set(said.text().trim().to_owned());
            return Ok(None);
        }
        let all = said.lines.join("\n");
        let known = Trouble::ssh(&self.host, said.status.code(), &all);
        let trouble = known.unwrap_or_else(|| Trouble::told(&self.host, "failed", said.last()));
        Ok(Some(Obstacle(trouble, all)))
    }

    fn clear_the_way(&self) -> Result<()> {
        let name = name(&self.host);
        let mut next = self.obstacle(Ask::Nobody)?;
        let (mut told, mut shown, mut tries, mut asked) = (None, false, 0, false);
        while let Some(Obstacle(trouble, said)) = next {
            next = match trouble.kind {
                Kind::Offline | Kind::Unknown | Kind::Refused | Kind::Silent => {
                    if told != Some(trouble.kind) {
                        told = Some(trouble.kind);
                        println!("\n{}. {}", trouble.title(), waiting_for(trouble.kind));
                        // Omarchy opens its door only together with the first key.
                        let closed = matches!(trouble.kind, Kind::Refused | Kind::Silent);
                        if closed
                            && !mem::replace(&mut shown, true)
                            && let Some(key) = keys::to_add(&self.host, name)?
                        {
                            println!("Omarchy asks there for the key of this computer:\n\n{key}\n");
                        }
                        println!("This goes on by itself after that. Ctrl+C stops it.");
                    }
                    pause(rarely(&mut tries));
                    self.obstacle(Ask::Nobody)?
                }
                Kind::Unverified => {
                    let command = match self.system() {
                        // The file is closed to everybody but administrators there.
                        WINDOWS => "ssh-keyscan -t ed25519 localhost | ssh-keygen -lf -",
                        _ => "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub",
                    };
                    println!(
                        "\nThis is the first connection to {name}, so check that it is yours. Open \
                         a terminal\nover there and run\n\n    {command}\n\nAnswer yes below only \
                         if {name} shows the same SHA256 code.\n"
                    );
                    match self.obstacle(Ask::Key)? {
                        Some(Obstacle(trouble, _)) if trouble.kind == Kind::Unverified => {
                            bail!("Stopped, because you didn't confirm the key of {name}.")
                        }
                        next => next,
                    }
                }
                Kind::Changed => bail!("{said}\n\n{}. {}", trouble.title(), trouble.hint()),
                Kind::Rejected if !asked => {
                    asked = true;
                    self.authorize(trouble.detail())?;
                    self.obstacle(Ask::Nobody)?
                }
                // Another try doesn't change that.
                Kind::Rejected => bail!("{}. {}", trouble.title(), trouble.detail()),
                _ => bail!(trouble),
            };
        }
        Ok(())
    }

    /// Has the other computer accept a key of this one.
    fn authorize(&self, refusal: &str) -> Result<()> {
        let name = name(&self.host);
        let (key, unlocked) = keys::public_half(&self.host, name)?;
        // It may know this one already.
        if unlocked && self.obstacle(Ask::Nobody)?.is_none() {
            return Ok(());
        }
        if ["password", "keyboard-interactive"]
            .iter()
            .any(|way| refusal.contains(way))
        {
            println!("\nNow {name} has to accept this computer.");
            if self.system() == WINDOWS {
                println!(
                    "It takes the password of your account there, but not a PIN. Without a \
                     password, press\nCtrl+C and run this on {name} instead:\n\n    omaportal share \
                     {key}\n"
                );
            }
            println!("Type your password for {name} once:");
            return self.sign_in_to_accept(&key);
        }
        println!(
            "\n{name} only lets in computers whose key it knows. Give it this one:\n\n{key}\n\nWith \
             Omarchy, choose Setup, Security, SSHD in its menu over there. Elsewhere, add the\nline \
             to ~/.ssh/authorized_keys. This goes on by itself after that."
        );
        let mut tries = 0;
        loop {
            pause(rarely(&mut tries));
            match self.obstacle(Ask::Nobody)? {
                Some(Obstacle(trouble, _)) if trouble.kind == Kind::Rejected => {}
                _ => return Ok(()),
            }
        }
    }

    // The other connection has to show that the key is enough, so this one ends here.
    fn sign_in_to_accept(&self, key: &str) -> Result<()> {
        let mut ssh = self.ssh(&[
            "-T",
            "-S",
            "none",
            "-oStrictHostKeyChecking=yes",
            "-oPreferredAuthentications=keyboard-interactive,password",
        ]);
        let (command, input) = match self.system() {
            WINDOWS => (windows::SHELL, windows::script(&["accept", key])),
            _ => (ACCEPT, format!("{key}\n")),
        };
        let mut ssh = ssh
            .arg(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let mut stdin = ssh.stdin.take().unwrap();
        // ssh says what is wrong if it doesn't take this.
        let _ = io::Write::write_all(&mut stdin, input.as_bytes());
        drop(stdin);
        ssh.wait()?;
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        if self.socket().exists() {
            let _ = hear(self.ssh(&["-O", "exit"]).stdin(Stdio::null()));
        }
    }
}

/// What it is called here. It has no uname.
pub const WINDOWS: &str = "Windows";

/// Adds a key from standard input. The last line of the file may lack its end.
const ACCEPT: &str = r#"exec /bin/sh -c 'umask 077; keys=~/.ssh/authorized_keys; mkdir -p ~/.ssh || exit; [ -z "$(tail -c 1 "$keys" 2>/dev/null)" ] || echo >> "$keys"; cat >> "$keys" || exit; if command -v restorecon > /dev/null; then restorecon -F ~/.ssh "$keys"; fi; exit 0'"#;

/// Whether the server says that it is the one for Windows. After that, only those lines are
/// left that ssh always says.
fn served_by_windows(lines: &mut Vec<String>) -> bool {
    let only = [
        "debug1: ",
        "OpenSSH_",
        "Authenticated to ",
        "Transferred: ",
        "Bytes per second: ",
    ];
    let mut windows = false;
    lines.retain(|line| {
        windows |= line.contains("remote software version OpenSSH_for_Windows");
        !only.iter().any(|start| line.starts_with(start))
    });
    windows
}

/// Soon at first, then rarely enough for every firewall.
fn rarely(tries: &mut u32) -> u64 {
    *tries += 1;
    2 << (*tries - 1).min(2)
}

fn waiting_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Offline => "Connect it to a network.",
        Kind::Unknown => {
            "Turn the other one on, and connect both to the same network. Or stop and check the name."
        }
        Kind::Refused => {
            "SSH has to be on there. On a Mac, open System Settings, General, Sharing and turn on \
             Remote Login,\nfor your account only. With Omarchy, choose Setup, Security, SSHD in its \
             menu. On Windows, run\nomaportal share."
        }
        _ => {
            "Wake it, and connect both to the same network. If it runs Omarchy, choose Setup, \
             Security, SSHD in\nits menu, because its firewall says nothing before that. On Windows, \
             run omaportal share."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn adds_a_key_after_whatever_is_there() -> Result<()> {
        use std::{fs, os::unix::fs::PermissionsExt};
        let home = tempfile::tempdir()?;
        let accept = |key: &'static [u8]| -> Result<()> {
            let mut shell = Command::new("sh");
            let said = converse(
                shell.args(["-c", ACCEPT]).env("HOME", home.path()),
                key,
                |_| {},
            )?;
            ensure!(said.status.success(), said.reason());
            Ok(())
        };
        let file = home.path().join(".ssh/authorized_keys");
        accept(b"first\n")?;
        assert_eq!(fs::read_to_string(&file)?, "first\n");
        assert_eq!(fs::metadata(&file)?.permissions().mode() & 0o777, 0o600);
        fs::write(&file, "without an end")?;
        accept(b"second\n")?;
        accept(b"third\n")?;
        assert_eq!(
            fs::read_to_string(&file)?,
            "without an end\nsecond\nthird\n"
        );
        Ok(())
    }

    #[test]
    fn a_server_says_that_it_is_for_windows() {
        let said = |version: &str| {
            let version =
                format!("debug1: Remote protocol version 2.0, remote software version {version}");
            let lines = [
                "OpenSSH_10.6p1, OpenSSL 3.6.2",
                &version,
                "Authenticated to pc",
                "It's off.",
            ];
            lines.map(str::to_owned).to_vec()
        };
        for (version, windows) in [("OpenSSH_for_Windows_9.5", true), ("OpenSSH_10.6", false)] {
            let mut lines = said(version);
            assert_eq!(served_by_windows(&mut lines), windows);
            assert_eq!(lines, ["It's off."]);
        }
    }

    #[test]
    fn firewalls_have_nothing_against_it() {
        let mut tries = 0;
        let mut at = 0;
        let mut times = vec![0];
        for _ in 0..20 {
            at += rarely(&mut tries);
            times.push(at);
        }
        for start in &times {
            let near = times.iter().filter(|at| (*start..start + 30).contains(at));
            assert!(near.count() <= 5, "{times:?}");
        }
    }
}
