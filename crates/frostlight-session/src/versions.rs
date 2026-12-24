//! Both computers should run the same Frostlight. Says so when they don't.
use crate::{
    settings::{self, Machine},
    trouble,
};
pub use frostlight_proto::protocol::{ABILITIES, Abilities};
use std::{cmp::Ordering, fs, path::PathBuf};

/// Which of the two is older, if they differ.
pub fn difference(machine: &Machine, host: &Abilities) -> Option<String> {
    let mac = trouble::name(&machine.host);
    match host.compared() {
        Ordering::Equal => None,
        Ordering::Less => Some(format!(
            "Frostlight on {mac} is older than on this computer"
        )),
        Ordering::Greater => Some(format!(
            "Frostlight on this computer is older than on {mac}"
        )),
    }
}

pub fn update(machine: &Machine) -> Vec<String> {
    ["frostlight", "update", "--machine", &machine.selector()]
        .map(str::to_owned)
        .into()
}

// Whoever doesn't want to update now knows it from here on.
fn first_time(told: PathBuf, host: &Abilities) -> bool {
    let pair = format!("{host:?} {ABILITIES}");
    if fs::read_to_string(&told).is_ok_and(|known| known == pair) {
        return false;
    }
    let folder = told.parent().map(fs::create_dir_all);
    // Without a memory it would come up again and again.
    folder.is_some_and(|made| made.is_ok()) && settings::atomic_write(told, pair.as_bytes()).is_ok()
}

/// Offers the update once for each pair of versions.
pub fn tell(machine: &Machine, host: &Abilities) {
    let told = settings::cache()
        .join("frostlight/versions")
        .join(&machine.id);
    if let Some(title) = difference(machine, host)
        && first_time(told, host)
    {
        let body = "Some things only work with the same version on both.";
        trouble::offer(&title, body, "Update…", &update(machine));
    }
}

#[test]
fn offers_an_update_once() {
    let mac = Machine {
        id: "0123456789abcdef".into(),
        host: "me@m5".into(),
        ..Machine::default()
    };
    assert_eq!(difference(&mac, &Abilities::parse(ABILITIES)), None);
    let old = Abilities::parse("0.1.0 text");
    let title = difference(&mac, &old).unwrap();
    assert_eq!(title, "Frostlight on m5 is older than on this computer");
    let new = Abilities::parse("99.0.0");
    assert!(
        difference(&mac, &new)
            .unwrap()
            .ends_with("is older than on m5")
    );

    let folder = tempfile::tempdir().unwrap();
    let told = folder.path().join("new/mac");
    assert!(first_time(told.clone(), &old));
    assert!(!first_time(told.clone(), &old));
    assert!(first_time(told, &new));
    // Nowhere to remember it, so rather not at all.
    assert!(!first_time("/dev/null/mac".into(), &old));
}
