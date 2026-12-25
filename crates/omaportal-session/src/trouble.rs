//! Why a Mac can't be reached or mirrored, and what helps.
use std::{
    fmt,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// This computer has no ssh.
    Client,
    /// ssh doesn't understand its own settings here.
    Settings,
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
    /// The Mac has no Omaportal.
    Missing,
    /// The Mac's Omaportal speaks another protocol.
    Mismatch,
    /// Omaportal may not record the Mac's screen.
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

    /// What is wrong, whatever it is.
    pub fn of(error: &anyhow::Error, host: &str) -> Self {
        let known = error.downcast_ref::<Self>().cloned();
        known.unwrap_or_else(|| Self::new(Other, host, &error.to_string()))
    }

    /// Reads what ssh, the Mac's shell or Omaportal on the Mac left behind.
    /// ssh itself always exits with 255 and never translates its messages.
    pub fn ssh(host: &str, code: Option<i32>, said: &str) -> Option<Self> {
        let has = |text: &str| said.contains(text);
        let last = said.lines().rfind(|line| !line.trim().is_empty());
        let kind = match code {
            // It starts ssh, and nothing on the Mac.
            Some(126 | 127) if last.is_some_and(|line| line.starts_with("timeout:")) => Client,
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
            _ if has("Bad owner or permissions on") || has("bad configuration options") => Settings,
            _ if has("timed out") || has("No route to host") || has("not responding") => Silent,
            _ => return None,
        };
        // It says what is wrong first, and then only that it gives up.
        let reason = |line: &&str| line.contains("Bad owner") || line.contains("line ");
        let detail = match kind {
            Settings => said.lines().find(reason).or(last),
            _ => last,
        };
        Some(Self::new(kind, host, detail.unwrap_or_default()))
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
            _ if starts(&["Expected a PORTAL", "Invalid omaportal query"]) => Mismatch,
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
            Client => "This computer has no SSH client".into(),
            Settings => "This computer’s SSH settings don’t work".into(),
            Offline => "This computer is offline".into(),
            Unknown => format!("Can’t find {mac}"),
            Silent => format!("{mac} doesn’t answer"),
            Refused => format!("{mac} refuses connections"),
            Rejected => format!("{mac} doesn’t accept this computer’s key"),
            Unverified => format!("{mac} hasn’t been confirmed yet"),
            Changed => format!("{mac} has a different key than before"),
            Missing => format!("Omaportal isn’t installed on {mac}"),
            Mismatch => format!("Omaportal on {mac} doesn’t match this version"),
            Capture => format!("Omaportal can’t see the screen of {mac}"),
            Locked => format!("{mac} is locked"),
            Asleep => format!("The display of {mac} is asleep"),
            Closed => "This window is gone".into(),
            Dropped => format!("Lost the connection to {mac}"),
            Unlock => format!("Couldn’t unlock {mac}"),
            Other => format!("{mac} reports a problem"),
            Failed => "This mirror stopped working".into(),
        }
    }

    /// The title in a word or two.
    pub fn word(&self) -> &'static str {
        match self.kind {
            Offline | Unknown | Silent | Dropped => "offline",
            Locked => "locked",
            Asleep => "asleep",
            Missing => "not installed",
            Mismatch => "other version",
            _ => "needs attention",
        }
    }

    pub fn hint(&self) -> String {
        match self.kind {
            Client => "Install OpenSSH: openssh-client, openssh-clients or openssh.".into(),
            Offline => format!("Connect to a network to reach {}.", self.name()),
            Unknown => "Is the Mac on, and in the same network?".into(),
            Silent => "It may be asleep, off or in another network.".into(),
            Refused => "Turn on Remote Login on the Mac: System Settings, General, Sharing.".into(),
            Rejected => "Copy the key to the Mac once, with your Mac password.".into(),
            Unverified => "Compare its fingerprint once before you connect.".into(),
            Changed => {
                "Expected after reinstalling macOS. Otherwise, another computer may pose as your Mac."
                    .into()
            }
            Missing => "It can be installed from here.".into(),
            Mismatch => "Update both computers to the same version.".into(),
            Capture => "Allow Screen Recording for Omaportal on the Mac.".into(),
            Locked => "Unlock the Mac to continue.".into(),
            Asleep => "Wake the Mac to continue.".into(),
            Closed => "It was closed on the Mac.".into(),
            Dropped => String::new(),
            Settings | Unlock | Other | Failed => self.detail.clone(),
        }
    }

    /// What helps when run in a terminal, and what a button calls it.
    pub fn remedy(&self) -> Option<(&'static str, Vec<String>)> {
        let (label, program): (_, &[&str]) = match self.kind {
            // It also opens the window for the permissions on the Mac.
            Unverified | Rejected | Capture => ("Set up…", &["omaportal", "setup"]),
            Missing => ("Install…", &["omaportal", "setup"]),
            Mismatch => ("Update…", &["omaportal", "update", "--machine"]),
            // ssh explains a changed key better than we could.
            Changed => ("Open terminal", &["ssh"]),
            _ => return None,
        };
        let words = program.iter().copied().chain([self.host.as_str()]);
        Some((label, words.map(str::to_owned).collect()))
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
        write!(f, "{}.", self.title())?;
        let hint = self.hint();
        if !hint.is_empty() {
            write!(f, " {hint}")?;
        }
        match self.remedy() {
            Some((_, command)) => write!(f, " Run: {}", command.join(" ")),
            None => Ok(()),
        }
    }
}
impl std::error::Error for Trouble {}

