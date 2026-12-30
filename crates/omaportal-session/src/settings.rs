use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn valid(b: &str) -> bool {
    !b.is_empty()
        && b.len() < 180
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        && !b.starts_with(['.', '-'])
}

pub fn home() -> PathBuf {
    env::home_dir().unwrap()
}

/// What menu entries and other programs run.
pub use crate::system::command;
/// Shows what others need to open windows of this computer. None if they can't.
pub use crate::system::sharing;

/// Another program of this installation.
pub fn program(name: &str) -> PathBuf {
    let own = env::current_exe().ok();
    let name = format!("{name}{}", env::consts::EXE_SUFFIX);
    let beside = own.map(|exe| exe.with_file_name(&name));
    beside
        .filter(|program| program.exists())
        .unwrap_or_else(|| crate::system::programs().join(name))
}

/// What the user calls this computer.
pub use crate::system::computer;
/// Where the version, its source and what else came with it are.
pub use crate::system::resources;
/// Where sockets are, and whatever else ends with the session.
pub use crate::system::runtime;
/// Where programs keep what they need, what they can get again, and what the
/// user has set.
pub use crate::system::{cache, config_home, data};

pub fn config() -> PathBuf {
    config_home().join("omaportal/settings.json")
}

/// Omaportal began as Frostlight. Takes over the computers that it has saved,
/// once, and leaves its file as it is.
pub fn move_in() {
    if env::home_dir().is_none() {
        return;
    }
    if let Err(error) = adopt(&config_home()) {
        eprintln!("Cannot take over the settings of Frostlight: {error}");
    }
}

fn adopt(config: &Path) -> Result<()> {
    let new = config.join("omaportal/machines.json");
    if new.exists() {
        return Ok(());
    }
    match fs::read(config.join("frostlight/machines.json")) {
        Ok(saved) => match atomic_write_new(new.clone(), &saved) {
            // The launcher and a mirror may start at the same time.
            Err(_) if new.exists() => Ok(()),
            result => result,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Who handles a shortcut typed into an app mirror.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutOwner {
    /// The app, and so the other computer.
    #[serde(alias = "mac")]
    App,
    /// The desktop of this one.
    #[serde(alias = "linux")]
    Desktop,
}

/// Which notifications of a Mac appear here too.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Notifications {
    /// Those of apps that were opened or pinned here.
    #[default]
    Used,
    All,
    Off,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub favorites: BTreeSet<String>,
    pub mbps: u32,
    pub cursor: u32,
    pub muted: bool,
    pub sharp: bool,
    pub keyboard: bool,
    pub omarchy_shortcuts: bool,
    pub capture_shortcuts: bool,
    pub smart_shortcuts: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcut_owners: BTreeMap<String, ShortcutOwner>,
    pub input_method: bool,
    pub resize: bool,
    pub windowed: bool,
    pub view_only: bool,
    pub previews: bool,
    pub clipboard: bool,
    pub notifications: Notifications,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlock_command: Option<Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            favorites: BTreeSet::new(),
            mbps: 20,
            cursor: 80,
            muted: false,
            sharp: false,
            keyboard: false,
            omarchy_shortcuts: false,
            capture_shortcuts: false,
            smart_shortcuts: true,
            shortcut_owners: BTreeMap::new(),
            input_method: true,
            resize: true,
            windowed: false,
            view_only: false,
            previews: true,
            clipboard: true,
            notifications: Notifications::default(),
            unlock_command: None,
        }
    }
}

/// What a computer runs, as far as somebody has to know that before they ask it.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum System {
    /// macOS or Linux.
    #[default]
    Unix,
    Windows,
    /// It hangs on this computer, and has no Omaportal of its own.
    Iphone,
}
impl System {
    fn is_unix(&self) -> bool {
        *self == Self::Unix
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "System::is_unix")]
    pub system: System,
    #[serde(default)]
    pub settings: Settings,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Machines {
    pub default: String,
    pub machines: Vec<Machine>,
}

impl Machines {
    pub fn path() -> PathBuf {
        config().with_file_name("machines.json")
    }
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path())
    }
    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = match fs::read(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let list: Self = serde_json::from_slice(&raw).context("Invalid machines.json")?;
        list.validate()?;
        Ok(list)
    }
    pub fn validate(&self) -> Result<()> {
        let mut ids = BTreeSet::new();
        let mut hosts = BTreeSet::new();
        for m in &self.machines {
            ensure!(
                m.id.len() == 16
                    && m.id.bytes().all(|c| c.is_ascii_hexdigit())
                    && ids.insert(&m.id),
                "Invalid or duplicate machine ID"
            );
            ensure!(
                crate::connection::destination(&m.host),
                "Enter an SSH alias, hostname or user@host"
            );
            ensure!(hosts.insert(&m.host), "This computer is already saved");
            ensure!(
                (1..=100).contains(&m.settings.mbps) && (40..=150).contains(&m.settings.cursor),
                "Invalid stream settings"
            );
        }
        ensure!(
            ids.contains(&self.default) || (ids.is_empty() && self.default.is_empty()),
            "Invalid default computer"
        );
        Ok(())
    }
    pub fn by_id(&self, id: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.id == id)
    }
    // A saved ID alone must never route a stale IPC request to a new host.
    pub fn matching(&self, id: &str, host: &str) -> Option<&Machine> {
        self.by_id(id).filter(|m| m.host == host)
    }
    pub fn resolve(&self, selector: Option<&str>) -> Result<&Machine> {
        match selector {
            None => self.by_id(&self.default),
            Some(s) => match s.strip_prefix("id:") {
                Some(id) => self.by_id(id),
                None => self.machines.iter().find(|m| m.host == s),
            },
        }
        .context("This computer isn’t saved yet. Add it under Computers in omaportal launcher.")
    }
}

