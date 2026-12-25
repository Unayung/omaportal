//! What Hyprland knows and announces. Other desktops have none of this.
use std::{
    env,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

fn connect(socket: &str) -> Option<UnixStream> {
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    let instance = env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    UnixStream::connect(runtime.join("hypr").join(instance).join(socket)).ok()
}

/// Asks what `hyprctl` could ask, and doesn't wait long for the answer.
pub fn ask(request: &str) -> Option<serde_json::Value> {
    let mut socket = connect(".socket.sock")?;
    let patience = Some(Duration::from_millis(500));
    socket.set_read_timeout(patience).ok()?;
    socket.set_write_timeout(patience).ok()?;
    socket.write_all(request.as_bytes()).ok()?;
    let mut reply = vec![];
    socket.read_to_end(&mut reply).ok()?;
    serde_json::from_slice(&reply).ok()
}

pub fn option(name: &str) -> Option<serde_json::Value> {
    ask(&format!("j/getoption {name}"))
}

/// One line for everything that happens, such as `configreloaded>>`.
pub fn events() -> Option<UnixStream> {
    connect(".socket2.sock")
}
