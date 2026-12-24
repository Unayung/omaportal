use crate::settings::{self, Machine, valid};
use crate::trouble::{Kind, Trouble};
use anyhow::{Result, bail, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[path = "manager/client.rs"]
pub mod client;

pub fn destination(s: &str) -> bool {
    let host = if let Some((user, host)) = s.split_once('@') {
        if !valid(user) || user.len() > 64 {
            return false;
        }
        host
    } else {
        s
    };
    host.len() <= 253
        && host
            .split('.')
            .all(|label| valid(label) && label.len() <= 63 && !label.ends_with('-'))
}

// Both the resident and independent workers must authenticate their own
// connection or use exactly the socket issued by this user's manager.
pub fn transport(host: &str, path: Option<&Path>, master: bool) -> Command {
    let mut ssh = Command::new("ssh");
    ssh.arg("-S").arg(path.unwrap_or(Path::new("none")));
    ssh.arg(if master {
        "-oControlMaster=yes"
    } else {
        "-oControlMaster=no"
    });
    ssh.args([
        "-T",
        "-oControlPersist=no",
        "-oForkAfterAuthentication=no",
        "-oBatchMode=yes",
        "-oForwardAgent=no",
        "-oForwardX11=no",
        "-oConnectTimeout=6",
        "-oServerAliveInterval=5",
        "-oServerAliveCountMax=2",
        "-oStrictHostKeyChecking=yes",
        "-oClearAllForwardings=yes",
        "--",
        host,
    ]);
    ssh
}

pub const BRIDGE: &str =
    "exec ~/Applications/frostlight.app/Contents/MacOS/frostlight --bridge";

fn query_reply(host: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    if let Some(error) = bytes.strip_prefix(b"ERROR ") {
        bail!(Trouble::mac(host, "failed", &String::from_utf8_lossy(error)));
    }
    Ok(bytes)
}

// Stable process boundary shared by the launcher and viewer. Selection is a
// separate action so a CHOOSE response cannot turn into another app launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchTarget<'a> {
    Desktop {
        virtual_display: bool,
    },
    // With names, so that the viewer doesn't have to ask for them again.
    Window {
        id: u32,
        pid: i32,
        bundle: &'a str,
        app: &'a str,
        title: &'a str,
    },
    Mirror(&'a str),
    Choose(&'a str),
}

#[derive(Clone, Copy)]
pub struct LaunchIntent<'a> {
    pub target: LaunchTarget<'a>,
}

impl LaunchIntent<'_> {
    pub fn args(self, machine: &Machine) -> Vec<String> {
        use LaunchTarget::*;
        let args = match self.target {
            Desktop { virtual_display } => {
                let mut args = vec!["desktop".into()];
                if virtual_display {
                    args.push("--virtual".into());
                }
                if machine.settings.windowed {
                    args.push("--window".into());
                }
                args
            }
            Window {
                id,
                pid,
                bundle,
                app,
                title,
            } => vec![
                "window".into(),
                id.to_string(),
                "--owner".into(),
                pid.to_string(),
                "--bundle".into(),
                bundle.into(),
                "--app".into(),
                app.into(),
                "--title".into(),
                title.into(),
            ],
            Mirror(bundle) => vec!["remote".into(), bundle.into()],
            Choose(bundle) => vec!["launcher".into(), "--choose".into(), bundle.into()],
        };
        machine.launch_args(args)
    }
}

/// How long to go without UDP once a firewall seems to be in its way. Trying it
/// delays a mirror by almost a second.
const UDP_AGAIN: Duration = Duration::from_secs(3600);

// The note has a byte for each time in a row. A single one can be bad luck.
fn silent(note: &Path) -> bool {
    fs::metadata(note).is_ok_and(|note| {
        let age = note.modified().map(|at| at.elapsed().unwrap_or_default());
        note.len() > 1 && age.is_ok_and(|age| age < UDP_AGAIN)
    })
}

fn note_silence(note: &Path) -> std::io::Result<()> {
    note.parent().map_or(Ok(()), fs::create_dir_all)?;
    let mut note = fs::File::options().create(true).append(true).open(note)?;
    note.write_all(b"x")
}

impl Machine {
    // frostlight doctor looks there, too.
    fn silence(&self) -> PathBuf {
        settings::cache().join("frostlight/no-udp").join(&self.host)
    }

    pub fn try_udp(&self) -> bool {
        !silent(&self.silence())
    }

    pub fn note_udp(&self, works: bool) {
        let _ = if works {
            fs::remove_file(self.silence())
        } else {
            note_silence(&self.silence())
        };
    }

    // Only a missing manager reply permits fallback. A remote error is final.
    // Previews always use a separate channel, never the resident cache.
    pub fn query(&self, request: &str) -> Result<Vec<u8>> {
        ensure!(
            client::metadata(request) || request.starts_with("preview "),
            "Invalid frostlight query"
        );
        if let Some(reply) = self.managed_query(request) {
            return reply;
        }
        let ssh = self.ssh(request)?;
        let mut command = Command::new("timeout");
        command
            .args(["-k", "2", "15"])
            .arg(ssh.get_program())
            .args(ssh.get_args())
            .stdin(Stdio::null());
        let out = command.output()?;
        let said = String::from_utf8_lossy(&out.stderr);
        // The CLI shows SSH diagnostics directly. The launcher needs one line.
        if request == "targets" {
            eprint!("{said}");
        }
        if !out.status.success() {
            let code = out.status.code();
            bail!(if code == Some(124) {
                Trouble::new(Kind::Silent, &self.host, "")
            } else {
                Trouble::ssh(&self.host, code, &said)
                    .unwrap_or_else(|| Trouble::new(Kind::Dropped, &self.host, ""))
            });
        }
        query_reply(&self.host, out.stdout)
    }

