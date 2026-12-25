//! Tells the launcher what there is.
use super::{
    apps::{self, App, Apps, clean},
    capture::{Camera, Subject},
    desktop,
    mirror::worthwhile,
    still,
    windows::{self, Window},
};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

/// The icon of an app as text, or nothing. Drawing them takes a while, so they stay
/// for as long as this process.
fn icon(app: &App) -> String {
    type Drawn = BTreeMap<PathBuf, (Option<SystemTime>, String)>;
    static ICONS: Mutex<Drawn> = Mutex::new(BTreeMap::new());
    let Some(path) = apps::picture(&app.icon) else {
        return String::new();
    };
    let changed = path.metadata().and_then(|m| m.modified()).ok();
    let mut icons = ICONS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((drawn, icon)) = icons.get(&path)
        && *drawn == changed
    {
        return icon.clone();
    }
    let icon = still::icon(&path).map_or(String::new(), |png| STANDARD.encode(png));
    icons.insert(path, (changed, icon.clone()));
    icon
}

/// Every window that the viewer may see, and its app.
fn windows(apps: &Apps) -> Result<Vec<(String, Window)>> {
    let windows = windows::all()?.into_iter().filter(worthwhile);
    let named = windows.filter_map(|w| Some((apps.owner(&w)?, w)));
    Ok(named.collect())
}

fn catalog() -> Result<Vec<u8>> {
    let apps = Apps::installed();
    let windows = windows(&apps)?;
    let mut list = Map::new();
    for (id, app) in apps.menu() {
        let entry = json!({"name": app.name, "icon": icon(app), "running": false});
        list.insert(id.clone(), entry);
    }
    for (id, window) in &windows {
        let entry = list.entry(id).or_insert_with(|| {
            let icon = apps.get(id).map_or(String::new(), icon);
            json!({"name": apps.name(id, window), "icon": icon})
        });
        entry["running"] = Value::Bool(true);
    }
    let rows: Vec<_> = windows
        .iter()
        .map(|(id, window)| {
            let title = clean(window.title_or_class());
            json!({"id": window.id, "pid": window.pid, "bundle": id, "title": title})
        })
        .collect();
    Ok(serde_json::to_vec(&json!({"apps": list, "windows": rows}))?)
}

fn targets() -> Result<Vec<u8>> {
    let apps = Apps::installed();
    let mut rows = String::new();
    for (id, window) in windows(&apps)? {
        let icon = apps.get(&id).map_or(String::new(), icon);
        let (name, title) = (apps.name(&id, &window), clean(window.title_or_class()));
        let (number, pid) = (window.id, window.pid);
        rows += &format!("{id}\t{icon}\t{number}\t{pid}\t{name}\t{title}\n");
    }
    Ok(rows.into_bytes())
}

fn preview(id: u32, pid: i32) -> Result<Vec<u8>> {
    let windows = windows(&Apps::installed())?;
    let window = windows.iter().find(|(_, w)| w.id == id && w.pid == pid);
    window.context("Window closed")?;
    let (pixels, width, height) = Camera::new(&Subject::Window(id), false)?.picture()?;
    still::preview(pixels, width, height)
}

pub fn answer(kind: &str, id: u32, pid: i32) -> Result<Vec<u8>> {
    desktop::check()?;
    match kind {
        "catalog" => catalog(),
        "targets" => targets(),
        _ => preview(id, pid),
    }
}
