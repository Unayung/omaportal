//! This computer's own SSH keys. A new one never takes the place of another.
use super::terminal::hear;
use crate::settings;
use anyhow::{Result, bail, ensure};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The public half of a key that this computer has, for the one with this name. It is
/// also told whether the key was locked until now.
pub fn public_half(host: &str, name: &str) -> Result<(String, bool)> {
    let known = Known::for_host(host)?;
    let (key, unlocked) = match choose(&known.keys, &known.agent)? {
        Choice::Ready(key) => (key, false),
        Choice::Locked(locked) => (unlock(&locked, &known.agent)?, true),
        Choice::Nothing => (known.create(name)?, false),
    };
    Ok((read(&key)?, unlocked))
}

/// The same for somebody who has to add it over there first. That works with a locked
/// one, too.
pub fn to_add(host: &str, name: &str) -> Result<Option<String>> {
    let known = Known::for_host(host)?;
    Ok(match choose(&known.keys, &known.agent) {
        Ok(Choice::Ready(key)) => read(&key).ok(),
        Ok(Choice::Locked(locked)) => read(&locked[0]).ok(),
        Ok(Choice::Nothing) => Some(read(&known.create(name)?)?),
        // Whatever it is, it only matters once the other computer answers.
        Err(_) => None,
    })
}

fn read(key: &Path) -> Result<String> {
    Ok(fs::read_to_string(public(key))?.trim().to_owned())
}

/// What ssh would try.
struct Known {
    keys: Vec<PathBuf>,
    agent: Agent,
    usual: PathBuf,
}
impl Known {
    fn for_host(host: &str) -> Result<Self> {
        let config = hear(Command::new("ssh").args(["-G", "--", host]))?.text();
        let named = |word: &str| -> Vec<&str> {
            let lines = config.lines().filter_map(|line| line.split_once(' '));
            lines.filter(|(w, _)| *w == word).map(|(_, v)| v).collect()
        };
        let agent = Agent::new(named("identityagent").first().copied());
        let usual = settings::home().join(".ssh/id_ed25519");
        let mut keys: Vec<_> = named("identityfile")
            .into_iter()
            .filter(|value| *value != "none")
            .map(|value| private(expand(value)))
            .collect();
        if keys.is_empty() {
            keys.push(usual.clone());
        }
        Ok(Self { keys, agent, usual })
    }

    fn create(&self, name: &str) -> Result<PathBuf> {
        let usual = self.keys.contains(&self.usual).then_some(&self.usual);
        let key = usual.unwrap_or(&self.keys[0]);
        create(key, name)?;
        Ok(key.clone())
    }
}

/// The agent that ssh itself asks, if any.
struct Agent(Option<OsString>);
impl Agent {
    fn new(named: Option<&str>) -> Self {
        Self(match named {
            None | Some("SSH_AUTH_SOCK") => env::var_os("SSH_AUTH_SOCK"),
            Some("none") => None,
            Some(name) => match name.strip_prefix('$') {
                Some(variable) => env::var_os(variable),
                None => Some(expand(name).into()),
            },
        })
    }

    fn add(&self) -> Command {
        let mut add = Command::new("ssh-add");
        match &self.0 {
            Some(socket) => add.env("SSH_AUTH_SOCK", socket),
            None => add.env_remove("SSH_AUTH_SOCK"),
        };
        add
    }

    fn has(&self, public: &Path) -> bool {
        let wanted = fs::read_to_string(public).ok();
        let Some(wanted) = wanted.as_deref().and_then(half) else {
            return false;
        };
        let listed = hear(self.add().arg("-L")).map(|said| said.text());
        let listed = listed.unwrap_or_default();
        listed.lines().any(|line| half(line) == Some(wanted))
    }
}

/// What tells the public half of a key from all others.
fn half(line: &str) -> Option<&str> {
    line.split_whitespace().nth(1)
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => settings::home().join(rest),
        None => path.into(),
    }
}

