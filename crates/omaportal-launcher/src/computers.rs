//! The saved computers: where their names come from, and how they are stored.
use crate::{
    connection,
    settings::{self, Machine, Machines, Settings, System},
};
use anyhow::{Context, Result, ensure};
use omaportal_session::{
    pins::{Changes, Pins},
    recent,
    system::private_file,
};
use std::{
    collections::BTreeSet,
    fs,
    hash::{BuildHasher, Hasher, RandomState},
};

/// The names in the user's SSH configuration.
pub fn known_hosts() -> Vec<String> {
    let config = settings::home().join(".ssh/config");
    aliases(&fs::read_to_string(config).unwrap_or_default())
}

fn aliases(config: &str) -> Vec<String> {
    let mut hosts = BTreeSet::new();
    for line in config.lines() {
        let mut words = line
            .split('#')
            .next()
            .unwrap()
            .split(|c: char| c.is_whitespace() || c == '=')
            .filter(|s| !s.is_empty());
        if words.next().is_some_and(|k| k.eq_ignore_ascii_case("host")) {
            for word in words {
                let host = word.trim_matches('"');
                if !host.contains('@') && connection::destination(host) {
                    hosts.insert(host.to_string());
                }
            }
        }
    }
    hosts.into_iter().collect()
}
// Select once when adding a computer. Loading saved settings must never depend on
// the session of the launcher, viewer or systemd user manager.
fn new_settings(desktop: &str, omarchy_version: &std::path::Path) -> Settings {
    Settings {
        omarchy_shortcuts: desktop
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("Hyprland"))
            && omarchy_version.is_file(),
        ..Settings::default()
    }
}

#[test]
fn initial_shortcuts_require_omarchy_and_hyprland() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let version = tmp.path().join("version");
    assert!(!new_settings("Hyprland", &version).omarchy_shortcuts);
    fs::write(&version, "4")?;
    let initial = new_settings("hyprland:wlroots", &version);
    assert!(initial.omarchy_shortcuts);
    for desktop in ["", "GNOME", "KDE", "sway"] {
        assert!(!new_settings(desktop, &version).omarchy_shortcuts);
    }
    fs::remove_file(version)?;
    let saved: Settings = serde_json::from_slice(&serde_json::to_vec(&initial)?)?;
    assert!(saved.omarchy_shortcuts);
    Ok(())
}

/// No two computers ever get the same one. The system gives every hasher random keys.
fn new_id() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

pub fn add_entry(machines: &mut Machines, host: String) -> Result<usize> {
    add(machines, new_id(), host, System::Unix)
}

/// A name for the next one. Phones have no address, and people can change this.
pub fn phone_name(machines: &Machines) -> String {
    let names = (2..).map(|number| format!("iPhone-{number}"));
    let taken = |name: &String| machines.machines.iter().any(|m| m.host == *name);
    let mut names = std::iter::once("iPhone".to_owned()).chain(names);
    names.find(|name| !taken(name)).unwrap()
}

/// It keeps the number that it has for its helper.
pub fn add_phone(machines: &mut Machines, id: String, name: String) -> Result<usize> {
    add(machines, id, name, System::Iphone)
}

fn add(machines: &mut Machines, id: String, host: String, system: System) -> Result<usize> {
    let index = machines.machines.len();
    let settings = if index == 0 && !Machines::path().exists() && settings::config().exists() {
        serde_json::from_slice(&fs::read(settings::config())?)?
    } else {
        new_settings(
            &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
            std::path::Path::new("/usr/share/omarchy/version"),
        )
    };
    if index == 0 {
        machines.default = id.clone()
    }
    machines.machines.push(Machine {
        id,
        host,
        system,
        settings,
    });
    Ok(index)
}
// Use the same migration, validation and lock as the launcher. Adding one
// from a terminal never tests SSH or changes its authentication settings.
pub fn add_machine(host: String, system: System) -> Result<()> {
    let saved = Machines::load()?;
    let mut next = saved.clone();
    // Whoever typed a name in the launcher didn't say which system it has.
    let index = if system == System::Iphone {
        ensure!(connection::shows_phones(), connection::NO_PHONES);
        let mut phones = connection::phones()?.into_iter();
        let phone = phones.find(|phone| next.by_id(&phone.id).is_none());
        let phone = phone.context("Connect it with its cable first")?;
        add_phone(&mut next, phone.id, host)?
    } else {
        let known = next
            .machines
            .iter()
            .position(|m| m.host == host && !m.is_phone() && m.system != system);
        let index = known.map_or_else(|| add_entry(&mut next, host), Ok)?;
        next.machines[index].system = system;
        index
    };
    let next = commit_at(&Machines::path(), &saved, next)?;
    println!(
        "Saved. Run omaportal --machine {} launcher to connect.",
        next.machines[index].host
    );
    Pins::here().sync(&next, Changes::default())
}

pub fn remove_entry(machines: &mut Machines, index: usize) -> Machine {
    let removed = machines.machines.remove(index);
    if removed.id == machines.default {
        let first = machines.machines.first();
        machines.default = first.map(|m| m.id.clone()).unwrap_or_default();
    }
    removed
}

/// Whatever else there is about one that has just been removed. It never comes back under
/// this ID, and a phone can't be reached from here anymore.
pub fn forget(removed: &Machine) {
    let _ = recent::forget(removed);
    let _ = fs::remove_file(connection::phone_keys(&removed.id));
}

