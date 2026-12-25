//! Desktop entries. Hidden ones give mirrors their name and icon in docks and
//! window switchers.
use super::*;
use crate::settings::{atomic_write, atomic_write_new, command, data, home};
use std::{fs, path::Path};

/// Where people find them.
pub const MENU: &str = "app menu";

impl Pins {
    pub fn here() -> Self {
        Self::within(data())
    }
    fn within(data: PathBuf) -> Self {
        let apps = data.join("applications");
        Self { apps, data }
    }

    fn desktop(&self, m: &Machine) -> PathBuf {
        self.entry(&desktop_id(m))
    }
    fn entry(&self, id: &str) -> PathBuf {
        self.apps.join(format!("{id}.desktop"))
    }
    fn pin_icon(&self, m: &Machine, bundle: &str) -> PathBuf {
        let name = format!("omaportal/icons/{}-{bundle}.png", m.id);
        self.data.join(name)
    }
    fn mirror_icon(&self, m: &Machine, bundle: &str) -> PathBuf {
        let name = format!("omaportal/mirrors/{}.png", mirror_id(m, bundle));
        self.data.join(name)
    }

    pub fn pinned(&self, m: &Machine, bundle: &str) -> bool {
        if bundle == DESKTOP {
            return own_desktop(&self.desktop(m), &m.id).is_some();
        }
        self.entry(&pin_id(m, bundle)).is_file()
    }

    pub fn pin_desktop(&self, m: &Machine) -> Result<()> {
        let path = self.desktop(m);
        let text = desktop_contents(m)?;
        match own_desktop(&path, &m.id) {
            Some(current) if current == text => Ok(()),
            Some(_) => atomic_write(path, text.as_bytes()),
            // Refuse collisions, including dangling symlinks and concurrent creates.
            None => {
                atomic_write_new(path, text.as_bytes()).context("Cannot create desktop shortcut")
            }
        }
    }

    pub(super) fn pin_app(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<()> {
        let id = pin_id(m, bundle);
        let icon_file = self.pin_icon(m, bundle);
        atomic_write(icon_file.clone(), icon)?;
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={} ({})\nComment=Open with omaportal\nExec={}\nIcon={}\nStartupWMClass={id}\nCategories=Network;RemoteAccess;\nX-Omaportal-App=true\n",
            one_line(name),
            m.host,
            open(m, bundle)?,
            icon_file.display()
        );
        atomic_write(self.entry(&id), entry.as_bytes())
    }

    pub(super) fn unpin(&self, m: &Machine, bundle: &str) -> Result<()> {
        if bundle == DESKTOP {
            let path = self.desktop(m);
            ensure!(
                own_desktop(&path, &m.id).is_some(),
                "Not an omaportal desktop shortcut"
            );
            return Ok(fs::remove_file(path)?);
        }
        let entry = self.entry(&pin_id(m, bundle));
        ensure!(
            fs::read_to_string(&entry)?.contains(OWN_APP),
            "Existing launcher is not owned by omaportal"
        );
        fs::remove_file(entry)?;
        let _ = fs::remove_file(self.pin_icon(m, bundle));
        Ok(())
    }

