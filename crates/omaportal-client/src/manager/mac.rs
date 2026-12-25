//! What is different on macOS.
use anyhow::{Result, bail};
use std::{
    env,
    ffi::{CString, c_char},
    os::unix::ffi::OsStrExt,
    process::Command,
};

unsafe extern "C" {
    fn omaportal_tray(program: *const c_char);
}

/// The manager's own argument for the process that shows an icon in the menu bar.
/// AppKit wants a main thread for itself.
pub const TRAY: &str = "menu-bar";

pub fn tray() -> Option<Command> {
    // Tests don't show up on the screen of whoever runs them.
    if env::var_os("OMAPORTAL_QUIET").is_some() {
        return None;
    }
    let mut tray = Command::new(env::current_exe().ok()?);
    tray.args(["manager", TRAY]);
    Some(tray)
}

pub fn show_tray() -> Result<()> {
    let program = CString::new(env::current_exe()?.as_os_str().as_bytes())?;
    // SAFETY: Nothing else runs yet, and the name outlives the call.
    unsafe { omaportal_tray(program.as_ptr()) };
    bail!("The menu bar isn’t there")
}
