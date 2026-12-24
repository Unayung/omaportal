//! Why a Mac can't be reached or mirrored, and what helps.
use std::{
    fmt,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// This computer has no network.
    Offline,
    /// The Mac's name doesn't resolve.
    Unknown,
    /// Asleep, off or somewhere else.
    Silent,
    /// Remote Login is off.
    Refused,
    /// The Mac doesn't accept the SSH key.
    Rejected,
    /// Nobody confirmed the Mac's own key yet.
    Unverified,
    /// The Mac's own key isn't the confirmed one.
    Changed,
    /// The Mac has no Frostlight.
    Missing,
    /// The Mac's Frostlight speaks another protocol.
    Mismatch,
    /// Frostlight may not record the Mac's screen.
    Capture,
    Locked,
    Asleep,
    /// The window or its app is gone.
    Closed,
    /// The connection broke, for whatever reason.
    Dropped,
    /// The unlock command didn't work.
    Unlock,
    /// Anything else, in the words of the Mac.
    Other,
    /// Something on this side went wrong.
    Failed,
}
use Kind::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub kind: Kind,
    /// The SSH destination, for commands.
    host: String,
    detail: String,
}

impl Trouble {
    pub fn new(kind: Kind, host: &str, detail: &str) -> Self {
        Self {
            kind,
            host: host.into(),
            detail: detail.trim().trim_start_matches("Error: ").into(),
        }
    }

    /// Reads what ssh, the Mac's shell or Frostlight on the Mac left behind.
    /// ssh itself always exits with 255 and never translates its messages.
    pub fn ssh(host: &str, code: Option<i32>, said: &str) -> Option<Self> {
        let has = |text: &str| said.contains(text);
        let last = said.lines().rfind(|line| !line.trim().is_empty());
        let kind = match code {
            Some(126 | 127) => Missing,
            Some(0) => return None,
            Some(code) if code != 255 => return Some(Self::mac(host, "failed", last?)),
            _ if has("HOST IDENTIFICATION HAS CHANGED") => Changed,
            _ if has("Host key verification failed") || has("host key is known for") => Unverified,
            // Without a network, no name resolves either.
            _ if has("Network is unreachable") || has("Temporary failure in name") => Offline,
            _ if has("Could not resolve hostname") => Unknown,
            _ if has("Connection refused") => Refused,
            _ if has("Permission denied (") || has("Too many authentication failures") => Rejected,
            _ if has("timed out") || has("No route to host") || has("not responding") => Silent,
            _ => return None,
        };
        Some(Self::new(kind, host, last.unwrap_or_default()))
    }

    /// What the Mac answered. Older hosts only have the code "failed".
    pub fn mac(host: &str, code: &str, detail: &str) -> Self {
        let detail = detail.trim().trim_start_matches("Error: ");
        let starts = |texts: &[&str]| texts.iter().any(|text| detail.starts_with(text));
        let kind = match code {
            "locked" => Locked,
            "asleep" => Asleep,
            _ if starts(&["Enable Screen Recording"]) => Capture,
            _ if starts(&["Window no longer", "Window closed", "Application closed"]) => Closed,
            _ if starts(&["Expected a FROST", "Invalid frostlight query"]) => Mismatch,
            _ => Other,
        };
        Self::new(kind, host, detail)
    }

    fn name(&self) -> &str {
        name(&self.host)
    }

    pub fn title(&self) -> String {
        let mac = self.name();
        match self.kind {
            Offline => "This computer is offline".into(),
            Unknown => format!("Can’t find {mac}"),
            Silent => format!("{mac} doesn’t answer"),
            Refused => format!("{mac} refuses connections"),
            Rejected => format!("{mac} doesn’t accept this computer’s key"),
            Unverified => format!("{mac} hasn’t been confirmed yet"),
            Changed => format!("{mac} has a different key than before"),
            Missing => format!("Frostlight isn’t installed on {mac}"),
            Mismatch => format!("Frostlight on {mac} doesn’t match this version"),
            Capture => format!("Frostlight can’t see the screen of {mac}"),
            Locked => format!("{mac} is locked"),
            Asleep => format!("The display of {mac} is asleep"),
            Closed => "This window is gone".into(),
            Dropped => format!("Lost the connection to {mac}"),
            Unlock => format!("Couldn’t unlock {mac}"),
            Other => format!("{mac} reports a problem"),
            Failed => "This mirror stopped working".into(),
        }
    }

    pub fn hint(&self) -> String {
        match self.kind {
            Offline => format!("Connect to a network to reach {}.", self.name()),
            Unknown => "Is the Mac on, and in the same network?".into(),
            Silent => "It may be asleep, off or in another network.".into(),
            Refused => "Turn on Remote Login on the Mac: System Settings, General, Sharing.".into(),
            Rejected => "Copy the key to the Mac once, with your Mac password.".into(),
            Unverified => "Connect once in a terminal and confirm its key.".into(),
            Changed => {
                "Expected after reinstalling macOS. Otherwise, another computer may pose as your Mac."
                    .into()
            }
            Missing => "Install it there first.".into(),
            Mismatch => "Update both computers to the same version.".into(),
            Capture => "Open Frostlight on the Mac and allow Screen Recording.".into(),
            Locked => "Unlock the Mac to continue.".into(),
            Asleep => "Wake the Mac to continue.".into(),
            Closed => "It was closed on the Mac.".into(),
            Dropped => String::new(),
            Unlock | Other | Failed => self.detail.clone(),
        }
    }

