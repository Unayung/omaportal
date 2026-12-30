//! What a computer offers, as its host tells it.
use crate::settings::{Machine, valid};
use crate::trouble::{Kind, Trouble};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{Image, ImageFormat};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    process::{Command, Stdio},
    sync::Arc,
    time::Instant,
};

fn icon<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Arc<Image>>, D::Error> {
    let raw = String::deserialize(d)?;
    Ok(STANDARD
        .decode(raw)
        .ok()
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes))))
}

/// A Mac with 0.4.1 says 1 or 0 instead of true or false.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let said = serde_json::Value::deserialize(d)?;
    Ok(said.as_bool().unwrap_or(said == 1))
}

#[derive(Deserialize)]
pub struct ApplicationInfo {
    pub name: String,
    #[serde(deserialize_with = "icon")]
    pub icon: Option<Arc<Image>>,
    pub running: bool,
    /// It came with the system over there. Older hosts leave this out.
    #[serde(default, deserialize_with = "flag")]
    pub system: bool,
    #[serde(skip)]
    pub windows: Vec<usize>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct RemoteWindow {
    pub id: u32,
    pub pid: i32,
    pub bundle: String,
    pub title: String,
}

#[derive(Default, Deserialize)]
pub struct Catalog {
    /// Its version and abilities. Older ones leave this out.
    #[serde(default)]
    pub host: String,
    pub apps: HashMap<String, ApplicationInfo>,
    pub windows: Vec<RemoteWindow>,
}

pub fn catalog(m: &Machine) -> Result<Catalog> {
    // Only another version answers with something else.
    parse_catalog(&m.query("catalog")?)
        .map_err(|e| Trouble::new(Kind::Mismatch, &m.host, &e.to_string()).into())
}

pub fn parse_catalog(bytes: &[u8]) -> Result<Catalog> {
    let mut catalog: Catalog =
        serde_json::from_slice(bytes).context("Could not read the list of apps")?;
    catalog.apps.retain(|b, _| valid(b));
    catalog
        .windows
        .retain(|w| w.id > 0 && w.pid > 0 && catalog.apps.contains_key(&w.bundle));
    // Preserve host order for both the Windows list and the first app preview.
    for (i, w) in catalog.windows.iter().enumerate() {
        catalog.apps.get_mut(&w.bundle).unwrap().windows.push(i);
    }
    Ok(catalog)
}

pub fn preview(m: &Machine, w: &RemoteWindow) -> Result<Vec<u8>> {
    let data = m.query(&format!("preview {} {}", w.id, w.pid))?;
    ensure!(data.starts_with(b"\x89PNG"), "Preview unavailable");
    Ok(data)
}

/// Asks an app to quit. It may still be there afterwards, with a question.
pub fn quit(m: &Machine, app: &str) -> Result<()> {
    ensure!(valid(app), "Invalid app");
    m.ask(&format!("quit {app}")).map(|_| ())
}

/// How quickly it answers, and what its system lets Omaportal do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub ms: u128,
    pub capture: bool,
    pub input: bool,
    pub accessibility: bool,
}

impl Status {
    pub fn parse(raw: &str, ms: u128) -> Result<Self> {
        let mut fields = raw.split_whitespace();
        let mut flag = |key: &str| match fields.next().and_then(|s| s.strip_prefix(key)) {
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            _ => Err(anyhow::anyhow!("Unexpected omaportal status")),
        };
        Ok(Self {
            ms,
            capture: flag("capture=")?,
            input: flag("input=")?,
            accessibility: flag("AX=")?,
        })
    }

    pub fn takes_input(&self) -> bool {
        self.input && self.accessibility
    }
}

pub fn status(m: &Machine) -> Result<Status> {
    let start = Instant::now();
    let bytes = m.query("status")?;
    let ms = start.elapsed().as_millis();
    Status::parse(std::str::from_utf8(&bytes)?, ms)
        .map_err(|e| Trouble::new(Kind::Mismatch, &m.host, &e.to_string()).into())
}

/// How many mirrors of this computer are open, and what they receive.
pub fn streams(id: &str) -> String {
    let folder = crate::settings::runtime();
    let folder = folder.and_then(|p| fs::read_dir(p.join("omaportal").join(id)).ok());
    let mut streams = 0;
    let (mut fps, mut mbps) = (0., 0.);
    for item in folder.into_iter().flatten().flatten() {
        let fresh = || {
            let age = item.metadata().ok()?.modified().ok()?.elapsed().ok()?;
            Some(age.as_secs() <= 3)
        };
        if item.path().extension().is_some_and(|x| x == "stats")
            && fresh() == Some(true)
            && let Ok(text) = fs::read_to_string(item.path())
            && let Some((a, b)) = text.split_once(' ')
            && let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.trim().parse::<f64>())
        {
            streams += 1;
            fps += a;
            mbps += b;
        }
    }
    match streams {
        0 => String::new(),
        n => {
            let windows = if n == 1 { "window" } else { "windows" };
            let fps = fps / f64::from(n);
            format!("{n} open {windows} · {fps:.0} fps · {mbps:.1} Mbps")
        }
    }
}

pub fn connect(machine: &Machine, intent: crate::connection::LaunchIntent) -> Result<()> {
    let mut viewer = Command::new(crate::settings::command());
    crate::drawing::only_here(&mut viewer)
        .args(intent.args(machine))
        // A palette token belongs to the palette, not a later user action.
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start Omaportal. Installing it again may help.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_permissions() -> Result<()> {
        let status = Status::parse("capture=1 input=0 AX=1\n", 37)?;
        assert_eq!((status.ms, status.capture, status.input), (37, true, false));
        assert!(status.accessibility && !status.takes_input());
        assert!(Status::parse("capture=1 input=1 AX=1", 0)?.takes_input());
        assert!(Status::parse("capture=0 input=garbage AX=1", 0).is_err());
        Ok(())
    }

    #[test]
    fn catalog_groups_only_shareable_windows_in_host_order() -> Result<()> {
        let catalog = parse_catalog(
            br#"{
      "apps":{"org.Cold":{"name":"Cold","running":false,"icon":""},"org.Mail":{"name":"Mail","running":true,"icon":"%%"},
              "org.Chat":{"name":"Chat","running":true,"icon":"iVBORw0KGgo="}},
      "windows":[{"id":1,"pid":2,"bundle":"org.Mail","title":"First"},
                 {"id":2,"pid":0,"bundle":"org.Mail","title":"Invalid"},
                 {"id":3,"pid":3,"bundle":"org.Chat","title":"Chat"},
                 {"id":4,"pid":4,"bundle":"unknown","title":"Missing"},
                 {"id":5,"pid":2,"bundle":"org.Mail","title":"Last"}]
    }"#,
        )?;
        assert!(catalog.apps["org.Cold"].windows.is_empty());
        assert_eq!(catalog.apps["org.Chat"].windows, [1]);
        let mail = &catalog.apps["org.Mail"];
        assert!(mail.icon.is_none());
        assert!(catalog.apps["org.Cold"].icon.is_none());
        assert!(catalog.apps["org.Chat"].icon.is_some());
        assert_eq!(mail.windows, [0, 2]);
        assert_eq!(catalog.windows[mail.windows[1]].id, 5);
        Ok(())
    }
}
