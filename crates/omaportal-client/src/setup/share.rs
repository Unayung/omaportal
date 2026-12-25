//! `omaportal share`: what this computer needs so that others can open its windows, and
//! what to type there.
use super::terminal::{agree, hear};
use crate::settings;
use anyhow::{Result, bail, ensure};
use std::{
    env, fs, io,
    io::Read,
    net::{IpAddr, SocketAddr, TcpStream},
    os::unix::net::UnixStream,
    path::Path,
    process::Command,
    time::Duration,
};

/// Turns SSH on, opens the firewall for it and only takes keys. Part of Omarchy.
const OMARCHY: &str = "omarchy-setup-security-sshd";
const HOST_KEY: &str = "/etc/ssh/ssh_host_ed25519_key.pub";

pub fn run() -> Result<()> {
    if cfg!(target_os = "macos") {
        // The app has a window for this, with the permissions in it.
        let shared = settings::sharing().map(|mut open| open.status());
        ensure!(
            shared.is_some_and(|said| said.is_ok_and(|s| s.success())),
            "Could not open it."
        );
        return Ok(());
    }
    desktop()?;
    // Tests have a port of their own.
    let port = env::var("OMAPORTAL_SSH_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(22);
    if !answers(port) {
        turn_on()?;
        ensure!(
            answers(port),
            "SSH is still off here, so nothing has changed for the others."
        );
    }
    let name = hostname();
    let mut places: Vec<_> = addresses().iter().map(IpAddr::to_string).collect();
    if announced() {
        places.insert(0, format!("{name}.local"));
    }
    ensure!(
        !places.is_empty(),
        "This computer is offline. Connect it to a network, then repeat this."
    );
    let user = env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .unwrap_or_else(|_| "USER".into());
    println!(
        "\nThis computer is ready. On the other one, run\n\n    omaportal setup {user}@{}",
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
    Ok(())
}

/// Whether there is something to share.
fn desktop() -> Result<()> {
    let host = settings::program("omaportal-host");
    let said = match hear(Command::new(host).args(["--bridge", "status"])) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            bail!("The installed files are incomplete. Install Omaportal on this computer again.")
        }
        said => said?,
    };
    ensure!(said.status.success(), "{}", said.reason());
    if said.text().contains("capture=1") {
        return Ok(());
    }
    ensure!(
        found("Hyprland"),
        "Only computers with Hyprland can share their windows, such as those with Omarchy. This one \
         can open the windows of others."
    );
    println!(
        "Nobody is logged in to Hyprland. Its windows can be opened elsewhere as soon as somebody has."
    );
    Ok(())
}

fn found(program: &str) -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(program).is_file()))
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

fn turn_on() -> Result<()> {
    println!("SSH is off on this computer. The others need it to get in.");
    if !found(OMARCHY) {
        // Debian's has another name than all others.
        let service = if Path::new("/etc/debian_version").exists() {
            "ssh"
        } else {
            "sshd"
        };
        bail!(
            "Turn it on, then repeat this:\n\n    sudo systemctl enable --now {service}\n\nIf there \
             is no such service, install the OpenSSH server first. A firewall has to let it through."
        );
    }
    println!(
        "\nOmarchy turns it on and opens the firewall for it. After that, only computers whose key \
         you\nadded get in. It asks for the first one now: the keys of your GitHub account, or one \
         that\nyou paste. On the other computer, omaportal setup shows you its key.\n"
    );
    ensure!(
        agree("Turn it on now? This takes your password."),
        "Nothing has changed."
    );
    ensure!(
        Command::new(OMARCHY).status()?.success(),
        "SSH isn't set up yet. Repeat this to try again."
    );
    Ok(())
}

fn hostname() -> String {
    let name = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    name.trim().split('.').next().unwrap_or_default().to_owned()
}

/// Whether others on the same network know this computer by its name.
fn announced() -> bool {
    UnixStream::connect("/run/avahi-daemon/socket").is_ok()
}

/// Where it is in its networks, beginning with the one that leads to the internet.
fn addresses() -> Vec<IpAddr> {
    let list = |args: &[&str]| hear(Command::new("ip").args(args)).map(|said| said.text());
    // Without sending anything there.
    let route = list(&["-o", "route", "get", "192.0.2.1"]).unwrap_or_default();
    let all = list(&["-o", "-4", "address", "show", "up", "scope", "global"]).unwrap_or_default();
    ordered(&route, &all)
}

fn ordered(route: &str, all: &str) -> Vec<IpAddr> {
    let after = |line: &str, word: &str| {
        let mut words = line.split_whitespace().skip_while(|w| *w != word);
        words
            .nth(1)
            .and_then(|value| value.split('/').next()?.parse().ok())
    };
    let first: Option<IpAddr> = after(route, "src");
    let rest = all.lines().filter(|line| {
        // Those only lead to this computer's own containers.
        let name = line.split_whitespace().nth(1).unwrap_or_default();
        !["docker", "br-", "veth", "virbr", "podman"]
            .iter()
            .any(|own| name.starts_with(own))
    });
    let mut found: Vec<IpAddr> = first.into_iter().collect();
    for address in rest.filter_map(|line| after(line, "inet")) {
        if !found.contains(&address) {
            found.push(address);
        }
    }
    found
}

/// The short form of the key that this computer shows to all others.
fn fingerprint() -> Option<String> {
    let said = hear(Command::new("ssh-keygen").args(["-lf", HOST_KEY])).ok()?;
    said.text().split_whitespace().nth(1).map(str::to_owned)
}

#[test]
fn knows_the_best_address() {
    let route = "192.0.2.1 via 198.51.100.1 dev wlan0 src 198.51.100.23 uid 1000 \\    cache";
    let all = "2: eth0    inet 203.0.113.7/24 brd 203.0.113.255 scope global dynamic eth0\\       valid_lft\n\
               3: wlan0    inet 198.51.100.23/24 brd 198.51.100.255 scope global dynamic wlan0\\   valid_lft\n\
               4: docker0    inet 192.0.2.65/28 brd 192.0.2.79 scope global docker0\\   valid_lft\n\
               5: tailscale0    inet 192.0.2.130/32 scope global tailscale0\\   valid_lft";
    let found = |route, all| {
        ordered(route, all)
            .iter()
            .map(IpAddr::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(found(route, all), "198.51.100.23 203.0.113.7 192.0.2.130");
    // Without a way out, there may still be other computers.
    assert_eq!(
        found("RTNETLINK answers: Network is unreachable", all),
        "203.0.113.7 198.51.100.23 192.0.2.130"
    );
    assert_eq!(found("", ""), "");
}