pub fn machine_args(args: impl Iterator<Item = String>) -> Result<(Option<String>, Vec<String>)> {
    let mut args = args;
    let mut selector = None;
    let mut rest = vec![];
    while let Some(arg) = args.next() {
        if arg == "--machine" {
            ensure!(selector.is_none(), "Duplicate --machine");
            selector = Some(args.next().context("Expected --machine HOST")?);
        } else {
            rest.push(arg)
        }
    }
    Ok((selector, rest))
}

fn write_temp(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let parent = path.parent().context("Missing destination directory")?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    Ok(tmp)
}

pub fn atomic_write(path: PathBuf, bytes: &[u8]) -> Result<()> {
    write_temp(&path, bytes)?.persist(path)?;
    Ok(())
}

pub fn atomic_write_new(path: PathBuf, bytes: &[u8]) -> Result<()> {
    write_temp(&path, bytes)?.persist_noclobber(path)?;
    Ok(())
}

impl Machine {
    /// As people call it, without the user.
    pub fn name(&self) -> &str {
        crate::trouble::name(&self.host)
    }
    pub fn selector(&self) -> String {
        format!("id:{}", self.id)
    }
    /// Then its host is only a name, and nothing about it goes over the network.
    pub fn is_phone(&self) -> bool {
        self.system == System::Iphone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_profiles_survive_upgrade() -> Result<()> {
        assert!(!Settings::default().omarchy_shortcuts);
        for (json, enabled) in [
            ("{}", false),
            (r#"{"omarchy_shortcuts":false}"#, false),
            (r#"{"omarchy_shortcuts":true}"#, true),
        ] {
            let settings: Settings = serde_json::from_str(json)?;
            assert_eq!(settings.omarchy_shortcuts, enabled);
            let saved = serde_json::to_vec(&settings)?;
            assert_eq!(
                serde_json::from_slice::<Settings>(&saved)?.omarchy_shortcuts,
                enabled
            );
        }
        let old: Settings = serde_json::from_str("{}")?;
        assert!(old.smart_shortcuts && old.shortcut_owners.is_empty() && old.input_method);
        assert!(!serde_json::to_string(&old)?.contains("shortcut_owners"));
        let own = r#"{"smart_shortcuts":false,"shortcut_owners":{"super+j":"linux","super+return":"mac"}}"#;
        let own: Settings = serde_json::from_str(own)?;
        assert!(!own.smart_shortcuts);
        assert_eq!(own.shortcut_owners["super+j"], ShortcutOwner::Desktop);
        assert_eq!(own.shortcut_owners["super+return"], ShortcutOwner::App);
        let new = serde_json::to_string(&own.shortcut_owners)?;
        assert_eq!(new, r#"{"super+j":"desktop","super+return":"app"}"#);
        Ok(())
    }

    #[test]
    fn takes_over_what_frostlight_has_saved() -> Result<()> {
        let config = tempfile::tempdir()?;
        let (old, new) = ("frostlight/machines.json", "omaportal/machines.json");
        let read = |name: &str| fs::read_to_string(config.path().join(name)).ok();
        adopt(config.path())?;
        assert_eq!(read(new), None);
        atomic_write(config.path().join(old), b"theirs")?;
        for _ in 0..2 {
            adopt(config.path())?;
            assert_eq!(read(new).as_deref(), Some("theirs"));
        }
        atomic_write(config.path().join(new), b"ours")?;
        adopt(config.path())?;
        assert_eq!(read(new).as_deref(), Some("ours"));
        assert_eq!(read(old).as_deref(), Some("theirs"));
        Ok(())
    }

    #[test]
    fn bundle_names() {
        assert!(valid("com.apple.MobileSMS"));
        for bad in ["../x", "-option", "a;open", "a b", "\n", "a%U"] {
            assert!(!valid(bad));
        }
    }

    #[test]
    fn routing_survives_edits_and_default_changes() -> Result<()> {
        let mut list: Machines = serde_json::from_str(
            r#"{"default":"0123456789abcdef","machines":[{"id":"0123456789abcdef","host":"studio","settings":{"mbps":12}},{"id":"0000000000000000","host":"user@laptop"}]}"#,
        )?;
        list.validate()?;
        let (selector, args) = machine_args(
            ["remote", "a.b", "--machine", "user@laptop"]
                .into_iter()
                .map(String::from),
        )?;
        assert_eq!(args, ["remote", "a.b"]);
        let selected = list.resolve(selector.as_deref())?;
        let stable = selected.selector();
        assert_ne!(list.resolve(None)?.selector(), stable);
        assert_eq!(list.resolve(None)?.settings.mbps, 12);
        list.default = selected.id.clone();
        list.machines[1].host = "renamed".into();
        assert!(list.matching(&list.default, "user@laptop").is_none());
        assert!(list.matching(&list.default, "renamed").is_some());
        assert_eq!(list.resolve(Some(&stable))?.host, "renamed");
        assert_eq!(list.resolve(None)?.settings.mbps, 20);
        assert!(list.resolve(Some("user@laptop")).is_err());
        list.machines[1].host = "studio".into();
        assert!(list.validate().is_err());
        list.machines[1].host = "-oBad".into();
        assert!(list.validate().is_err());
        Ok(())
    }
}
