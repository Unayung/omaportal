pub mod connection;
pub mod hyprland;
pub mod look;
pub mod pins;
pub mod settings;
#[cfg_attr(target_os = "linux", path = "system/linux.rs")]
#[cfg_attr(target_os = "macos", path = "system/mac.rs")]
mod system;
pub mod trouble;
pub mod versions;
