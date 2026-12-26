//! Shortcuts in the Start menu. Windows sorts windows by the name of their app, and a
//! shortcut has it, too. So its button in the taskbar is the one that people pinned.
use super::*;
use crate::{
    settings::{atomic_write, cache, command},
    system::{APP, file_name, known_folder, programs},
};
use std::{env, fs, path::Path, sync::Once};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, IPersistFile,
            STGM_READ, StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, PropertiesSystem::IPropertyStore, SLGP_RAWPATH,
            ShellLink,
        },
    },
    core::{HSTRING, Interface},
};

/// Where people find them.
pub const MENU: &str = "Start menu";

impl Pins {
    pub fn here() -> Self {
        Self {
            apps: known_folder(&FOLDERID_Programs).unwrap_or_else(env::temp_dir),
            data: cache(),
        }
    }

    /// What is known about an app: its name and its icon.
    fn notes(&self, m: &Machine, bundle: &str) -> PathBuf {
        let apps = self.data.join("omaportal/apps");
        apps.join(format!("{}-{bundle}", m.id))
    }

    fn pins(&self, m: &Machine) -> Vec<(PathBuf, String)> {
        let _com = Com::start();
        let items = fs::read_dir(&self.apps).into_iter().flatten().flatten();
        let links = items
            .map(|item| item.path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "lnk"));
        let ours = links.filter_map(|path| {
            let bundle = Link::read(&path).ok()?.opens(m)?;
            Some((path, bundle))
        });
        ours.collect()
    }
    fn pin(&self, m: &Machine, bundle: &str) -> Option<PathBuf> {
        let mut pins = self.pins(m).into_iter();
        pins.find_map(|(path, of)| (of == bundle).then_some(path))
    }
    pub fn pinned(&self, m: &Machine, bundle: &str) -> bool {
        self.pin(m, bundle).is_some()
    }

    /// Omaportal itself. Windows that belong to no other app have its button and its icon.
    pub fn add_omaportal(&self) -> Result<()> {
        fs::create_dir_all(&self.apps)?;
        Link {
            program: programs().join("omaportal-launcher.exe"),
            arguments: String::new(),
            icon: None,
            app: APP.into(),
        }
        .write(&self.apps.join("Omaportal.lnk"))
    }
    pub fn pin_desktop(&self, m: &Machine) -> Result<()> {
        self.keep(m, DESKTOP, &desktop_label(m))
    }
    pub(super) fn pin_app(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<()> {
        self.note(m, bundle, name, icon)?;
        self.keep(m, bundle, &format!("{name} ({})", m.host))
    }
    fn keep(&self, m: &Machine, bundle: &str, label: &str) -> Result<()> {
        let before = self.pin(m, bundle);
        let name = format!("{}.lnk", file_name(label));
        let path = self.apps.join(&name);
        ensure!(
            before.as_ref() == Some(&path) || path.symlink_metadata().is_err(),
            "Your Start menu already has {name}"
        );
        if let Some(before) = before.filter(|before| *before != path) {
            fs::rename(before, &path)?;
        }
        fs::create_dir_all(&self.apps)?;
        let icon = Some(self.notes(m, bundle).join(ICON));
        Link {
            program: command(),
            arguments: match bundle {
                DESKTOP => format!("desktop --machine {}", m.selector()),
                bundle => format!("remote {bundle} --machine {}", m.selector()),
            },
            icon: icon.filter(|icon| icon.is_file()),
            app: app_id(m, bundle),
        }
        .write(&path)
    }
    pub(super) fn unpin(&self, m: &Machine, bundle: &str) -> Result<()> {
        let path = self.pin(m, bundle).context("It isn’t pinned")?;
        Ok(fs::remove_file(path)?)
    }

    pub(super) fn forget(&self, m: &Machine) -> Result<()> {
        for (path, _) in self.pins(m) {
            fs::remove_file(path)?;
        }
        let notes = fs::read_dir(self.data.join("omaportal/apps"));
        for item in notes.into_iter().flatten().flatten() {
            let name = item.file_name();
            if name.to_string_lossy().starts_with(&format!("{}-", m.id)) {
                fs::remove_dir_all(item.path())?;
            }
        }
        Ok(())
    }
    pub(super) fn rename(&self, m: &Machine, host: &str) -> Result<()> {
        for (_, bundle) in self.pins(m) {
            if let Some(name) = self.name(m, &bundle) {
                self.keep(m, &bundle, &format!("{name} ({host})"))?;
            }
        }
        Ok(())
    }
    /// Pins outlive a move of Omaportal.
    pub(super) fn refresh(&self, m: &Machine) -> Result<()> {
        let _com = Com::start();
        for (path, _) in self.pins(m) {
            let mut link = Link::read(&path)?;
            if link.program != command() && !link.program.is_file() {
                link.program = command();
                link.write(&path)?;
            }
        }
        Ok(())
    }

    fn note(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<()> {
        let notes = self.notes(m, bundle);
        let known = [
            (NAME, name.as_bytes().to_vec()),
            (PICTURE, icon.to_vec()),
            (ICON, ico(icon)?),
        ];
        for (part, bytes) in known {
            let file = notes.join(part);
            if fs::read(&file).ok().as_ref() != Some(&bytes) {
                atomic_write(file, &bytes)?;
            }
        }
        Ok(())
    }
    /// What Windows calls the app that a window of this one belongs to.
    pub fn introduce(&self, m: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<String> {
        ensure!(valid(bundle), "Invalid bundle");
        ensure!(icon.starts_with(PNG), "No app icon");
        self.note(m, bundle, name, icon)?;
        Ok(app_id(m, bundle))
    }
    /// The same for an app that may have been here before.
    pub fn known(&self, m: &Machine, bundle: &str) -> String {
        app_id(m, bundle)
    }
    /// The name of such an app, without the computer.
    pub fn name(&self, m: &Machine, bundle: &str) -> Option<String> {
        fs::read_to_string(self.notes(m, bundle).join(NAME)).ok()
    }
    pub fn icon(&self, m: &Machine, bundle: &str) -> Vec<u8> {
        fs::read(self.notes(m, bundle).join(PICTURE)).unwrap_or_default()
    }
}

const NAME: &str = "name.txt";
const PICTURE: &str = "icon.png";
const ICON: &str = "icon.ico";

/// Windows allows 128 letters, and no spaces.
fn app_id(m: &Machine, bundle: &str) -> String {
    let mut id = format!("{APP}.on.{}", m.id);
    if bundle != DESKTOP {
        id.push('.');
        id.push_str(bundle);
    }
    id.truncate(128);
    id
}

/// A file for icons that has just this picture.
fn ico(png: &[u8]) -> Result<Vec<u8>> {
    let side = |at: usize| {
        let side = png.get(at..at + 4).context("Invalid icon")?;
        let side = u32::from_be_bytes(side.try_into()?);
        ensure!((1..=256).contains(&side), "Unsupported size of an icon");
        // As there is only one byte for it, the largest one is 0.
        anyhow::Ok((side & 255) as u8)
    };
    let (width, height) = (side(16)?, side(20)?);
    let mut file = vec![0, 0, 1, 0, 1, 0, width, height, 0, 0, 1, 0, 32, 0];
    file.extend((png.len() as u32).to_le_bytes());
    file.extend((file.len() as u32 + 4).to_le_bytes());
    file.extend(png);
    Ok(file)
}

/// COM for as long as this exists. A thread that has it already keeps that.
pub(crate) struct Com(bool);
impl Com {
    /// Whoever closes the last window, or this, closes COM. What programs have of it is gone
    /// then, but Rust uses some of that until the end.
    pub fn keep() {
        static KEPT: Once = Once::new();
        KEPT.call_once(|| drop(unsafe { CoIncrementMTAUsage() }));
    }
    pub fn start() -> Self {
        Self::keep();
        let kind = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
        Self(unsafe { CoInitializeEx(None, kind) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

struct Link {
    program: PathBuf,
    arguments: String,
    /// Otherwise it has the one of its program.
    icon: Option<PathBuf>,
    app: String,
}
impl Link {
    fn read(path: &Path) -> Result<Self> {
        let mut text = vec![0; 32768];
        let (mut icon, mut index) = (vec![0; 32768], 0);
        let known = |text: &[u16]| {
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            String::from_utf16_lossy(&text[..end])
        };
        // SAFETY: Everything is written into the room that is given for it.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(&HSTRING::from(path), STGM_READ)?;
            link.GetPath(&mut text, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            let program = known(&text).into();
            link.GetArguments(&mut text)?;
            let arguments = known(&text);
            link.GetIconLocation(&mut icon, &mut index)?;
            let app = link
                .cast::<IPropertyStore>()?
                .GetValue(&PKEY_AppUserModel_ID)?;
            Ok(Self {
                program,
                arguments,
                icon: Some(known(&icon).into()).filter(|icon: &PathBuf| icon.is_file()),
                app: app.to_string(),
            })
        }
    }
    fn write(&self, path: &Path) -> Result<()> {
        let _com = Com::start();
        // SAFETY: It copies everything.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(self.program.as_path()))?;
            link.SetArguments(&HSTRING::from(&self.arguments))?;
            if let Some(icon) = &self.icon {
                link.SetIconLocation(&HSTRING::from(icon.as_path()), 0)?;
            }
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(self.app.as_str()))?;
            store.Commit()?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    }
    /// The app of this computer that it opens. None for all other shortcuts.
    fn opens(&self, m: &Machine) -> Option<String> {
        let program = self.program.file_name()?.to_str()?;
        let rest = self
            .arguments
            .strip_suffix(&format!("--machine {}", m.selector()))?;
        let mut words = rest.split_ascii_whitespace();
        let bundle = match (words.next()?, words.next()) {
            ("desktop", None) => DESKTOP,
            ("remote", Some(bundle)) => bundle,
            _ => return None,
        };
        let ours = program.starts_with("omaportal") && words.next().is_none();
        ours.then(|| bundle.to_owned())
    }
}

/// Text inside of XML.
pub(crate) fn marked(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, host: &str) -> Machine {
        Machine {
            id: id.into(),
            host: host.into(),
            ..Default::default()
        }
    }
    fn icon(side: u8) -> Vec<u8> {
        let mut png = PNG.to_vec();
        png.resize(16, 0);
        png.extend([0, 0, 0, side, 0, 0, 0, side]);
        png
    }

    #[test]
    fn pins_are_shortcuts_that_say_what_they_open() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pins = Pins {
            apps: root.path().join("Start"),
            data: root.path().join("data"),
        };
        let (m, other) = (
            machine("0123456789abcdef", "studio"),
            machine("fedcba9876543210", "book"),
        );
        let app = "org.example.Notes";
        assert!(pins.toggle(&m, app, "Notes", &icon(128))?);
        let file = pins.apps.join("Notes (studio).lnk");
        let link = {
            let _com = Com::start();
            Link::read(&file)?
        };
        assert_eq!(
            link.arguments,
            "remote org.example.Notes --machine id:0123456789abcdef"
        );
        assert_eq!(link.app, pins.known(&m, app));
        assert_eq!(link.icon, Some(pins.notes(&m, app).join(ICON)));
        assert!(pins.pinned(&m, app) && !pins.pinned(&other, app) && !pins.pinned(&m, "org.Other"));
        assert_eq!(
            (pins.name(&m, app).unwrap(), pins.icon(&m, app)),
            ("Notes".into(), icon(128))
        );

        // What others have there stays.
        fs::write(pins.apps.join("Desktop (studio).lnk"), "somebody's")?;
        assert!(pins.pin_desktop(&m).is_err());
        fs::remove_file(pins.apps.join("Desktop (studio).lnk"))?;
        for _ in 0..2 {
            pins.pin_desktop(&m)?;
        }
        let changes = Changes {
            renamed: Some((&m, "mini")),
            ..Default::default()
        };
        let renamed = Machine {
            host: "mini".into(),
            ..m.clone()
        };
        let saved = Machines {
            default: m.id.clone(),
            machines: vec![renamed],
        };
        pins.sync(&saved, changes)?;
        let mut names: Vec<_> = fs::read_dir(&pins.apps)?
            .flatten()
            .map(|item| item.file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["Desktop (mini).lnk", "Notes (mini).lnk"]);

        assert!(!pins.toggle(&m, app, "Notes", &[])?);
        assert!(!pins.pinned(&m, app) && pins.pinned(&m, DESKTOP));
        let changes = Changes {
            removed: Some(&m),
            ..Default::default()
        };
        pins.sync(&Machines::default(), changes)?;
        assert_eq!(fs::read_dir(&pins.apps)?.count(), 0);
        assert!(pins.icon(&m, app).is_empty());
        assert!(pins.introduce(&m, "../other", "Other", &icon(1)).is_err());
        Ok(())
    }

    #[test]
    fn icons_have_a_header() -> Result<()> {
        let file = ico(&icon(128))?;
        assert_eq!(file[..14], [0, 0, 1, 0, 1, 0, 128, 128, 0, 0, 1, 0, 32, 0]);
        assert_eq!(file[14..22], [24, 0, 0, 0, 22, 0, 0, 0]);
        assert_eq!(file[22..], icon(128));
        assert!(ico(PNG).is_err());
        Ok(())
    }
}
