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

/// Sends what `hyprctl` could send, and doesn't wait long for the answer.
pub fn request(request: &str) -> Option<Vec<u8>> {
    let mut socket = connect(".socket.sock")?;
    let patience = Some(Duration::from_millis(500));
    socket.set_read_timeout(patience).ok()?;
    socket.set_write_timeout(patience).ok()?;
    socket.write_all(request.as_bytes()).ok()?;
    let mut reply = vec![];
    socket.read_to_end(&mut reply).ok()?;
    Some(reply)
}

/// Runs this Lua in Hyprland. Otherwise, says what is wrong with it.
pub fn eval(lua: &str) -> Result<(), String> {
    let reply = request(&format!("/eval {lua}")).ok_or("Hyprland doesn't answer")?;
    let reply = String::from_utf8_lossy(&reply);
    match reply.trim() {
        "ok" => Ok(()),
        error => Err(error.to_owned()),
    }
}

pub fn ask(what: &str) -> Option<serde_json::Value> {
    serde_json::from_slice(&request(what)?).ok()
}

/// Windows of this class float in the middle from now on, in this size or
/// the one that they ask for. The user's configuration stays as it is.
pub fn float(name: &str, class: &str, size: Option<(f32, f32)>) {
    let size = size.map_or(String::new(), |(width, height)| {
        format!(",size=\"{width:.0} {height:.0}\"")
    });
    let _ = request(&format!(
        "/eval hl.window_rule({{name=\"{name}\",enabled=true,match={{class=\"{class}\"}},float=true,center=true{size}}})"
    ));
}

/// Gives a floating window another size. It can't do that itself.
pub fn resize(class: &str, (width, height): (f32, f32)) {
    let window = format!("window=\"class:{class}\"");
    let _ = request(&format!(
        "/eval hl.dispatch(hl.dsp.window.resize({{x={width:.0},y={height:.0},relative=false,{window}}}))"
    ));
    let _ = request(&format!(
        "/eval hl.dispatch(hl.dsp.window.center({{{window}}}))"
    ));
}

pub fn option(name: &str) -> Option<serde_json::Value> {
    ask(&format!("j/getoption {name}"))
}

/// One line for everything that happens, such as `configreloaded>>`.
pub fn events() -> Option<UnixStream> {
    connect(".socket2.sock")
}