/// ssh also takes the name of the public half, if an agent has the other one.
fn private(path: PathBuf) -> PathBuf {
    match path.extension() == Some(OsStr::new("pub")) {
        true => path.with_extension(""),
        false => path,
    }
}

fn public(key: &Path) -> PathBuf {
    let mut name = key.as_os_str().to_owned();
    name.push(".pub");
    name.into()
}

enum Choice {
    Ready(PathBuf),
    /// These have a passphrase.
    Locked(Vec<PathBuf>),
    Nothing,
}

/// The first key that this computer really has. Whoever has the private half gets in
/// over there, so the public half of another computer's key won't do.
fn choose(keys: &[PathBuf], agent: &Agent) -> Result<Choice> {
    let (mut locked, mut unusable) = (vec![], None);
    for key in keys {
        let public = public(key);
        if agent.has(&public) {
            return Ok(Choice::Ready(key.clone()));
        }
        if !key.is_file() {
            continue;
        }
        let read = hear(
            Command::new("ssh-keygen")
                .args(["-y", "-P", "", "-f"])
                .arg(key),
        )?;
        if !read.status.success() {
            match read.last() {
                why if why.contains("incorrect passphrase") => locked.push(key.clone()),
                why => unusable = unusable.or(Some(why.to_owned())),
            }
            continue;
        }
        // ssh does without this file, but the other computer needs what is in it.
        if !public.is_file() {
            fs::write(&public, &read.out)?;
        }
        if half(&fs::read_to_string(&public)?) == half(&read.text()) {
            return Ok(Choice::Ready(key.clone()));
        }
        let other = format!("{} belongs to another key.", public.display());
        unusable = unusable.or(Some(other));
    }
    match unusable {
        _ if !locked.is_empty() => Ok(Choice::Locked(locked)),
        Some(why) => bail!("Could not use this computer's key. {why}"),
        None => Ok(Choice::Nothing),
    }
}

/// The first of these keys whose passphrase the user knows. The agent has it then.
fn unlock(keys: &[PathBuf], agent: &Agent) -> Result<PathBuf> {
    for key in keys {
        println!(
            "\n{} has a passphrase. Unlock it for this session:",
            key.display()
        );
        let public = public(key);
        if !public.is_file() {
            // It asks on the terminal.
            let mut read = Command::new("ssh-keygen");
            read.args(["-y", "-f"]).arg(key).stderr(Stdio::inherit());
            let read = read.output()?;
            if !read.status.success() {
                continue;
            }
            fs::write(&public, read.stdout)?;
        }
        if agent.has(&public) {
            return Ok(key.clone());
        }
        if agent.add().arg(key).status()?.success() {
            ensure!(
                agent.has(&public),
                "{} belongs to another key. Move it away, then repeat this.",
                public.display()
            );
            return Ok(key.clone());
        }
    }
    bail!(
        "Omaportal connects many times, so an SSH agent has to keep this key unlocked. Start one \
         for your session,\nor create a key without a passphrase. Then repeat this."
    )
}

fn create(key: &Path, name: &str) -> Result<()> {
    let (path, public) = (key.display(), public(key));
    ensure!(
        !path.to_string().contains(['%', '$']),
        "Hand {name} the key {path}, which your SSH configuration names, with ssh-copy-id. Then \
         repeat this."
    );
    ensure!(
        !public.exists(),
        "This computer doesn't have the key that {} belongs to. If an SSH agent keeps it,\nunlock \
         that one. Otherwise move the file away. Then repeat this.",
        public.display()
    );
    println!("\nThis computer needs a key of its own. Creating {path}. A passphrase is optional.");
    if let Some(folder) = key.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
    }
    let mut make = Command::new("ssh-keygen");
    let made = make.args(["-q", "-t", "ed25519", "-f"]).arg(key).status()?;
    ensure!(made.success(), "ssh-keygen failed.");
    Ok(())
}
