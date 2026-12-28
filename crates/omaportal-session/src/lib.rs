pub mod connection;
#[cfg(not(target_os = "macos"))]
#[cfg_attr(target_os = "linux", path = "formats/linux.rs")]
#[cfg_attr(windows, path = "formats/windows.rs")]
pub mod formats;
pub mod hyprland;
pub mod look;
pub mod pins;
pub mod recent;
pub mod settings;
pub mod shortcuts;
#[cfg_attr(target_os = "linux", path = "system/linux.rs")]
#[cfg_attr(target_os = "macos", path = "system/mac.rs")]
#[cfg_attr(windows, path = "system/windows.rs")]
pub mod system;
pub mod transfer;
pub mod trouble;
pub mod versions;