    pub fn managed_query(&self, request: &str) -> Option<Result<Vec<u8>>> {
        if !client::metadata(request) {
            return None;
        }
        client::query(self, request).map(|reply| query_reply(&self.host, reply))
    }

    pub fn connection_lost(&self) {
        client::lost(self)
    }

    pub fn ssh(&self, request: &str) -> Result<Command> {
        self.stream_ssh(request, false)
    }

    pub fn stream_ssh(&self, request: &str, reconnect: bool) -> Result<Command> {
        ensure!(destination(&self.host), "Invalid SSH destination");
        ensure!(
            request.split(' ').all(|s| valid(s) || s == "-1"),
            "Invalid frostlight request"
        );
        // A direct query is already a fallback. A retry must also be able
        // to escape a stalled pre-suspend master.
        let path = if reconnect || client::metadata(request) {
            None
        } else {
            client::path(
                self,
                request.starts_with("wire2 ") || request.starts_with("quic wire2 "),
            )
        };
        let mut ssh = transport(&self.host, path.as_deref(), false);
        ssh.arg(format!("{BRIDGE} {request}"));
        Ok(ssh)
    }

    pub fn launch_args(&self, mut args: Vec<String>) -> Vec<String> {
        args.extend(["--machine".into(), self.selector()]);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udp_rests_once_it_failed_twice_in_a_row() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let note = folder.path().join("new/sam@studio");
        assert!(!silent(&note));
        note_silence(&note)?;
        assert!(!silent(&note));
        note_silence(&note)?;
        assert!(silent(&note));
        // Later, a single failure is enough to leave it alone again.
        let old = std::time::SystemTime::now() - UDP_AGAIN;
        fs::File::options().append(true).open(&note)?.set_modified(old)?;
        assert!(!silent(&note));
        note_silence(&note)?;
        assert!(silent(&note));
        Ok(())
    }

    #[test]
    fn queries_preserve_binary_data_and_surface_host_errors() -> Result<()> {
        assert_eq!(query_reply("m5", b"\x89PNG\0\xff".to_vec())?, b"\x89PNG\0\xff");
        let error = query_reply("m5", b"ERROR permission denied\n".to_vec()).unwrap_err();
        assert_eq!(error.to_string(), "m5 reports a problem. permission denied");
        let m = Machine::default();
        for request in ["resident", "wire2 view main", "test", "catalog\nstatus"] {
            assert_eq!(
                m.query(request).unwrap_err().to_string(),
                "Invalid frostlight query"
            );
        }
        Ok(())
    }

    #[test]
    fn retries_and_unconfigured_hosts_open_an_independent_connection() -> Result<()> {
        let machine = Machine {
            host: "mac-mini".into(),
            ..Default::default()
        };
        for retry in [false, true] {
            let cmd = machine.stream_ssh("wire2 control window 7", retry)?;
            let args: Vec<_> = cmd.get_args().collect();
            assert!(args.windows(2).any(|a| a[0] == "-S" && a[1] == "none"));
            assert!(args.iter().any(|v| *v == "-oStrictHostKeyChecking=yes"));
        }
        Ok(())
    }

    #[test]
    fn destinations() {
        for s in ["mac", "work_mac", "name@host.example", "10.1.2.3"] {
            assert!(destination(s));
        }
        for s in [
            "",
            "-oProxyCommand=bad",
            "user@-o",
            "a@b@c",
            "host:22",
            "a b",
            "host\n",
            "a;true",
            "u:pw@h",
            "*",
            "a..b",
            "$(id)",
        ] {
            assert!(!destination(s));
        }
    }

    #[test]
    fn process_launch_contract() {
        use LaunchTarget::*;
        let mut m = Machine {
            id: "0123456789abcdef".into(),
            ..Default::default()
        };
        m.settings.windowed = true;
        let id = "id:0123456789abcdef";
        assert_eq!(
            m.launch_args(vec!["pick".into()]),
            ["pick", "--machine", id]
        );
        let args = |target, m: &Machine| LaunchIntent { target }.args(m);
        assert_eq!(
            args(
                Desktop {
                    virtual_display: true
                },
                &m
            ),
            ["desktop", "--virtual", "--window", "--machine", id]
        );
        assert_eq!(
            args(Mirror("org.example.Mail"), &m),
            ["remote", "org.example.Mail", "--machine", id]
        );
        assert_eq!(
            args(Choose("org.example.Mail"), &m),
            ["launcher", "--choose", "org.example.Mail", "--machine", id]
        );
        let window = Window {
            id: 42,
            pid: 77,
            bundle: "org.example.Mail",
            app: "Mail",
            title: "--mute in $(title)",
        };
        assert_eq!(
            args(window, &m)[..8],
            ["window", "42", "--owner", "77", "--bundle", "org.example.Mail", "--app", "Mail"]
        );
        assert_eq!(
            args(window, &m)[8..],
            ["--title", "--mute in $(title)", "--machine", id]
        );
    }
}
