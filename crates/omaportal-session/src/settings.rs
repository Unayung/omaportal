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
    PathBuf::from(env::var_os("HOME").unwrap())
}

/// The prefix of the installation that this program belongs to: ~/.local, or
/// /usr for a package. None for a build that runs where it was made.
pub fn installation() -> Option<PathBuf> {
    prefix(&env::current_exe().ok()?)
}

fn prefix(exe: &Path) -> Option<PathBuf> {
    let programs = exe.parent()?;
    let prefix = programs.parent()?.parent()?;
    programs
        .ends_with("lib/omaportal")
        .then(|| prefix.to_owned())
}

/// What menu entries and other programs run.
pub fn command() -> PathBuf {
    installation()
        .unwrap_or_else(|| home().join(".local"))
        .join("bin/omaportal")
}

fn xdg_home(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn data() -> PathBuf {
    xdg_home("XDG_DATA_HOME", ".local/share")
}

pub fn cache() -> PathBuf {
    xdg_home("XDG_CACHE_HOME", ".cache")
}

pub fn config_home() -> PathBuf {
    xdg_home("XDG_CONFIG_HOME", ".config")
}

/// Where sockets are, and whatever else ends with the session.
pub fn runtime() -> Option<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    runtime.filter(|path| path.is_absolute())
}

pub fn config() -> PathBuf {
    config_home().join("omaportal/settings.json")
}

/// Omaportal began as Frostlight. Takes over the computers that it has saved,
/// once, and leaves its file as it is.
pub fn move_in() {
    if env::var_os("HOME").is_none() {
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
    Mac,
    Linux,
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

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub host: String,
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
            ensure!(hosts.insert(&m.host), "This Mac is already saved");
            ensure!(
                (1..=100).contains(&m.settings.mbps) && (40..=150).contains(&m.settings.cursor),
                "Invalid stream settings"
            );
        }
        ensure!(
            ids.contains(&self.default) || (ids.is_empty() && self.default.is_empty()),
            "Invalid default Mac"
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

// Desktop entries decode string escapes before parsing quoted Exec arguments.
pub fn desktop_exec(exe: &Path) -> Result<String> {
    let path = exe.to_str().context("Invalid launcher path")?;
    ensure!(!path.contains(['\n', '\r']), "Invalid launcher path");
    let mut value = String::from("\"");
    for ch in path.chars() {
        match ch {
            '\\' => value.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                value.push_str(r"\\");
                value.push(ch);
            }
            '%' => value.push_str("%%"),
            _ => value.push(ch),
        }
    }
    value.push('"');
    Ok(value)
}

pub fn desktop_name(raw: &str) -> String {
    raw.replace(['\n', '\r', '\\'], " ")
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
    pub fn pin_id(&self, bundle: &str) -> String {
        format!("omaportal-app-{}-{bundle}", self.id)
    }
    pub fn icon(&self, bundle: &str) -> PathBuf {
        PathBuf::from(format!("omaportal/icons/{}-{bundle}.png", self.id))
    }
    pub fn desktop_command(&self, bundle: &str) -> Result<String> {
        ensure!(valid(bundle), "Invalid bundle");
        Ok(format!(
            "{} remote {bundle} --machine {}",
            desktop_exec(&command())?,
            self.selector()
        ))
    }
    pub fn mirror_id(&self, bundle: &str) -> String {
        format!("omaportal-mirror-{}-{bundle}", self.id)
    }
    pub fn mirror_icon(&self, bundle: &str) -> PathBuf {
        PathBuf::from(format!("omaportal/mirrors/{}.png", self.mirror_id(bundle)))
    }
    pub fn mirror_identity(
        &self,
        root: &Path,
        bundle: &str,
        app: &str,
        icon: &[u8],
    ) -> Result<String> {
        ensure!(valid(bundle), "Invalid bundle");
        let apps = root.join("applications");
        let pinned = self.pin_id(bundle);
        if apps.join(format!("{pinned}.desktop")).is_file() {
            return Ok(pinned);
        }
        let id = self.mirror_id(bundle);
        ensure!(icon.starts_with(b"\x89PNG\r\n\x1a\n"), "No app icon");
        let png = root.join(self.mirror_icon(bundle));
        let name = desktop_name(app);
        let desktop = format!(
            "[Desktop Entry]\nType=Application\nName={name} ({})\nNoDisplay=true\nExec={}\nIcon={}\nStartupWMClass={id}\n",
            self.host,
            self.desktop_command(bundle)?,
            png.display()
        );
        let file = apps.join(format!("{id}.desktop"));
        if let Ok(previous) = fs::read_to_string(&file) {
            ensure!(
                previous.contains("\nNoDisplay=true\n")
                    && previous.contains(&format!("\nStartupWMClass={id}\n")),
                "Existing entry is not an omaportal mirror"
            );
        }
        for (path, bytes) in [(png, icon), (file, desktop.as_bytes())] {
            if fs::read(&path).ok().as_deref() != Some(bytes) {
                atomic_write(path, bytes)?;
            }
        }
        Ok(id)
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
        assert_eq!(own.shortcut_owners["super+j"], ShortcutOwner::Linux);
        assert_eq!(own.shortcut_owners["super+return"], ShortcutOwner::Mac);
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
        assert_ne!(list.resolve(None)?.pin_id("a.b"), selected.pin_id("a.b"));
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

    #[test]
    fn programs_know_their_installation() {
        for (exe, expected) in [
            (
                "/data/sam/.local/lib/omaportal/omaportal",
                Some("/data/sam/.local"),
            ),
            ("/usr/lib/omaportal/omaportal-launcher", Some("/usr")),
            // Replaced by an update while it runs.
            ("/usr/lib/omaportal/omaportal (deleted)", Some("/usr")),
            ("/src/omaportal/target/release/omaportal", None),
            ("/omaportal", None),
        ] {
            assert_eq!(
                prefix(Path::new(exe)).as_deref(),
                expected.map(Path::new),
                "{exe}"
            );
        }
    }

    #[test]
    fn desktop_escaping() -> Result<()> {
        assert_eq!(
            desktop_exec(Path::new("/home/A B%u/$USER"))?,
            r#""/home/A B%%u/\\$USER""#
        );
        assert!(desktop_exec(Path::new("/tmp/\nOther")).is_err());
        Ok(())
    }
}
