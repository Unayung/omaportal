use crate::settings::{Machine, valid};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use omaportal_session::{
    pins::{DESKTOP, Pins},
    versions::Abilities,
};
use serde_json::Value;
use std::io::BufRead;

#[derive(Debug)]
pub(super) struct Window {
    pub id: u32,
    pub pid: i32,
    pub app: String,
    pub title: String,
    pub bundle: String,
    pub icon: Vec<u8>,
}
impl Window {
    pub fn label(&self) -> String {
        if self.app == self.title {
            self.app.clone()
        } else {
            format!("{} — {}", self.app, self.title)
        }
    }
    /// Whether it belongs to the app with this name or identifier.
    pub fn of(&self, app: &str) -> bool {
        [&self.app, &self.bundle]
            .map(|name| name.to_lowercase())
            .contains(&app.to_lowercase())
    }
    pub fn identity(&self, m: &Machine) -> Result<String> {
        Pins::here().introduce(m, &self.bundle, &self.app, &self.icon)
    }
    fn parse(line: &str) -> Result<Self> {
        let fields: Vec<_> = line.splitn(7, '\t').collect();
        let (bundle, icon, id, pid, app, title) = match *fields.as_slice() {
            [bundle, icon, id, pid, app, title] => (bundle, icon, id, pid, app, title),
            [id, pid, app, title] => ("", "", id, pid, app, title),
            _ => anyhow::bail!("Invalid window entry"),
        };
        let id = id.parse()?;
        let pid = pid.parse()?;
        ensure!(
            id > 0 && pid > 0 && !app.is_empty() && !title.is_empty() && !line.contains('\0'),
            "Invalid window entry"
        );
        Ok(Self {
            id,
            pid,
            app: app.into(),
            title: title.into(),
            bundle: bundle.into(),
            icon: STANDARD.decode(icon).unwrap_or_default(),
        })
    }
}

pub(super) fn resolve(
    m: &Machine,
    bundle: &str,
    reader: &mut impl BufRead,
) -> Result<Option<Window>> {
    let line = super::stream::read_line_bounded(reader, 16384, "Could not resolve the app")
        .context("Could not resolve the app")?;
    if line == "CHOOSE" {
        return Ok(None);
    }
    let row = line
        .strip_prefix("TARGET\t")
        .with_context(|| line.to_owned())?;
    let mut window = Window::parse(row)?;
    ensure!(
        window.bundle.is_empty() || window.bundle == bundle,
        "Unexpected app identifier"
    );
    window.icon = saved_icon(m, bundle);
    window.bundle = bundle.to_owned();
    Ok(Some(window))
}

pub(super) fn saved_icon(m: &Machine, bundle: &str) -> Vec<u8> {
    match bundle {
        DESKTOP => vec![],
        bundle => Pins::here().icon(m, bundle),
    }
}

pub(super) fn windows(m: &Machine) -> Result<Vec<Window>> {
    let bytes = m.query("targets")?;
    let text = std::str::from_utf8(&bytes)?;
    text.lines().map(Window::parse).collect()
}

fn read(catalog: &[u8]) -> Result<Value> {
    serde_json::from_slice(catalog).context("Could not read the list of apps")
}

/// The identifier and the name of every app.
fn installed(catalog: &Value) -> Result<Vec<(&str, &str)>> {
    let apps = catalog["apps"].as_object();
    Ok(apps
        .context("Could not read the list of apps")?
        .iter()
        .filter(|(id, _)| valid(id))
        .map(|(id, app)| (id.as_str(), app["name"].as_str().unwrap_or(id)))
        .collect())
}

/// One line for each app that is installed there: its name and its identifier.
pub(super) fn list(catalog: &[u8]) -> Result<String> {
    let catalog = read(catalog)?;
    let mut apps = installed(&catalog)?;
    apps.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
    Ok(apps
        .iter()
        .map(|(id, name)| format!("{name}\t{id}\n"))
        .collect())
}

/// Asks an app to quit. A part of its name isn't enough, since that could be another
/// one, which may lose something.
pub(super) fn quit(m: &Machine, wanted: &str) -> Result<()> {
    ensure!(!m.is_phone(), "Apps of an iPhone can only be closed there.");
    let (id, name) = quittable(&m.query("catalog")?, wanted)?;
    m.ask(&format!("quit {id}"))?;
    println!("Asked {name} to quit.");
    Ok(())
}

fn quittable(catalog: &[u8], wanted: &str) -> Result<(String, String)> {
    let catalog = read(catalog)?;
    let host = Abilities::parse(catalog["host"].as_str().unwrap_or_default());
    ensure!(
        host.has(Abilities::QUIT),
        "Omaportal over there is too old for this. Run: omaportal update"
    );
    let query = wanted.to_lowercase();
    let mut found = installed(&catalog)?;
    found.retain(|(id, name)| [id, name].iter().any(|s| s.to_lowercase() == query));
    let (id, name) = only(found, wanted)?;
    ensure!(id != "com.apple.finder", "The Finder always stays open.");
    // Linux only knows about windows, and says so itself.
    let closed = !host.has(Abilities::LINUX) && catalog["apps"][id]["running"] == false;
    ensure!(!closed, "{name} isn't open there.");
    Ok((id.into(), name.into()))
}

