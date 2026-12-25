//! Small apps. macOS takes the name and icon of a window from the app that it
//! belongs to, and the Dock and Spotlight show apps only. The program in each of
//! them is the viewer. That is a copy, which takes no room of its own on APFS.
use super::*;
use crate::settings::{atomic_write, data, home, program};
use std::{
    env, fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

/// Where people find them.
pub const MENU: &str = "Applications folder";

const VIEWER: &str = "omaportal-viewer";
/// The start of all their identifiers.
const FAMILY: &str = "io.github.unayung.omaportal.on";
const MACHINE: &str = "OmaportalMachine";
const BUNDLE: &str = "OmaportalBundle";

impl Pins {
    pub fn here() -> Self {
        Self {
            apps: home().join("Applications"),
            data: data(),
        }
    }

    /// Where apps are that nobody has pinned. Each has a folder of its own, since
    /// their files have the name that people see.
    fn hidden(&self, m: &Machine, bundle: &str) -> PathBuf {
        let mirrors = self.data.join("omaportal/mirrors");
        mirrors.join(format!("{}-{bundle}", m.id))
    }

    fn pin(&self, m: &Machine, bundle: &str) -> Option<PathBuf> {
        find(&self.apps, |of| of == (&m.id, bundle)).pop()
    }

    pub fn pinned(&self, m: &Machine, bundle: &str) -> bool {
        self.pin(m, bundle).is_some()
    }

    pub fn pin_desktop(&self, m: &Machine) -> Result<()> {
        self.keep(m, DESKTOP, &desktop_label(m), &own_icon())
    }

    pub(super) fn pin_app(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<()> {
        self.keep(m, bundle, &format!("{name} ({})", m.host), &icns(icon)?)
    }

    fn keep(&self, m: &Machine, bundle: &str, label: &str, icon: &[u8]) -> Result<()> {
        let before = self.pin(m, bundle);
        let app = self.apps.join(file_name(label));
        ensure!(
            before.as_ref() == Some(&app) || app.symlink_metadata().is_err(),
            "Your Applications folder already has {}",
            file_name(label)
        );
        if let Some(before) = before.filter(|before| *before != app) {
            fs::rename(before, &app)?;
        }
        make(&app, m, bundle, label, icon)?;
        // One of them is enough. A window that is open keeps working without it.
        let _ = fs::remove_dir_all(self.hidden(m, bundle));
        Ok(())
    }

    pub(super) fn unpin(&self, m: &Machine, bundle: &str) -> Result<()> {
        let app = self.pin(m, bundle).context("It isn’t pinned")?;
        Ok(fs::remove_dir_all(app)?)
    }

    pub(super) fn forget(&self, m: &Machine) -> Result<()> {
        let mirrors = fs::read_dir(self.data.join("omaportal/mirrors"));
        let mirrors = mirrors
            .into_iter()
            .flatten()
            .flatten()
            .map(|dir| dir.path());
        for folder in mirrors.chain([self.apps.clone()]) {
            for app in find(&folder, |(id, _)| id == m.id) {
                fs::remove_dir_all(app)?;
            }
            // Only if nothing is left in it.
            if folder != self.apps {
                let _ = fs::remove_dir(folder);
            }
        }
        Ok(())
    }

    pub(super) fn rename(&self, m: &Machine, host: &str) -> Result<()> {
        for app in find(&self.apps, |(id, bundle)| id == m.id && bundle != DESKTOP) {
            let info = Info::of(&app).context("Unreadable app")?;
            if let Some(name) = info.name.strip_suffix(&format!(" ({})", m.host)) {
                let icon = fs::read(app.join(ICON))?;
                self.keep(m, &info.bundle, &format!("{name} ({host})"), &icon)?;
            }
        }
        Ok(())
    }

    pub(super) fn refresh(&self, m: &Machine) -> Result<()> {
        for app in find(&self.apps, |(id, _)| id == m.id) {
            renew(&app)?;
        }
        Ok(())
    }

    /// The app that a window of this one belongs to.
    pub fn introduce(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<String> {
        ensure!(valid(bundle), "Invalid bundle");
        if let Some(app) = self.pin(m, bundle) {
            renew(&app)?;
            return path(app);
        }
        ensure!(icon.starts_with(PNG), "No app icon");
        self.hide(m, bundle, &format!("{name} ({})", m.host), &icns(icon)?)
    }

    fn hide(&self, m: &Machine, bundle: &str, label: &str, icon: &[u8]) -> Result<String> {
        let folder = self.hidden(m, bundle);
        let app = folder.join(file_name(label));
        for other in find(&folder, |_| true) {
            if other != app {
                fs::remove_dir_all(other)?;
            }
        }
        make(&app, m, bundle, label, icon)?;
        path(app)
    }

    /// The same for one that may have been here before. Empty if it wasn’t.
    pub fn known(&self, m: &Machine, bundle: &str) -> String {
        let found = self.pin(m, bundle);
        let hidden = || find(&self.hidden(m, bundle), |of| of == (&m.id, bundle)).pop();
        let app = found.or_else(hidden).filter(|app| renew(app).is_ok());
        let app = app.and_then(|app| path(app).ok());
        app.or_else(|| {
            let desktop = || self.hide(m, bundle, &desktop_label(m), &own_icon());
            (bundle == DESKTOP).then(desktop)?.ok()
        })
        .unwrap_or_default()
    }

    /// The name of such an app, without the computer.
    pub fn name(&self, m: &Machine, bundle: &str) -> Option<String> {
        let name = Info::of(Path::new(&self.known(m, bundle)))?.name;
        let suffix = format!(" ({})", m.host);
        Some(name.strip_suffix(&suffix).unwrap_or(&name).to_owned())
    }

    pub fn icon(&self, m: &Machine, bundle: &str) -> Vec<u8> {
        let icon = fs::read(Path::new(&self.known(m, bundle)).join(ICON));
        let icon = icon.unwrap_or_default();
        icon.get(ICNS_HEAD..).unwrap_or_default().to_vec()
    }
}

/// What the small app that this program is part of opens, as its arguments.
pub fn own_request() -> Option<Vec<String>> {
    let app = own_app()?;
    let Info {
        machine, bundle, ..
    } = Info::of(&app)?;
    let mut args = vec!["--machine".to_owned(), format!("id:{machine}")];
    match bundle.as_str() {
        DESKTOP => args.push("desktop".into()),
        bundle => args.extend(["remote".into(), bundle.into()]),
    }
    Some(args)
}

/// The same app with the program that is installed now, if this is an older one.
pub fn renewed() -> Option<PathBuf> {
    let app = own_app()?;
    renew(&app).ok()?.then(|| app.join(PROGRAM))
}

fn own_app() -> Option<PathBuf> {
    let app = enclosing(&env::current_exe().ok()?)?;
    Info::of(&app).is_some().then_some(app)
}

/// The app that has this program in the usual place.
pub(crate) fn enclosing(program: &Path) -> Option<PathBuf> {
    let contents = program.parent()?.parent()?;
    let app = contents.parent()?;
    (contents.ends_with("Contents") && app.extension()? == "app").then(|| app.to_owned())
}

const INFO: &str = "Contents/Info.plist";
const ICON: &str = "Contents/Resources/icon.icns";
const PROGRAM: &str = "Contents/MacOS/omaportal-viewer";

struct Info {
    name: String,
    machine: String,
    bundle: String,
}
impl Info {
    /// None for all other apps.
    fn of(app: &Path) -> Option<Self> {
        let text = fs::read_to_string(app.join(INFO)).ok()?;
        let value = |key: &str| {
            let (_, rest) = text.split_once(&format!("<key>{key}</key><string>"))?;
            Some(plain(rest.split_once("</string>")?.0))
        };
        value("CFBundleIdentifier")?.strip_prefix(FAMILY)?;
        Some(Self {
            name: value("CFBundleName")?,
            machine: value(MACHINE)?,
            bundle: value(BUNDLE)?,
        })
    }
}

/// Our apps in a folder that are for this computer and bundle.
fn find(folder: &Path, wanted: impl Fn((&str, &str)) -> bool) -> Vec<PathBuf> {
    let items = fs::read_dir(folder).into_iter().flatten().flatten();
    let apps = items.map(|item| item.path()).filter(|path| {
        path.extension().is_some_and(|kind| kind == "app")
            && Info::of(path).is_some_and(|info| wanted((&info.machine, &info.bundle)))
    });
    apps.collect()
}

fn path(app: PathBuf) -> Result<String> {
    let text = app.into_os_string().into_string();
    text.ok().context("Unsupported folder name")
}

/// What Finder shows, and what comes before the end of it.
fn file_name(label: &str) -> String {
    let name: String = label
        .chars()
        .map(|c| if c == '/' || c.is_control() { '-' } else { c })
        .collect();
    let mut name = name.trim_start_matches('.').to_owned();
    while name.len() > 240 {
        name.pop();
    }
    format!("{name}.app")
}

/// Writes what is missing or different.
fn make(app: &Path, m: &Machine, bundle: &str, label: &str, icon: &[u8]) -> Result<()> {
    ensure!(
        app.components().all(|part| part != Component::ParentDir),
        "Invalid app name"
    );
    let id = match bundle {
        DESKTOP => format!("{FAMILY}.{}", m.id),
        bundle => format!("{FAMILY}.{}.{bundle}", m.id),
    };
    let name = marked(label);
    let info = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleName</key><string>{name}</string>
<key>CFBundleDisplayName</key><string>{name}</string>
<key>CFBundleExecutable</key><string>{VIEWER}</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleVersion</key><string>{version}</string>
<key>LSUIElement</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>{MACHINE}</key><string>{machine}</string>
<key>{BUNDLE}</key><string>{bundle}</string>
</dict></plist>
"#,
        machine = m.id,
        version = env!("CARGO_PKG_VERSION"),
    );
    for (part, bytes) in [(ICON, icon), (INFO, info.as_bytes())] {
        let file = app.join(part);
        if fs::read(&file).ok().as_deref() != Some(bytes) {
            atomic_write(file, bytes)?;
        }
    }
    renew(app)?;
    Ok(())
}

/// What all of them have a copy of. For tests, any program will do.
fn installed() -> PathBuf {
    let own = env::current_exe().ok().filter(|_| cfg!(test));
    own.unwrap_or_else(|| program(VIEWER))
}

/// Brings the program up to date. Says whether it was another one.
fn renew(app: &Path) -> Result<bool> {
    let installed = installed();
    let copy = app.join(PROGRAM);
    // Copies keep the time.
    let mark = |file: &Path| fs::metadata(file).map(|m| (m.len(), m.mtime(), m.mtime_nsec()));
    let Ok(wanted) = mark(&installed) else {
        // Better an old one than none.
        ensure!(
            copy.is_file(),
            "Omaportal isn’t complete. Install it again."
        );
        return Ok(false);
    };
    if mark(&copy).is_ok_and(|found| found == wanted) {
        return Ok(false);
    }
    let folder = copy.parent().unwrap();
    fs::create_dir_all(folder)?;
    // Never into the old file. macOS stops a program whose file changes.
    let fresh = tempfile::Builder::new().prefix(".new").tempdir_in(folder)?;
    let fresh = fresh.path().join(VIEWER);
    fs::copy(&installed, &fresh)?;
    fs::File::options()
        .write(true)
        .open(&fresh)?
        .set_modified(fs::metadata(&installed)?.modified()?)?;
    fs::rename(fresh, copy)?;
    Ok(true)
}

/// Text inside of a property list, and back.
pub(crate) fn marked(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn plain(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Before the picture in a file with a single one.
const ICNS_HEAD: usize = 16;
/// Icons of apps have a format of their own, which can contain a PNG as it is.
fn icns(png: &[u8]) -> Result<Vec<u8>> {
    let side = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    let kind = match side(16).filter(|width| Some(*width) == side(20)) {
        Some(16) => b"icp4",
        Some(32) => b"ic11",
        Some(64) => b"ic12",
        Some(128) => b"ic07",
        Some(256) => b"ic08",
        Some(512) => b"ic09",
        Some(1024) => b"ic10",
        _ => anyhow::bail!("Unsupported size of an app icon"),
    };
    let size = |extra: usize| (u32::try_from(png.len() + extra)).map(u32::to_be_bytes);
    let mut icns = b"icns".to_vec();
    icns.extend(size(ICNS_HEAD)?);
    icns.extend(kind);
    icns.extend(size(8)?);
    icns.extend(png);
    Ok(icns)
}

fn own_icon() -> Vec<u8> {
    let app = enclosing(&program("omaportal"));
    let icon = app.map(|app| fs::read(app.join("Contents/Resources/Omaportal.icns")));
    icon.and_then(Result::ok).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn pins(root: &Path) -> Pins {
        Pins {
            apps: root.join("Applications"),
            data: root.join("Library"),
        }
    }
    fn machine(id: &str, host: &str) -> Machine {
        Machine {
            id: id.into(),
            host: host.into(),
            ..Default::default()
        }
    }
    /// As small as a picture can be that says how large it is.
    fn png(side: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(side.to_be_bytes());
        png.extend(side.to_be_bytes());
        png
    }
    /// Reads it the way macOS does.
    fn info(app: &Path, key: &str) -> String {
        let mut tool = Command::new("/usr/bin/plutil");
        tool.args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join(INFO));
        let said = tool.output().unwrap();
        assert!(said.status.success(), "{app:?} {key}");
        String::from_utf8(said.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    }
    fn names(folder: &Path) -> Vec<String> {
        let items = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<_> = items
            .map(|item| item.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_pin_is_an_app_with_the_viewer_in_it() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pins = pins(root.path());
        let m = machine("0123456789abcdef", "studio");
        let id = "org.example.App";
        let toggle = |name: &str| pins.toggle(&m, id, name, &png(64));
        let hidden = PathBuf::from(pins.introduce(&m, id, "A & B", &png(64))?);
        assert_eq!(pins.known(&m, id), hidden.to_str().unwrap());
        assert!(!pins.pinned(&m, id) && hidden.starts_with(&pins.data));

        assert!(toggle("A & B")?);
        assert!(pins.pinned(&m, id) && !hidden.exists());
        let app = pins.apps.join("A & B (studio).app");
        assert_eq!(
            pins.introduce(&m, id, "Other", &png(64))?,
            app.to_str().unwrap()
        );
        assert_eq!(info(&app, "CFBundleName"), "A & B (studio)");
        assert_eq!(
            info(&app, "CFBundleIdentifier"),
            "io.github.unayung.omaportal.on.0123456789abcdef.org.example.App"
        );
        assert_eq!(info(&app, "CFBundleExecutable"), VIEWER);
        assert_eq!(pins.name(&m, id).as_deref(), Some("A & B"));
        assert_eq!(pins.icon(&m, id), png(64));
        assert!(app.join(PROGRAM).metadata()?.mode() & 0o100 != 0);

        let changes = Changes {
            renamed: Some((&m, "book")),
            ..Default::default()
        };
        pins.sync(&Machines::default(), changes)?;
        assert_eq!(names(&pins.apps), ["A & B (book).app"]);
        assert_eq!(
            info(&pins.apps.join("A & B (book).app"), "CFBundleName"),
            "A & B (book)"
        );
        assert!(!toggle("A & B")?);
        assert!(names(&pins.apps).is_empty() && !pins.pinned(&m, id));
        Ok(())
    }

    #[test]
    fn other_apps_are_left_alone() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pins = pins(root.path());
        let m = machine("0123456789abcdef", "studio");
        let theirs = pins.apps.join("Example (studio).app");
        atomic_write(theirs.join(INFO), b"<plist>theirs</plist>")?;
        assert!(pins.toggle(&m, "org.Example", "Example", &png(64)).is_err());
        let changes = Changes {
            removed: Some(&m),
            ..Default::default()
        };
        pins.sync(&Machines::default(), changes)?;
        assert_eq!(names(&pins.apps), ["Example (studio).app"]);
        assert_eq!(fs::read(theirs.join(INFO))?, b"<plist>theirs</plist>");
        for bundle in ["../x", "a/b", ""] {
            assert!(pins.introduce(&m, bundle, "Example", &png(64)).is_err());
        }
        // A name can't lead out of the folder.
        let app = pins.introduce(&m, "org.Example", "../../a\n:b", &png(64))?;
        assert!(app.ends_with("/-..-a-:b (studio).app"), "{app}");
        assert!(
            pins.introduce(&m, "org.Example", "Example", &png(65))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn desktops_follow_the_list_of_computers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pins = pins(root.path());
        let (m, other) = (
            machine("0123456789abcdef", "studio"),
            machine("1123456789abcdef", "book"),
        );
        let mut saved = Machines {
            default: m.id.clone(),
            machines: vec![m.clone()],
        };
        assert!(pins.known(&m, DESKTOP).ends_with("/Desktop (studio).app"));
        pins.toggle(&m, DESKTOP, "", &[])?;
        assert_eq!(names(&pins.apps), ["Desktop (studio).app"]);
        saved.machines.push(other.clone());
        pins.toggle(&other, DESKTOP, "", &[])?;
        pins.introduce(&other, "org.Example", "Example", &png(64))?;
        pins.sync(&saved, Changes::default())?;
        assert_eq!(
            names(&pins.apps),
            ["Desktop (book).app", "Desktop (studio).app"]
        );
        saved.machines.pop();
        let changes = Changes {
            removed: Some(&other),
            ..Default::default()
        };
        pins.sync(&saved, changes)?;
        assert_eq!(names(&pins.apps), ["Desktop (studio).app"]);
        assert!(names(&pins.data.join("omaportal/mirrors")).is_empty());
        Ok(())
    }

    #[test]
    fn programs_know_the_app_around_them() {
        let app = Path::new("/a/B c.app");
        for (program, expected) in [
            ("/a/B c.app/Contents/MacOS/omaportal", Some(app)),
            ("/a/B c/Contents/MacOS/omaportal", None),
            ("/a/target/release/omaportal", None),
            ("/omaportal", None),
        ] {
            assert_eq!(
                enclosing(Path::new(program)).as_deref(),
                expected,
                "{program}"
            );
        }
    }
}