/// The exit code of an unlock command if the Mac's Screen Sharing is off.
pub const SHARING_OFF: u8 = 3;

/// The Mac's name as people say it.
pub fn name(host: &str) -> &str {
    host.rsplit('@').next().unwrap_or(host)
}

const TERMINAL: &str = "xdg-terminal-exec";

pub fn terminal() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(TERMINAL).is_file()))
}

// Keeps the terminal open until the user has read the outcome.
const RUN: &str =
    r#"PATH="$HOME/.local/bin:$PATH"; "$@"; echo; read -rp "Press Enter to close this window. " _"#;

// Waits for the answer in a process of its own. Without buttons, it only tells.
const OFFER: &str = r#"run=$1 title=$2 body=$3 button=$4; shift 4
if answer=$(notify-send --app-name=Omaportal --action="run=$button" --wait -- "$title" "$body" 2>/dev/null); then
    [[ $answer != run ]] || exec "$TERMINAL_EXEC" bash -c "$run" bash "$@"
else
    notify-send --app-name=Omaportal -- "$title" "$body Run: $*"
fi"#;

fn detached(program: &str, args: &[&str], command: &[String]) -> bool {
    Command::new(program)
        .args(args)
        .args(command)
        .env("TERMINAL_EXEC", TERMINAL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// Runs a command in the user's terminal. The arguments never pass through a
/// shell's parser.
pub fn in_terminal(command: &[String]) -> bool {
    detached(TERMINAL, &["bash", "-c", RUN, "bash"], command)
}

/// A notification with a button that runs a command in the user's terminal.
pub fn offer(title: &str, body: &str, button: &str, command: &[String]) -> bool {
    let args = ["-c", OFFER, "bash", RUN, title, body, button];
    detached("bash", &args, command)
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
                "zsh:1: no such file or directory: Omaportal.app/Contents/MacOS/omaportal",
                Missing,
            ),
            (
                127,
                "timeout: failed to run command ‘ssh’: No such file or directory",
                Client,
            ),
            (1, "Error: Expected a PORTAL2 worker request", Mismatch),
            (1, "Error: omaportal query host startup timed out", Other),
        ];
        for (code, said, kind) in cases {
            let trouble =
                Trouble::ssh("me@m5", Some(code), &format!("a banner\n{said}\n\n")).unwrap();
            assert_eq!(trouble.kind, kind, "{said}");
            assert!(!trouble.title().contains("me@"));
        }
        for (said, reason) in [
            (
                "Bad owner or permissions on /etc/ssh/ssh_config.d/work.conf",
                "Bad owner or permissions on /etc/ssh/ssh_config.d/work.conf",
            ),
            (
                "/etc/ssh/ssh_config: line 3: Bad configuration option: hots\n/etc/ssh/ssh_config: terminating, 1 bad configuration options",
                "/etc/ssh/ssh_config: line 3: Bad configuration option: hots",
            ),
        ] {
            let trouble = Trouble::ssh("m5", Some(255), &format!("a banner\n{said}\n")).unwrap();
            assert_eq!((trouble.kind, trouble.hint().as_str()), (Settings, reason));
            assert_eq!(
                trouble.to_string(),
                format!("This computer’s SSH settings don’t work. {reason}")
            );
        }
        let dropped = Trouble::new(Dropped, "me@m5", "");
        assert_eq!(dropped.to_string(), "Lost the connection to m5.");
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
            ("failed", "Enable Screen Recording for omaportal", Capture),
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
            "m5 doesn’t accept this computer’s key. Copy the key to the Mac once, with your Mac password. Run: omaportal setup me@m5"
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
