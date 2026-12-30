//! The apps of the phone, as its home screen knows them.
use super::phone::Phone;
use crate::protocol::{IPHONE, WHOLE_PHONE};
use anyhow::{Context, Result, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use idevice::{
    core_device::{AppIconTarget, AppListEntry, AppServiceClient, IconServiceClient},
    springboardservices::SpringBoardServicesClient,
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    task::{JoinSet, LocalSet},
    time::{sleep, timeout},
};

/// Icons are as large as those of other computers.
const ICON: f32 = 64.;
/// The phone paints several of them at once.
const PAINTERS: usize = 6;

type Names = BTreeMap<String, String>;

/// What the home screen calls each app there, in the language of the phone.
async fn names(phone: &mut Phone) -> Result<Names> {
    let mut home: SpringBoardServicesClient = phone.service().await?;
    let mut names = Names::new();
    collect(&home.get_icon_state(Some("2")).await?, &mut names);
    Ok(names)
}
/// Pages have apps and folders, and folders have pages.
fn collect(state: &plist::Value, names: &mut Names) {
    match state {
        plist::Value::Array(all) => all.iter().for_each(|inner| collect(inner, names)),
        plist::Value::Dictionary(entry) => {
            let text = |key| entry.get(key).and_then(plist::Value::as_string);
            if let (Some(id), Some(name)) = (text("bundleIdentifier"), text("displayName")) {
                names.insert(id.to_owned(), name.to_owned());
            }
            entry.values().for_each(|inner| collect(inner, names));
        }
        _ => {}
    }
}

/// Everything that somebody could open, for the launcher.
pub async fn catalog(phone: &mut Phone) -> Result<Value> {
    let mut service: AppServiceClient<_> = phone.service().await?;
    let mut others = phone.clone();
    let (apps, names) = tokio::try_join!(
        async { Ok(service.list_apps(false, true, false, false, true).await?) },
        names(&mut others),
    )?;
    let mut icons = icons(phone, names.keys().cloned().collect()).await;
    let entry = |app: AppListEntry| {
        let id = app.bundle_identifier;
        let entry = json!({
            // The others only have a page in the phone's settings, or nothing at all.
            "name": names.get(&id)?,
            "icon": icons.remove(&id).unwrap_or_default(),
            "running": false,
            "system": app.is_first_party,
        });
        Some((id, entry))
    };
    let apps: Map<_, _> = apps.into_iter().filter_map(entry).collect();
    ensure!(!apps.is_empty(), "The iPhone doesn’t say which apps it has");
    Ok(json!({ "host": IPHONE, "apps": apps, "windows": [] }))
}

/// Those that the phone has. Without one, an app still has its name.
async fn icons(phone: &Phone, mut wanted: Vec<String>) -> BTreeMap<String, String> {
    let share = wanted.len().div_ceil(PAINTERS).max(1);
    let here = LocalSet::new();
    let mut painters = JoinSet::new();
    while !wanted.is_empty() {
        let mut phone = phone.clone();
        let some = wanted.split_off(wanted.len().saturating_sub(share));
        let painter = async move {
            let mut painted = vec![];
            let Ok(mut service) = phone.service::<IconServiceClient<_>>().await else {
                return painted;
            };
            for id in some {
                let app = AppIconTarget::BundleIdentifier(id.clone());
                if let Ok(icon) = service.fetch_icon(app, ICON, ICON, 1., false).await {
                    painted.push((id, BASE64_STANDARD.encode(&icon.png_data)));
                }
            }
            painted
        };
        painters.spawn_local_on(painter, &here);
    }
    let painted = here.run_until(painters.join_all()).await;
    painted.into_iter().flatten().collect()
}

/// Puts an app on the screen. While somebody has to unlock the phone first, it comes as
/// soon as that is done.
pub async fn open(phone: &mut Phone, app: &str) -> Result<()> {
    if app == WHOLE_PHONE {
        return Ok(());
    }
    // It lights up, and some apps even work without unlocking it.
    let opened = launch(phone, app).await;
    let mut lock = phone.lock().await?;
    if !lock.closed().await? {
        return opened;
    }
    while lock.closed().await? {
        sleep(Duration::from_secs(1)).await;
    }
    launch(phone, app).await
}

async fn launch(phone: &mut Phone, app: &str) -> Result<()> {
    let mut service: AppServiceClient<_> = phone.service().await?;
    let launch = service.launch_application(app, &[], false, false, None, None, None);
    let answer = timeout(Duration::from_secs(12), launch).await;
    answer
        .context("The iPhone took too long to open the app")?
        .context("The iPhone doesn’t open this app")?;
    Ok(())
}

#[test]
fn folders_are_part_of_the_home_screen() {
    let app = |id: &str| {
        let mut app = plist::Dictionary::new();
        app.insert("bundleIdentifier".into(), id.into());
        app.insert("displayName".into(), format!("The {id}").into());
        plist::Value::from(app)
    };
    let mut folder = plist::Dictionary::new();
    folder.insert("displayName".into(), "Games".into());
    folder.insert(
        "iconLists".into(),
        vec![vec![app("chess"), app("go")].into()].into(),
    );
    // A bookmark, which is no app.
    let mut link = plist::Dictionary::new();
    link.insert("displayName".into(), "A page".into());
    let page = vec![app("clock"), folder.into(), link.into()];
    let mut names = Names::new();
    collect(
        &vec![vec![app("phone")].into(), page.into()].into(),
        &mut names,
    );
    assert_eq!(
        names.keys().collect::<Vec<_>>(),
        ["chess", "clock", "go", "phone"]
    );
    assert_eq!(names["go"], "The go");
}
