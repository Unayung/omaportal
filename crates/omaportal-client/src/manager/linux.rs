//! What is different on Linux.
use std::{env, process::Command};

/// The helper that shows an icon in a panel.
pub fn tray() -> Option<Command> {
    if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("DISPLAY").is_none() {
        return None;
    }
    let program = env::current_exe().ok()?.with_file_name("omaportal-tray");
    Some(Command::new(program))
}
