use crate::settings::{Machine, data};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{fs, io::BufRead, path::Path};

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
    pub fn identity(&self, m: &Machine) -> Result<String> {
        self.install(&data(), m)
    }
    fn install(&self, root: &Path, m: &Machine) -> Result<String> {
        m.mirror_identity(root, &self.bundle, &self.app, &self.icon)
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
    let line = super::stream::read_line_bounded(reader, 16384, "Could not resolve Mac app")
        .context("Could not resolve Mac app")?;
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
    if bundle.is_empty() {
        return vec![];
    }
    let root = data();
    let icon = root.join(m.icon(bundle));
    fs::read(if icon.is_file() {
        icon
    } else {
        root.join(m.mirror_icon(bundle))
    })
    .unwrap_or_default()
}

/// The name in a launcher entry, without the Mac in parentheses.
pub(super) fn pinned_name(m: &Machine, id: &str) -> Option<String> {
    let entry = data().join("applications").join(format!("{id}.desktop"));
    let entry = fs::read_to_string(entry).ok()?;
    let name = entry.lines().find_map(|line| line.strip_prefix("Name="))?;
    let suffix = format!(" ({})", m.host);
    Some(name.strip_suffix(&suffix).unwrap_or(name).to_owned())
}

pub(super) fn windows(m: &Machine) -> Result<Vec<Window>> {
    let bytes = m.query("targets")?;
    let text = std::str::from_utf8(&bytes)?;
    text.lines().map(Window::parse).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_identity() -> Result<()> {
        let m = Machine {
            id: "1234567890abcdef".into(),
            host: "studio".into(),
            ..Default::default()
        };
        let dir = tempfile::tempdir()?;
        let mut window = Window::parse("org.example.App\tiVBORw0KGgo=\t55\t12\tExample\tHome")?;
        assert_eq!(
            window.install(dir.path(), &m)?,
            "omaportal-mirror-1234567890abcdef-org.example.App"
        );
        let apps = dir.path().join("applications");
        let file = apps.join("omaportal-mirror-1234567890abcdef-org.example.App.desktop");
        let validate = |file| {
            let mut tool = std::process::Command::new("desktop-file-validate");
            tool.arg(file).status().is_ok_and(|status| status.success())
        };
        assert!(cfg!(target_os = "macos") || validate(file));
        window.bundle = "../other".into();
        assert!(window.install(dir.path(), &m).is_err());
        Ok(())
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
