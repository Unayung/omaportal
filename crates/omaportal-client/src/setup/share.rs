//! `omaportal share`: what this computer needs so that others can open its windows, and
//! what to type there.
#[cfg_attr(unix, path = "share/unix.rs")]
#[cfg_attr(windows, path = "share/windows.rs")]
mod system;

use anyhow::{Result, ensure};
use std::{
    env,
    io::Read,
    net::{SocketAddr, TcpStream},
    time::Duration,
};
pub use system::accept;

pub fn run() -> Result<()> {
    if system::elsewhere()? {
        return Ok(());
    }
    system::desktop()?;
    // Tests have a port of their own.
    let port = env::var("OMAPORTAL_SSH_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(22);
    if !answers(port) {
        system::turn_on()?;
        ensure!(
            answers(port),
            "SSH is still off here, so nothing has changed for the others."
        );
    }
    let (mut places, more) = system::places()?;
    ensure!(
        !places.is_empty(),
        "This computer is offline. Connect it to a network, then repeat this."
    );
    println!(
        "\nThis computer is ready. On the other one, run\n\n    omaportal setup {}@{}",
        system::user(),
        places.remove(0)
    );
    if !places.is_empty() {
        println!(
            "\nIf it can't find that name, use one of these instead: {}",
            places.join(", ")
        );
    }
    if let Some(print) = fingerprint() {
        println!(
            "\nIt asks whether the key of this computer is the right one. It has to show\n\n    {print}"
        );
    }
    if !more.is_empty() {
        println!("\n{more}");
    }
    Ok(())
}

/// Whether an SSH server is at work here.
fn answers(port: u16) -> bool {
    ["127.0.0.1", "::1"].into_iter().any(|address| {
        let limit = Duration::from_secs(3);
        let place = SocketAddr::new(address.parse().unwrap(), port);
        let Ok(mut stream) = TcpStream::connect_timeout(&place, limit) else {
            return false;
        };
        let mut greeting = [0; 4];
        stream.set_read_timeout(Some(limit)).is_ok()
            && stream.read_exact(&mut greeting).is_ok()
            && greeting == *b"SSH-"
    })
}

/// The short form of the key that this computer shows to all others.
fn fingerprint() -> Option<String> {
    let said = system::host_key().ok()?;
    said.text().split_whitespace().nth(1).map(str::to_owned)
}