    /// Calls this for every pinned app of a computer.
    fn each(&self, m: &Machine, mut change: impl FnMut(&str, &str) -> Result<()>) -> Result<()> {
        if !self.apps.exists() {
            return Ok(());
        }
        let prefix = pin_id(m, "");
        for item in fs::read_dir(&self.apps)? {
            let name = item?.file_name();
            let bundle = name
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix)?.strip_suffix(".desktop"));
            let Some(bundle) = bundle.filter(|bundle| valid(bundle)) else {
                continue;
            };
            let entry = fs::read_to_string(self.apps.join(&name))?;
            if entry.contains(OWN_APP) {
                change(bundle, &entry)?;
            }
        }
        Ok(())
    }

    pub(super) fn forget(&self, m: &Machine) -> Result<()> {
        if self.pinned(m, DESKTOP) {
            self.unpin(m, DESKTOP)?;
        }
        self.each(m, |bundle, _| self.unpin(m, bundle))
    }

    pub(super) fn rename(&self, m: &Machine, host: &str) -> Result<()> {
        self.each(m, |bundle, entry| {
            let named = |host: &str| format!(" ({host})\nComment=");
            let entry = entry.replace(&named(&m.host), &named(host));
            atomic_write(self.entry(&pin_id(m, bundle)), entry.as_bytes())
        })
    }

    pub(super) fn refresh(&self, m: &Machine) -> Result<()> {
        let places = [home().join(".local"), "/usr".into()].map(|p| p.join("bin/omaportal"));
        self.each(m, |bundle, entry| match moved(entry, &command(), &places) {
            Some(entry) => atomic_write(self.entry(&pin_id(m, bundle)), entry.as_bytes()),
            None => Ok(()),
        })
    }

    /// How the desktop recognizes windows of this app. Unless it is pinned,
    /// they need an entry that nobody sees in a menu.
    pub fn introduce(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<String> {
        ensure!(valid(bundle), "Invalid bundle");
        if self.pinned(m, bundle) {
            return Ok(pin_id(m, bundle));
        }
        let id = mirror_id(m, bundle);
        ensure!(icon.starts_with(PNG), "No app icon");
        let png = self.mirror_icon(m, bundle);
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={} ({})\nNoDisplay=true\nExec={}\nIcon={}\nStartupWMClass={id}\n",
            one_line(name),
            m.host,
            open(m, bundle)?,
            png.display()
        );
        let file = self.entry(&id);
        if let Ok(previous) = fs::read_to_string(&file) {
            ensure!(
                previous.contains("\nNoDisplay=true\n")
                    && previous.contains(&format!("\nStartupWMClass={id}\n")),
                "Existing entry is not an omaportal mirror"
            );
        }
        for (path, bytes) in [(png, icon), (file, entry.as_bytes())] {
            if fs::read(&path).ok().as_deref() != Some(bytes) {
                atomic_write(path, bytes)?;
            }
        }
        Ok(id)
    }

    /// The same for an app that may have been here before.
    pub fn known(&self, m: &Machine, bundle: &str) -> String {
        if bundle == DESKTOP {
            return desktop_id(m);
        }
        let mirror = mirror_id(m, bundle);
        match !self.pinned(m, bundle) && self.entry(&mirror).is_file() {
            true => mirror,
            false => pin_id(m, bundle),
        }
    }

    /// The name of such an app, without the computer.
    pub fn name(&self, m: &Machine, bundle: &str) -> Option<String> {
        let entry = fs::read_to_string(self.entry(&self.known(m, bundle))).ok()?;
        let name = entry.lines().find_map(|line| line.strip_prefix("Name="))?;
        let suffix = format!(" ({})", m.host);
        Some(name.strip_suffix(&suffix).unwrap_or(name).to_owned())
    }

    pub fn icon(&self, m: &Machine, bundle: &str) -> Vec<u8> {
        let pin = self.pin_icon(m, bundle);
        let icon = if pin.is_file() {
            pin
        } else {
            self.mirror_icon(m, bundle)
        };
        fs::read(icon).unwrap_or_default()
    }
}

const OWN_APP: &str = "\nX-Omaportal-App=true\n";

fn desktop_id(m: &Machine) -> String {
    format!("omaportal-desktop-{}", m.id)
}
fn pin_id(m: &Machine, bundle: &str) -> String {
    format!("omaportal-app-{}-{bundle}", m.id)
}
fn mirror_id(m: &Machine, bundle: &str) -> String {
    format!("omaportal-mirror-{}-{bundle}", m.id)
}

fn own_desktop(path: &Path, id: &str) -> Option<String> {
    let marker = format!("X-Omaportal-Desktop={id}");
    path.symlink_metadata().ok().filter(|m| m.is_file())?;
    fs::read_to_string(path)
        .ok()
        .filter(|s| s.lines().any(|line| line == marker))
}

fn desktop_contents(m: &Machine) -> Result<String> {
    let exe = quoted(&command())?;
    // Leave windowed mode unset so the viewer reads today's defaults.
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment=Mirror the main display of {} with omaportal\nExec={exe} desktop --machine {}\nIcon=omaportal\nStartupWMClass={}\nCategories=Network;RemoteAccess;\nKeywords=Mac;Desktop;Screen;Share;Remote;Omaportal;\nX-Omaportal-Desktop={}\n",
        desktop_label(m),
        m.host,
        m.selector(),
        desktop_id(m),
        m.id
    ))
}

