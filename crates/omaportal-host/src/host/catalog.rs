//! Tells the launcher what there is.
use super::{
    names::clean,
    pictures::still,
    system::{
        apps::Apps,
        capture, desktop,
        windows::{self, Window},
    },
};
use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value, json};

/// Every window that the viewer may see, and its app.
fn windows(apps: &Apps) -> Result<Vec<(String, Window)>> {
    let windows = windows::all()?.into_iter().filter(Window::worthwhile);
    let named = windows.filter_map(|w| Some((apps.owner(&w)?, w)));
    Ok(named.collect())
}

fn catalog() -> Result<Vec<u8>> {
    let apps = Apps::installed();
    let windows = windows(&apps)?;
    let mut list = Map::new();
    for (id, app) in apps.menu() {
        let entry = json!({
            "name": app.name,
            "icon": apps.icon(id),
            "running": false,
            "system": apps.included(id),
        });
        list.insert(id.clone(), entry);
    }
    for (id, window) in &windows {
        let entry = list
            .entry(id)
            .or_insert_with(|| json!({"name": apps.name(id, window), "icon": apps.icon(id)}));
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
        let icon = apps.icon(&id);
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
    let (pixels, width, height) = capture::picture(id)?;
    still::preview(pixels, width, height)
}

/// Asks an app to end, as if somebody closed all of its windows. It may ask about
/// unsaved work first, or stay.
pub fn quit(app: &str) -> Result<()> {
    desktop::check()?;
    let mut asked = Err(anyhow!("This app has no open window"));
    // Some may already have gone with the first one.
    for (id, window) in windows(&Apps::installed())? {
        if id == app {
            asked = asked.or(window.close());
        }
    }
    asked
}

pub fn answer(kind: &str, id: u32, pid: i32) -> Result<Vec<u8>> {
    desktop::check()?;
    match kind {
        "catalog" => catalog(),
        "targets" => targets(),
        _ => preview(id, pid),
    }
}
