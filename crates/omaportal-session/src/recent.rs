//! Which apps of other computers were opened here last. The launcher starts
//! with them. Nobody else gets to know.
use crate::settings::{Machine, atomic_write, data, valid};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// The apps of each computer, by its ID. The last one comes first.
pub type Recent = BTreeMap<String, Vec<String>>;

/// The launcher shows fewer, but some of them may be open or gone by then.
const MOST: usize = 12;

fn file() -> PathBuf {
    data().join("omaportal/recent.json")
}

/// Nothing if it can't be read. A few more apps, and it is as good as before.
pub fn load() -> Recent {
    read(&file())
}

fn read(file: &Path) -> Recent {
    let saved = fs::read(file).ok();
    let recent = saved.and_then(|saved| serde_json::from_slice(&saved).ok());
    recent.unwrap_or_default()
}

/// Somebody opens this app.
pub fn opened(machine: &Machine, bundle: &str) -> Result<()> {
    note(&file(), &machine.id, bundle)
}

fn note(file: &Path, machine: &str, bundle: &str) -> Result<()> {
    let mut recent = read(file);
    let apps = recent.entry(machine.into()).or_default();
    if !valid(bundle) || apps.first().is_some_and(|last| last == bundle) {
        return Ok(());
    }
    apps.retain(|app| app != bundle);
    apps.insert(0, bundle.into());
    apps.truncate(MOST);
    atomic_write(file.into(), &serde_json::to_vec(&recent)?)
}

/// This computer isn't saved anymore.
pub fn forget(machine: &Machine) -> Result<()> {
    let mut recent = load();
    match recent.remove(&machine.id) {
        Some(_) => atomic_write(file(), &serde_json::to_vec(&recent)?),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_app_comes_first() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("omaportal/recent.json");
        assert!(read(&file).is_empty());
        for app in ["org.Mail", "org.Notes", "org.Mail", "../other"] {
            note(&file, "studio", app)?;
        }
        note(&file, "book", "org.Maps")?;
        let recent = read(&file);
        assert_eq!(recent["studio"], ["org.Mail", "org.Notes"]);
        assert_eq!(recent["book"], ["org.Maps"]);
        for i in 0..20 {
            note(&file, "book", &format!("org.App{i}"))?;
        }
        let recent = read(&file);
        assert_eq!((recent["book"].len(), recent["studio"].len()), (MOST, 2));
        assert_eq!(recent["book"][0], "org.App19");
        // A broken file doesn't stop anybody.
        fs::write(&file, "{")?;
        note(&file, "book", "org.Maps")?;
        assert_eq!(read(&file)["book"], ["org.Maps"]);
        Ok(())
    }
}