/// The identifier of an app that may not be open yet. Part of a name is enough if no
/// other app has it.
pub(super) fn find(catalog: &[u8], wanted: &str) -> Result<String> {
    let catalog = read(catalog)?;
    let apps = installed(&catalog)?;
    let query = wanted.to_lowercase();
    let same = |s: &str| s.to_lowercase() == query;
    let part = |s: &str| s.to_lowercase().contains(&query);
    let last = |id: &str| id.rsplit('.').next().is_some_and(part);
    let mut found = apps.clone();
    found.retain(|(id, name)| same(id) || same(name));
    if found.is_empty() {
        found = apps;
        found.retain(|(id, name)| part(name) || last(id));
    }
    only(found, wanted).map(|(id, _)| id.into())
}

fn only<'a>(found: Vec<(&'a str, &'a str)>, wanted: &str) -> Result<(&'a str, &'a str)> {
    match *found.as_slice() {
        [] => bail!("There is no app called {wanted}. omaportal apps lists all of them."),
        [app] => Ok(app),
        _ => {
            let mut names: Vec<_> = found
                .iter()
                .map(|(id, name)| format!("{name} ({id})"))
                .collect();
            names.sort();
            bail!("Several apps have this name: {}", names.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_apps_by_what_people_call_them() {
        let catalog = br#"{"windows": [], "apps": {
            "plain": {"name": "Text Editor", "running": false},
            "com.google.Chrome": {"name": "Google Chrome", "running": true},
            "org.gnome.TextEditor": {"name": "Notes", "running": false},
            "com.apple.Notes": {"name": "Notes", "running": false},
            "com.apple.mail": {"name": "Mail", "running": false},
            "com.freron.MailMate": {"name": "MailMate", "running": false},
            "../odd": {"name": "Odd"}
        }}"#;
        let find = |name| find(catalog, name).map_err(|e| e.to_string());
        for (name, id) in [
            ("plain", "plain"),
            ("text editor", "plain"),
            ("chrome", "com.google.Chrome"),
            ("COM.GOOGLE.CHROME", "com.google.Chrome"),
            ("google", "com.google.Chrome"),
            // The whole name wins over a part of another one.
            ("Mail", "com.apple.mail"),
            ("mate", "com.freron.MailMate"),
        ] {
            assert_eq!(find(name).as_deref(), Ok(id), "{name}");
        }
        assert!(find("odd").unwrap_err().contains("no app called odd"));
        assert_eq!(
            find("notes").unwrap_err(),
            "Several apps have this name: Notes (com.apple.Notes), Notes (org.gnome.TextEditor)"
        );
    }
    #[test]
    fn quits_only_what_was_named_in_full() {
        let catalog = |host: &str| {
            format!(
                r#"{{"host": "{host}", "windows": [], "apps": {{
                "com.apple.mail": {{"name": "Mail"}}, "com.freron.MailMate": {{"name": "MailMate"}},
                "com.apple.finder": {{"name": "Finder"}}, "../odd": {{"name": "Odd"}},
                "a.Shut": {{"name": "Shut", "running": false}},
                "a.Notes": {{"name": "Notes"}}, "b.Notes": {{"name": "notes"}}}}}}"#
            )
        };
        let new = catalog(omaportal_proto::protocol::MAC);
        let quit = |name| quittable(new.as_bytes(), name).map_err(|e| e.to_string());
        for name in ["mail", "com.apple.Mail"] {
            assert_eq!(quit(name).unwrap().0, "com.apple.mail");
        }
        for bad in ["mailm", "mate", "notes", "finder", "odd", "shut", ""] {
            assert!(quit(bad).is_err(), "{bad}");
        }
        let old = quittable(catalog("0.4.3 text").as_bytes(), "mail").unwrap_err();
        assert!(old.to_string().contains("too old"));
        assert_eq!(
            list(new.as_bytes()).unwrap(),
            "Finder\tcom.apple.finder\nMail\tcom.apple.mail\nMailMate\tcom.freron.MailMate\n\
             Notes\ta.Notes\nnotes\tb.Notes\nShut\ta.Shut\n"
        );
    }
    #[test]
    fn listing() {
        let w = Window::parse("55\t12\tFinder\tHome").unwrap();
        assert_eq!((w.id, w.pid), (55, 12));
        assert_eq!(w.label(), "Finder — Home");
        for bad in [
            "0\t0\ta\tb",
            "-1\t1\ta\tb",
            "x\t2\ta\tb",
            "1\t2\tmissing",
            "1\t2\tbad\0app\ttitle",
            "1\t2\ta\tb\textra",
        ] {
            assert!(Window::parse(bad).is_err());
        }
    }
    #[test]
    fn interrupted_resolution_is_a_transport_error() {
        for partial in ["", "TARGET\t12\t34\tMail\tIn"] {
            let err = resolve(&Machine::default(), "org.Mail", &mut partial.as_bytes()).unwrap_err();
            assert_eq!(
                err.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::UnexpectedEof
            );
        }
        let wrong = "TARGET\torg.Other\t\t12\t34\tMail\tInbox\n";
        assert!(resolve(&Machine::default(), "org.Mail", &mut wrong.as_bytes()).is_err());
    }
}
