//! An iPhone on a cable of this computer, or in the same network. Since iOS 27, Xcode shows
//! and controls one with services of the phone itself, and this uses the same ones. Nothing
//! gets installed there.
use super::network::{self, Door};
use crate::protocol::Size;
use anyhow::{Context, Result, bail, ensure};
use idevice::{
    IdeviceError, IdeviceService, ReadWrite, RsdService,
    core_device::CoreDeviceServiceClient,
    core_device_proxy::CoreDeviceProxy,
    lockdown::LockdownClient,
    provider::{IdeviceProvider, UsbmuxdProvider},
    rsd::RsdHandshake,
    tcp::handle::AdapterHandle,
    usbmuxd::{Connection, UsbmuxdAddr},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, env, path::Path, rc::Rc, time::Duration};
use tokio::time::sleep;

/// Says which phone this is about, as one of the numbers from `id`.
const CHOICE: &str = "OMAPORTAL_IPHONE";
/// Shows and controls the screen. It comes with what Xcode puts on a phone.
const DISPLAY: &str = "com.apple.coredevice.displayservice";
const UNTRUSTED: &str = "The iPhone doesn’t trust this computer yet";

/// Why it lets nobody in.
fn refused(e: IdeviceError) -> anyhow::Error {
    let why = match &e {
        // It did trust this computer, and somebody took that back.
        IdeviceError::InvalidHostID => UNTRUSTED,
        // Nobody has unlocked it since it was turned on.
        IdeviceError::UnknownErrorType(why) if why == "PasswordProtected" => {
            "Wake and unlock the iPhone. It has just started."
        }
        _ => "The iPhone lets nobody in",
    };
    Err::<(), _>(e).context(why).unwrap_err()
}

/// A way into the phone. Each of its services gets a connection of its own.
#[derive(Clone)]
pub struct Phone {
    pub tunnel: AdapterHandle,
    services: RsdHandshake,
    /// None on a cable.
    door: Option<Rc<Door>>,
}
impl Phone {
    pub async fn connect() -> Result<Self> {
        let (mut tunnel, port, door) = match wired().await {
            Ok(Some((_, phone))) => {
                ensure!(phone.get_pairing_file().await.is_ok(), UNTRUSTED);
                let proxy = CoreDeviceProxy::connect(&phone).await.map_err(refused)?;
                let port = proxy.tunnel_info().server_rsd_port;
                let tunnel = proxy.create_software_tunnel()?.to_async_handle();
                (tunnel, port, None)
            }
            cable => {
                let Some((tunnel, port, door)) = network::reach().await? else {
                    cable?;
                    bail!("The iPhone isn’t connected")
                };
                (tunnel, port, Some(Rc::new(door)))
            }
        };
        let services = RsdHandshake::new(tunnel.connect(port).await?).await?;
        let mut phone = Self {
            tunnel,
            services,
            door,
        };
        if !phone.services.services.contains_key(DISPLAY) {
            let mut lockdown: LockdownClient = phone.service().await?;
            let domain = Some("com.apple.security.mac.amfi");
            let on = lockdown
                .get_value(Some("DeveloperModeStatus"), domain)
                .await?;
            ensure!(
                on.as_boolean() == Some(true),
                "Turn on Developer Mode in its settings, under Privacy & Security"
            );
            bail!("Connect it to a Mac with Xcode once. It needs that again after each start.");
        }
        Ok(phone)
    }

    pub fn is_wired(&self) -> bool {
        self.door.is_none()
    }

    pub async fn service<S: RsdService>(&mut self) -> Result<S> {
        Ok(S::connect_rsd(&mut self.tunnel, &mut self.services).await?)
    }

    /// The screen in pixels, and how many of them make a point.
    pub async fn screen(&mut self) -> Result<(Size, i32)> {
        let mut about: About = self.service().await?;
        let said = about
            .0
            .invoke_with_plist(ABOUT_DISPLAYS, Default::default())
            .await?;
        let own = said.as_dictionary().and_then(|said| {
            let displays = said.get("displays")?.as_array()?.iter();
            let mut displays = displays.filter_map(|display| display.as_dictionary());
            let own =
                displays.find(|d| d.get("primary").and_then(|p| p.as_boolean()) == Some(true))?;
            let size = own.get("nativeSize")?.as_array()?;
            let [w, h] = [0, 1].map(|i| size.get(i).and_then(|length| length.as_real()));
            let scale = own.get("pointScale")?.as_signed_integer()?;
            Some((
                Size(w? as i32, h? as i32),
                i32::try_from(scale).ok()?.max(1),
            ))
        });
        own.context("The iPhone doesn’t say how large its screen is")
    }

