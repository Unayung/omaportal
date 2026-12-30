//! What Omaportal adds to the apps of this computer: apps and desktops of
//! other computers that the user pins, and what gives mirrors the name and
//! icon of their app.
use crate::settings::{Machine, Machines, valid};
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

#[cfg_attr(target_os = "linux", path = "pins/linux.rs")]
#[cfg_attr(target_os = "macos", path = "pins/mac.rs")]
#[cfg_attr(windows, path = "pins/windows.rs")]
mod system;
pub use system::MENU;
#[cfg(target_os = "macos")]
pub(crate) use system::{enclosing, marked};
#[cfg(windows)]
pub(crate) use system::{Com, marked};
#[cfg(target_os = "macos")]
pub use system::{own_request, renewed};

/// Every app has a bundle identifier on its computer. The desktop has none.
pub const DESKTOP: &str = "";

const PNG: &[u8] = b"\x89PNG";

pub struct Pins {
    /// Where the user's apps are.
    apps: PathBuf,
    /// Where Omaportal keeps the rest.
    data: PathBuf,
}

/// What became of the computers that pins belong to.
#[derive(Default)]
pub struct Changes<'a> {
    pub removed: Option<&'a Machine>,
    /// The computer as it was, and its new address.
    pub renamed: Option<(&'a Machine, &'a str)>,
}

impl Pins {
    /// Adds an app or the desktop to the apps of this computer, or removes
    /// it. Says whether it is there now.
    pub fn toggle(&self, machine: &Machine, bundle: &str, name: &str, icon: &[u8]) -> Result<bool> {
        let pinned = self.pinned(machine, bundle);
        if pinned {
            self.unpin(machine, bundle)?;
        } else if bundle == DESKTOP {
            self.pin_desktop(machine)?;
        } else {
            ensure!(valid(bundle), "Unsupported app identifier");
            ensure!(icon.starts_with(PNG), "Missing app icon");
            self.pin_app(machine, bundle, name, icon)?;
        }
        Ok(!pinned)
    }

    /// Follows the list of computers: names change, and pins of a computer go
    /// with it.
    pub fn sync(&self, saved: &Machines, changes: Changes) -> Result<()> {
        if let Some(machine) = changes.removed {
            self.forget(machine)?;
        }
        for machine in &saved.machines {
            self.refresh(machine)?;
            if self.pinned(machine, DESKTOP) {
                self.pin_desktop(machine)?;
            }
        }
        if let Some((old, host)) = changes.renamed
            && old.host != host
        {
            self.rename(old, host)?;
        }
        Ok(())
    }
}

fn desktop_label(machine: &Machine) -> String {
    match machine.is_phone() {
        true => machine.host.clone(),
        false => format!("Desktop ({})", machine.host),
    }
}