/// As in the launcher, for whoever is in a terminal.
pub fn remove_machine(host: &str) -> Result<()> {
    let saved = Machines::load()?;
    let id = &saved.resolve(Some(host))?.id;
    let index = saved.machines.iter().position(|m| m.id == *id).unwrap();
    let mut next = saved.clone();
    let removed = remove_entry(&mut next, index);
    let next = commit_at(&Machines::path(), &saved, next)?;
    forget(&removed);
    println!("{} is no longer saved here.", removed.host);
    if let Some(default) = next.by_id(&next.default).filter(|_| next.default != saved.default) {
        println!("{} is the default now.", default.host);
    }
    let changes = Changes {
        removed: Some(&removed),
        ..Default::default()
    };
    Pins::here().sync(&next, changes)
}

pub fn make_default(host: &str) -> Result<()> {
    let saved = Machines::load()?;
    let mut next = saved.clone();
    let machine = saved.resolve(Some(host))?;
    next.default = machine.id.clone();
    commit_at(&Machines::path(), &saved, next)?;
    println!("{} is the default now.", machine.host);
    Ok(())
}

#[test]
fn every_phone_gets_a_name_and_keeps_its_number() -> Result<()> {
    let mut saved = Machines::default();
    for (id, name) in [
        ("0123456789abcdef", "iPhone"),
        ("fedcba9876543210", "iPhone-2"),
    ] {
        let next = phone_name(&saved);
        assert_eq!(next, name);
        let index = add_phone(&mut saved, id.into(), next)?;
        assert!(saved.machines[index].is_phone() && saved.machines[index].id == id);
    }
    saved.validate()
}

#[test]
fn literal_aliases_only() {
    assert_eq!(
        aliases(
            "Host desk * !foo a?b # ignored\nhost=studio desk\n IdentityFile secret\nHost -bad"
        ),
        ["desk", "studio"]
    );
}

// Lock a stable sibling, since the JSON inode changes on every atomic save.
// Never use stale indices after an edit in a second launcher.
pub fn commit_at(path: &std::path::Path, base: &Machines, mut next: Machines) -> Result<Machines> {
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = private_file(&path.with_extension("lock"))?;
    lock.lock()?;
    let latest = Machines::load_from(path)?;
    if &latest != base {
        let same_layout = |a: &Machines| {
            a.default == base.default
                && a.machines
                    .iter()
                    .map(|m| (&m.id, &m.host))
                    .eq(base.machines.iter().map(|m| (&m.id, &m.host)))
        };
        anyhow::ensure!(
            same_layout(&latest) && same_layout(&next),
            "The list of computers changed in another launcher. Reopen this one first."
        );
        for ((before, current), desired) in base
            .machines
            .iter()
            .zip(&latest.machines)
            .zip(&mut next.machines)
        {
            desired.settings =
                merge_settings(&before.settings, &current.settings, &desired.settings)?;
        }
    }
    next.validate()?;
    settings::atomic_write(path.into(), &serde_json::to_vec_pretty(&next)?)?;
    Ok(next)
}

fn merge_field<T: PartialEq + Clone>(base: &T, current: &T, desired: &T) -> Result<T> {
    if desired == base {
        return Ok(current.clone());
    }
    anyhow::ensure!(
        current == base || current == desired,
        "This setting changed in another launcher. Reopen this one first."
    );
    Ok(desired.clone())
}

fn merge_settings(base: &Settings, current: &Settings, desired: &Settings) -> Result<Settings> {
    let mut favorites = current.favorites.clone();
    for removed in base.favorites.difference(&desired.favorites) {
        favorites.remove(removed);
    }
    favorites.extend(desired.favorites.difference(&base.favorites).cloned());
    // Construct every field so a new preference must define its merge behavior.
    macro_rules! merge {
        ($($field:ident),*) => {
            Settings {
                favorites,
                $($field: merge_field(&base.$field, &current.$field, &desired.$field)?),*
            }
        };
    }
    Ok(merge!(
        unlock_command,
        mbps,
        cursor,
        muted,
        sharp,
        keyboard,
        omarchy_shortcuts,
        capture_shortcuts,
        smart_shortcuts,
        shortcut_owners,
        input_method,
        resize,
        windowed,
        view_only,
        previews,
        clipboard,
        notifications
    ))
}

#[test]
fn two_launchers_preserve_independent_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("machines.json");
    let base = Machines {
        default: "0123456789abcdef".into(),
        machines: vec![Machine {
            id: "0123456789abcdef".into(),
            host: "studio".into(),
            ..Default::default()
        }],
    };
    commit_at(&path, &Machines::default(), base.clone())?;
    let mut a = base.clone();
    a.machines[0].settings.muted = true;
    a.machines[0].settings.favorites.insert("one".into());
    let mut b = base.clone();
    b.machines[0].settings.mbps = 8;
    b.machines[0].settings.favorites.insert("two".into());
    std::thread::scope(|scope| -> Result<()> {
        let first = scope.spawn(|| commit_at(&path, &base, a));
        let second = scope.spawn(|| commit_at(&path, &base, b));
        first.join().unwrap()?;
        second.join().unwrap()?;
        Ok(())
    })?;
    let saved = Machines::load_from(&path)?;
    let s = &saved.machines[0].settings;
    assert!(s.muted && s.mbps == 8 && s.favorites.len() == 2);
    let mut conflict = base.clone();
    conflict.machines[0].settings.mbps = 12;
    assert!(commit_at(&path, &base, conflict).is_err());
    assert!(commit_at(&path, &base, Machines::default()).is_err());
    assert!(Machines::load_from(&path)? == saved);
    Ok(())
}