    /// What to run in a terminal about it.
    pub fn command(&self) -> Option<Vec<String>> {
        let program = match self.kind {
            Rejected => "ssh-copy-id",
            // ssh explains a changed key better than we could.
            Unverified | Changed => "ssh",
            _ => return None,
        };
        Some(vec![program.into(), self.host.clone()])
    }

    /// How long to wait before the next try. Without one, the user decides.
    pub fn delay(&self, tries: u32) -> Option<Duration> {
        match self.kind {
            Closed | Unlock | Other | Failed => None,
            Dropped if tries == 0 => Some(Duration::ZERO),
            Offline | Unknown | Silent | Refused | Dropped | Locked | Asleep => {
                Some(Duration::from_millis(400 << tries.min(4)))
            }
            // Somebody has to change something first.
            _ => Some(Duration::from_secs(5)),
        }
    }
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}. {}", self.title(), self.hint())?;
        match self.command() {
            Some(command) => write!(f, " Run: {}", command.join(" ")),
            None => Ok(()),
        }
    }
}
impl std::error::Error for Trouble {}

/// The Mac's name as people say it.
pub fn name(host: &str) -> &str {
    host.rsplit('@').next().unwrap_or(host)
}

const TERMINAL: &str = "xdg-terminal-exec";

pub fn terminal() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(TERMINAL).is_file()))
}

/// Runs a command in the user's terminal and keeps that open until they have
/// read the outcome. The arguments never pass through a shell's parser.
pub fn in_terminal(command: &[String]) -> bool {
    let script = r#""$@"; echo; read -rp "Press Enter to close this window. " _"#;
    Command::new(TERMINAL)
        .args(["bash", "-c", script, "bash"])
        .args(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_ssh_says() {
        let cases = [
            (
                255,
                "ssh: connect to host m5 port 22: Network is unreachable",
                Offline,
            ),
            (
                255,
                "ssh: Could not resolve hostname m5: Temporary failure in name resolution",
                Offline,
            ),
            (
                255,
                "ssh: Could not resolve hostname m5: Name or service not known",
                Unknown,
            ),
            (
                255,
                "ssh: connect to host m5 port 22: Connection timed out",
                Silent,
            ),
            (
                255,
                "ssh: connect to host m5 port 22: No route to host",
                Silent,
            ),
            (255, "Connection timed out during banner exchange", Silent),
            (255, "Timeout, server m5 not responding.", Silent),
            (
                255,
                "ssh: connect to host m5 port 22: Connection refused",
                Refused,
            ),
            (
                255,
                "me@m5: Permission denied (publickey,password,keyboard-interactive).",
                Rejected,
            ),
            (
                255,
                "No ED25519 host key is known for m5 and you have requested strict checking.\nHost key verification failed.",
                Unverified,
            ),
            (
                255,
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed.",
                Changed,
            ),
            (
                127,
                "zsh:1: no such file or directory: frostlight.app/Contents/MacOS/frostlight",
                Missing,
            ),
            (1, "Error: Expected a FROST2 worker request", Mismatch),
            (1, "Error: frostlight query host startup timed out", Other),
        ];
        for (code, said, kind) in cases {
            let trouble =
                Trouble::ssh("me@m5", Some(code), &format!("a banner\n{said}\n\n")).unwrap();
            assert_eq!(trouble.kind, kind, "{said}");
            assert!(!trouble.title().contains("me@"));
        }
        // The Mac's own words never pass for a problem of ssh.
        let other = Trouble::ssh("m5", Some(1), "Error: Connection refused").unwrap();
        assert_eq!(
            (other.kind, other.hint().as_str()),
            (Other, "Connection refused")
        );
        for (code, said) in [
            (Some(0), "motd"),
            (Some(1), " \n"),
            (Some(255), ""),
            (None, ""),
        ] {
            assert_eq!(Trouble::ssh("m5", code, said), None);
        }
    }

    #[test]
    fn reads_what_the_mac_says() {
        for (code, detail, kind) in [
            ("locked", "macOS could not start display capture.", Locked),
            (
                "asleep",
                "Mac display is asleep. Wake it to resume.",
                Asleep,
            ),
            ("failed", "Enable Screen Recording for frostlight", Capture),
            (
                "failed",
                "Window no longer available. Reopen the picker.",
                Closed,
            ),
            ("failed", "Window closed.", Closed),
            ("failed", "Application closed", Closed),
            ("failed", "Virtual display unavailable", Other),
            // Only the code may lead to a sign-in.
            ("failed", "locked", Other),
        ] {
            assert_eq!(Trouble::mac("m5", code, detail).kind, kind, "{detail}");
        }
    }

    #[test]
    fn helps() {
        let trouble = |kind| Trouble::new(kind, "me@m5", "Error: detail");
        assert_eq!(
            trouble(Rejected).to_string(),
            "m5 doesn’t accept this computer’s key. Copy the key to the Mac once, with your Mac password. Run: ssh-copy-id me@m5"
        );
        assert_eq!(trouble(Other).to_string(), "m5 reports a problem. detail");
        // Never repeat a launch or a refused request without being asked.
        assert_eq!(trouble(Closed).delay(0), None);
        assert_eq!(trouble(Other).delay(0), None);
        assert_eq!(trouble(Dropped).delay(0), Some(Duration::ZERO));
        assert_eq!(trouble(Dropped).delay(1), Some(Duration::from_millis(800)));
        assert_eq!(trouble(Silent).delay(99), Some(Duration::from_millis(6400)));
    }
}