fn open(m: &Machine, bundle: &str) -> Result<String> {
    let exe = quoted(&command())?;
    Ok(format!("{exe} remote {bundle} --machine {}", m.selector()))
}

/// Pins outlive a move of Omaportal, such as from ~/.local to a package.
fn moved(entry: &str, command: &Path, places: &[PathBuf]) -> Option<String> {
    let line = entry.lines().find(|line| line.starts_with("Exec="))?;
    let (program, rest) = line["Exec=".len()..].split_once(" remote ")?;
    let gone = |place: &PathBuf| {
        place != command && !place.exists() && quoted(place).is_ok_and(|p| p == program)
    };
    places.iter().find(|place| gone(place))?;
    let now = format!("Exec={} remote {rest}", quoted(command).ok()?);
    Some(entry.replacen(line, &now, 1))
}

// Desktop entries decode string escapes before parsing quoted Exec arguments.
fn quoted(exe: &Path) -> Result<String> {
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

fn one_line(name: &str) -> String {
    name.replace(['\n', '\r', '\\'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, process::Command};

    fn machine(id: &str, host: &str) -> Machine {
        Machine {
            id: id.into(),
            host: host.into(),
            ..Default::default()
        }
    }

    fn validate(file: &Path) {
        let status = Command::new("desktop-file-validate").arg(file).status();
        assert!(status.unwrap().success());
    }

    #[test]
    fn desktop_entry_round_trip() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pins = Pins::within(root.path().into());
        let id = "test.omaportal.Example";
        let m = machine("0123456789abcdef", "studio");
        let file = pins.entry("omaportal-app-0123456789abcdef-test.omaportal.Example");
        assert!(pins.toggle(&m, id, "Example", b"\x89PNG")?);
        let entry = fs::read_to_string(&file)?;
        assert!(entry.contains("Name=Example (studio)"));
        assert!(entry.contains("remote test.omaportal.Example --machine id:0123456789abcdef"));
        validate(&file);
        assert_eq!(pins.name(&m, id).as_deref(), Some("Example"));
        assert_eq!(pins.icon(&m, id), b"\x89PNG");
        let changes = Changes {
            renamed: Some((&m, "book")),
            ..Default::default()
        };
        pins.sync(&Machines::default(), changes)?;
        assert!(fs::read_to_string(&file)?.contains("Name=Example (book)\n"));
        assert!(!pins.toggle(&m, id, "Example", &[])?);
        assert!(!file.exists() && pins.icon(&m, id).is_empty());
        assert!(pins.toggle(&m, id, "Example", b"GIF").is_err());
        assert!(pins.toggle(&m, "../x", "Example", b"\x89PNG").is_err());
        fs::write(&file, "other entry")?;
        assert!(pins.toggle(&m, id, "Example", &[]).is_err());
        let changes = Changes {
            removed: Some(&m),
            ..Default::default()
        };
        pins.sync(&Machines::default(), changes)?;
        assert_eq!(fs::read_to_string(&file)?, "other entry");
        Ok(())
    }

    #[test]
    fn pins_outlive_a_move() {
        let entry = |program: &str| {
            format!("[Desktop Entry]\nExec={program} remote com.a --machine id:1\nIcon=a\n")
        };
        let now = Path::new("/usr/bin/true");
        let places = [
            "/nowhere/b in".into(),
            now.to_owned(),
            "/usr/bin/env".into(),
        ];
        let new = Some(entry(r#""/usr/bin/true""#));
        assert_eq!(moved(&entry(r#""/nowhere/b in""#), now, &places), new);
        // Up to date, still there or someone's own.
        for program in ["/usr/bin/true", "/usr/bin/env", "/nowhere/else"] {
            assert_eq!(moved(&entry(&format!("\"{program}\"")), now, &places), None);
        }
        assert_eq!(moved(&entry("env A=1 omaportal"), now, &places), None);
        assert_eq!(moved("[Desktop Entry]\n", now, &places), None);
    }

    #[test]
    fn main_pin_follows_machine_and_current_defaults() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pins = Pins::within(dir.path().into());
        let sync = |saved: &Machines| pins.sync(saved, Changes::default());
        let mut m = machine("0123456789abcdef", "studio");
        m.settings.windowed = true;
        let file = pins.desktop(&m);
        assert!(!pins.pinned(&m, DESKTOP));
        for _ in 0..2 {
            pins.pin_desktop(&m)?;
            assert!(pins.pinned(&m, DESKTOP));
        }
        validate(&file);
        let text = fs::read_to_string(&file)?;
        assert!(text.contains("\nName=Desktop (studio)\n"));
        assert!(text.contains("\nStartupWMClass=omaportal-desktop-0123456789abcdef\n"));
        let exe = quoted(&command())?;
        assert!(text.contains(&format!(
            "\nExec={exe} desktop --machine id:0123456789abcdef\n"
        )));
        let other = machine("1123456789abcdef", "book");
        let mut saved = Machines {
            default: other.id.clone(),
            machines: vec![m.clone(), other.clone()],
        };
        sync(&saved)?;
        assert!(!pins.pinned(&other, DESKTOP));
        pins.pin_desktop(&other)?;
        saved.machines[0].host = "renamed".into();
        sync(&saved)?;
        assert!(fs::read_to_string(&file)?.contains("Name=Desktop (renamed)"));
        saved.machines.remove(0);
        let changes = Changes {
            removed: Some(&m),
            ..Default::default()
        };
        pins.sync(&saved, changes)?;
        assert!(!file.exists());
        assert!(!pins.toggle(&other, DESKTOP, "", &[])?);
        assert!(!pins.desktop(&other).exists());
        Ok(())
    }

    #[test]
    fn refuses_unowned_files_and_links() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pins = Pins::within(dir.path().into());
        let m = machine("0123456789abcdef", "studio");
        let file = pins.desktop(&m);
        fs::create_dir_all(file.parent().unwrap())?;
        let external = dir.path().join("other");
        fs::write(&external, desktop_contents(&m)?)?;
        let unrelated = "X-Omaportal-Desktop=1123456789abcdef\n";
        fs::write(&file, unrelated)?;
        for link in [false, true] {
            if link {
                fs::remove_file(&file)?;
                symlink(&external, &file)?;
            }
            assert!(!pins.pinned(&m, DESKTOP));
            assert!(pins.pin_desktop(&m).is_err());
            assert!(pins.unpin(&m, DESKTOP).is_err());
            let changes = Changes {
                removed: Some(&m),
                ..Default::default()
            };
            pins.sync(&Machines::default(), changes)?;
            assert_eq!(file.is_symlink(), link);
            assert_eq!(
                fs::read_to_string(&file)?,
                if link {
                    desktop_contents(&m)?
                } else {
                    unrelated.into()
                }
            );
        }
        fs::remove_file(external)?;
        assert!(pins.pin_desktop(&m).is_err());
        assert!(file.is_symlink());
        Ok(())
    }

    #[test]
    fn mirrors_have_a_name_and_an_icon() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let pins = Pins::within(dir.path().into());
        let m = machine("1234567890abcdef", "studio");
        let id = "omaportal-mirror-1234567890abcdef-org.example.App";
        let introduce = || pins.introduce(&m, "org.example.App", "Exam\nple", PNG);
        // As if it was pinned, so that a pin that comes later fits.
        let pinned = "omaportal-app-1234567890abcdef-org.example.App";
        assert_eq!(pins.known(&m, "org.example.App"), pinned);
        for _ in 0..2 {
            assert_eq!(introduce()?, id);
        }
        validate(&pins.entry(id));
        assert_eq!(pins.known(&m, "org.example.App"), id);
        assert_eq!(
            pins.name(&m, "org.example.App").as_deref(),
            Some("Exam ple")
        );
        assert_eq!(pins.icon(&m, "org.example.App"), PNG);
        assert!(!pins.pinned(&m, "org.example.App"));
        assert!(pins.introduce(&m, "../other", "Other", PNG).is_err());
        assert!(pins.introduce(&m, "org.Other", "Other", b"").is_err());
        pins.toggle(&m, "org.example.App", "Example", PNG)?;
        assert_eq!(introduce()?, pinned);
        assert_eq!(
            pins.known(&m, DESKTOP),
            "omaportal-desktop-1234567890abcdef"
        );
        Ok(())
    }

    #[test]
    fn desktop_escaping() -> Result<()> {
        assert_eq!(
            quoted(Path::new("/home/A B%u/$USER"))?,
            r#""/home/A B%%u/\\$USER""#
        );
        assert!(quoted(Path::new("/tmp/\nOther")).is_err());
        Ok(())
    }
}
