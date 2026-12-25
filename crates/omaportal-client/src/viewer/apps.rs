use crate::settings::{Machine, valid};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use omaportal_session::pins::{DESKTOP, Pins};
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

/// The identifier of an app that may not be open yet. Part of a name is enough if no
/// other app has it.
pub(super) fn find(catalog: &[u8], wanted: &str) -> Result<String> {
    let catalog: Value =
        serde_json::from_slice(catalog).context("Could not read the list of apps")?;
    let apps = catalog["apps"].as_object();
    let apps: Vec<_> = apps
        .context("Could not read the list of apps")?
        .iter()
        .filter(|(id, _)| valid(id))
        .map(|(id, app)| (id.as_str(), app["name"].as_str().unwrap_or(id)))
        .collect();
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
    match *found.as_slice() {
        [] => bail!("There is no app called {wanted}. omaportal launcher shows all of them."),
        [(id, _)] => Ok(id.into()),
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