    pub async fn lock(&mut self) -> Result<Lock> {
        Ok(Lock(self.service().await?))
    }
}

pub struct Lock(LockdownClient);
impl Lock {
    /// Whether somebody has to unlock the phone first. Without a passcode, it is never closed.
    pub async fn closed(&mut self) -> Result<bool> {
        let closed = self.0.get_value(Some("PasswordProtected"), None).await?;
        Ok(closed.as_boolean() == Some(true))
    }
    /// Waits until somebody has done that.
    pub async fn opened(&mut self) -> Result<()> {
        while self.closed().await? {
            sleep(Duration::from_secs(1)).await;
        }
        Ok(())
    }
}

const ABOUT_DISPLAYS: &str = "com.apple.coredevice.feature.getdisplayinfo";
struct About(CoreDeviceServiceClient<Box<dyn ReadWrite>>);
impl RsdService for About {
    fn rsd_service_name() -> Cow<'static, str> {
        "com.apple.coredevice.deviceinfo".into()
    }
    async fn from_stream(stream: Box<dyn ReadWrite>) -> Result<Self, IdeviceError> {
        Ok(Self(CoreDeviceServiceClient::new(stream).await?))
    }
}

/// The number of the phone that this is about.
pub fn wanted() -> Option<String> {
    env::var(CHOICE).ok()
}

/// The same phone, if it is on a cable.
pub async fn wired() -> Result<Option<(String, UsbmuxdProvider)>> {
    let wanted = wanted();
    let mut found = connected().await?.into_iter();
    Ok(found.find(|(id, _)| wanted.as_ref().is_none_or(|wanted| wanted == id)))
}

/// Where systems keep usbmuxd, which speaks to every Apple device on a cable.
const PLACES: [&str; 4] = ["/usr/bin", "/usr/sbin", "/usr/local/bin", "/usr/local/sbin"];

/// The phones on a cable, by the numbers that this program has for them. Their own ones
/// say whose they are, and nobody else has to know.
async fn connected() -> Result<Vec<(String, UsbmuxdProvider)>> {
    let usb = UsbmuxdAddr::from_env_var()?;
    let Ok(mut list) = usb.connect(0).await else {
        // It only runs while something is plugged in.
        let there = PLACES
            .iter()
            .any(|folder| Path::new(folder).join("usbmuxd").exists());
        ensure!(
            there,
            "Install usbmuxd on this computer, and plug the iPhone in again"
        );
        return Ok(vec![]);
    };
    let devices = list.get_devices().await?.into_iter();
    let cable = devices.filter(|device| device.connection_type == Connection::Usb);
    let mut found = vec![];
    for device in cable {
        let phone = device.to_provider(usb.clone(), "omaportal");
        // iPads come by the same way.
        if about(&phone, "DeviceClass")
            .await
            .is_some_and(|class| class == "iPhone")
        {
            found.push((id(&device.udid), phone));
        }
    }
    Ok(found)
}

fn id(udid: &str) -> String {
    let digest = Sha256::digest(udid);
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What a phone tells everybody on its cable.
async fn about(phone: &UsbmuxdProvider, what: &str) -> Option<String> {
    let mut lockdown = LockdownClient::connect(phone).await.ok()?;
    let value = lockdown.get_value(Some(what), None).await.ok()?;
    Some(value.as_string()?.to_owned())
}

/// The phones that could be added here.
pub async fn list() -> Result<Value> {
    let mut phones = vec![];
    for (id, phone) in connected().await? {
        let name = about(&phone, "DeviceName").await.unwrap_or_default();
        phones.push(json!({ "id": id, "name": name }));
    }
    Ok(Value::Array(phones))
}

#[test]
fn phones_keep_their_numbers_to_themselves() {
    assert_eq!(id("a phone"), "f103c10c546368c3");
}
