use crate::settings::{self, Machine, System, valid};
use crate::system;
use crate::trouble::{Kind, Trouble};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{self, Read, Write},
    net::{SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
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

/// What ssh connects to with this configuration. If it goes through another
/// computer, UDP can't follow.
fn address(config: &str) -> Option<&str> {
    let named = |word: &str| {
        let mut values = config.lines().filter_map(|line| line.split_once(' '));
        values.find(|(w, _)| *w == word).map(|(_, value)| value)
    };
    let direct = |word| named(word).is_none_or(|value| value == "none");
    (direct("proxyjump") && direct("proxycommand")).then(|| named("hostname"))?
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
    ssh.args(["-T", "-oControlPersist=no"]);
    ssh.args(system::STAYS);
    ssh.args([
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
    system::unseen(&mut ssh);
    ssh
}

/// Runs Omaportal over there, whatever system and login shell that computer has. On
/// Linux, either its installer or a package put it there.
pub const BRIDGE: &str = r#"exec /bin/sh -c 'for p in ~/Applications/Omaportal.app/Contents/MacOS/omaportal ~/.local/lib/omaportal/omaportal-host /usr/lib/omaportal/omaportal-host; do [ -x "$p" ] && exec "$p" --bridge "$@"; done; exit 127' omaportal"#;

/// The same on Windows, whose installer always takes this folder. SSH begins in the one
/// that it is in. PowerShell keeps the exit code to itself.
const WINDOWS: &str = r"AppData\Local\Programs\Omaportal\omaportal-host.exe";
pub(crate) const NOT_THERE: &str = "omaportal-host.exe is not there";

/// Beside this program, on computers that can show a phone.
const HELPER: &str = "omaportal-iphone";

/// An iPhone on a cable of this computer.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Phone {
    pub id: String,
    /// What its owner calls it.
    pub name: String,
}

pub const NO_PHONES: &str = "Omaportal can’t show an iPhone on this computer";
pub fn shows_phones() -> bool {
    settings::program(HELPER).is_file()
}

/// The keys that lead to a phone in the same network. Only `omaportal-iphone` reads them.
pub fn phone_keys(id: &str) -> PathBuf {
    settings::data().join("omaportal/phones").join(id)
}

/// Those that could be saved here.
pub fn phones() -> Result<Vec<Phone>> {
    let mut helper = Command::new(settings::program(HELPER));
    helper.args(["--bridge", "phones"]);
    system::unseen(&mut helper);
    let out = output_within(helper, Duration::from_secs(5))?;
    let out = out.context("The iPhone doesn’t answer")?;
    let said = String::from_utf8_lossy(&out.stderr);
    ensure!(out.status.success(), "{}", said.trim());
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn query_reply(host: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    if let Some(error) = bytes.strip_prefix(b"ERROR ") {
        bail!(Trouble::told(
            host,
            "failed",
            &String::from_utf8_lossy(error)
        ));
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

/// Everything that a program says, or nothing if it takes longer than this.
pub fn output_within(mut command: Command, limit: Duration) -> io::Result<Option<Output>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tell, ended) = mpsc::channel();
    let hear = |mut pipe: Box<dyn Read + Send>| {
        let tell = tell.clone();
        thread::spawn(move || {
            let mut all = vec![];
            let heard = pipe.read_to_end(&mut all).map(|_| all);
            let _ = tell.send(());
            heard
        })
    };
    let stdout = hear(Box::new(child.stdout.take().unwrap()));
    let stderr = hear(Box::new(child.stderr.take().unwrap()));
    let until = Instant::now() + limit;
    let left = || until.saturating_duration_since(Instant::now());
    let in_time = (0..2).all(|_| ended.recv_timeout(left()).is_ok());
    if !in_time {
        let _ = child.kill();
    }
    let status = child.wait()?;
    // Its own helpers may still hold the pipes.
    if !in_time {
        return Ok(None);
    }
    Ok(Some(Output {
        status,
        stdout: stdout.join().unwrap()?,
        stderr: stderr.join().unwrap()?,
    }))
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
    fn silence(&self) -> PathBuf {
        settings::cache().join("omaportal/no-udp").join(&self.host)
    }

    pub fn try_udp(&self) -> bool {
        !self.is_phone() && !silent(&self.silence())
    }

    /// Where ssh finds this computer. That takes a moment, so it comes later.
    pub fn places(&self) -> mpsc::Receiver<Vec<SocketAddr>> {
        let (tx, rx) = mpsc::channel();
        let host = self.host.clone();
        thread::spawn(move || {
            let mut ssh = Command::new("ssh");
            ssh.args(["-G", "--", &host]).stdin(Stdio::null());
            system::unseen(&mut ssh);
            let config = ssh.output().ok()?.stdout;
            let name = (address(std::str::from_utf8(&config).ok()?)?, 0);
            tx.send(name.to_socket_addrs().ok()?.collect()).ok()
        });
        rx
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
            "Invalid omaportal query"
        );
        self.managed_query(request).unwrap_or_else(|| self.ask(request))
    }

    /// The same over a connection of its own.
    pub fn ask(&self, request: &str) -> Result<Vec<u8>> {
        let trouble = |kind| Trouble::new(kind, &self.host, "");
        let out = match output_within(self.ssh(request)?, Duration::from_secs(15)) {
            Ok(Some(out)) => out,
            Ok(None) => bail!(trouble(Kind::Silent)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => bail!(trouble(Kind::Client)),
            Err(e) => return Err(e).context("Could not start ssh"),
        };
        let said = String::from_utf8_lossy(&out.stderr);
        // The CLI shows SSH diagnostics directly. The launcher needs one line.
        if request == "targets" {
            eprint!("{said}");
        }
        if !out.status.success() {
            let known = Trouble::ssh(&self.host, out.status.code(), &said);
            bail!(known.unwrap_or_else(|| trouble(Kind::Dropped)));
        }
        query_reply(&self.host, out.stdout)
    }

    pub fn managed_query(&self, request: &str) -> Option<Result<Vec<u8>>> {
        if self.is_phone() || !client::metadata(request) {
            return None;
        }
        client::query(self, request).map(|reply| query_reply(&self.host, reply))
    }

    pub fn connection_lost(&self) {
        if !self.is_phone() {
            client::lost(self)
        }
    }

    /// Starts Omaportal over there. Every shell of Windows understands this one.
    pub fn bridge(&self, request: &str) -> String {
        match self.system {
            System::Windows => format!(
                r#"cmd /d /s /c "if exist {WINDOWS} ({WINDOWS} --bridge {request}) else (echo {NOT_THERE}>&2& exit 127)""#
            ),
            _ => format!("{BRIDGE} {request}"),
        }
    }

    /// What answers for a phone runs on this computer.
    fn phone_helper(&self, program: PathBuf, request: &str) -> Command {
        let mut helper = Command::new(program);
        helper.arg("--bridge").args(request.split(' '));
        helper.env("OMAPORTAL_IPHONE", &self.id);
        system::unseen(&mut helper);
        helper
    }

    pub fn ssh(&self, request: &str) -> Result<Command> {
        self.stream_ssh(request, false)
    }

    pub fn stream_ssh(&self, request: &str, reconnect: bool) -> Result<Command> {
        ensure!(destination(&self.host), "Invalid SSH destination");
        ensure!(
            request.split(' ').all(|s| valid(s) || s == "-1"),
            "Invalid omaportal request"
        );
        if self.is_phone() {
            ensure!(shows_phones(), NO_PHONES);
            return Ok(self.phone_helper(settings::program(HELPER), request));
        }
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
        ssh.arg(self.bridge(request));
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
        fs::File::options()
            .append(true)
            .open(&note)?
            .set_modified(old)?;
        assert!(!silent(&note));
        note_silence(&note)?;
        assert!(silent(&note));
        Ok(())
    }

    #[test]
    fn waits_only_so_long_for_an_answer() -> Result<()> {
        use crate::system::shell;
        let long = Duration::from_secs(20);
        let says = shell(
            "echo yes; echo no >&2; exit 3",
            r#"[Console]::Out.Write("yes`n"); [Console]::Error.Write("no`n"); exit 3"#,
        );
        let out = output_within(says, long)?.unwrap();
        assert_eq!(
            (out.status.code(), &*out.stdout, &*out.stderr),
            (Some(3), &b"yes\n"[..], &b"no\n"[..])
        );
        // More than a pipe holds.
        let much = shell(
            "head -c 300000 /dev/zero",
            "[Console]::Out.Write('0' * 300000)",
        );
        let out = output_within(much, long)?.unwrap();
        assert_eq!(out.stdout.len(), 300_000);
        let begun = Instant::now();
        let late = shell("echo yes; exec sleep 30", "'yes'; Start-Sleep 30");
        let late = output_within(late, Duration::from_millis(50))?;
        assert!(late.is_none() && begun.elapsed() < long);
        let missing = output_within(Command::new("/nowhere/ssh"), long).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        Ok(())
    }

    #[test]
    fn queries_preserve_binary_data_and_surface_host_errors() -> Result<()> {
        assert_eq!(
            query_reply("m5", b"\x89PNG\0\xff".to_vec())?,
            b"\x89PNG\0\xff"
        );
        let error = query_reply("m5", b"ERROR permission denied\n".to_vec()).unwrap_err();
        assert_eq!(error.to_string(), "m5 reports a problem. permission denied");
        let m = Machine::default();
        for request in ["resident", "wire2 view main", "test", "catalog\nstatus"] {
            assert_eq!(
                m.query(request).unwrap_err().to_string(),
                "Invalid omaportal query"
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
    fn a_phone_is_on_this_computer() -> Result<()> {
        let phone = Machine {
            id: "0123456789abcdef".into(),
            host: "iPhone".into(),
            system: System::Iphone,
            ..Default::default()
        };
        let cmd = phone.phone_helper(HELPER.into(), "wire2 view mirror org.example.Mail 20");
        assert_eq!(cmd.get_program(), HELPER);
        let args: Vec<_> = cmd.get_args().collect();
        let request = ["--bridge", "wire2", "view", "mirror", "org.example.Mail", "20"];
        assert_eq!(args, request);
        let id = cmd.get_envs().find(|(name, _)| *name == "OMAPORTAL_IPHONE");
        assert_eq!(id.unwrap().1.unwrap(), "0123456789abcdef");
        assert!(!phone.try_udp() && phone.managed_query("status").is_none());
        let saved: serde_json::Value = serde_json::to_value(&phone)?;
        assert_eq!(saved["system"], "iphone");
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
    fn where_ssh_goes() {
        let config = "host studio\nuser sam\nhostname 192.0.2.7\nport 22\n";
        assert_eq!(address(config), Some("192.0.2.7"));
        assert_eq!(address(&format!("{config}proxycommand none\n")), Some("192.0.2.7"));
        for through in ["proxyjump gate", "proxycommand nc %h %p"] {
            assert_eq!(address(&format!("{config}{through}\n")), None);
        }
        assert_eq!(address(""), None);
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
            [
                "window",
                "42",
                "--owner",
                "77",
                "--bundle",
                "org.example.Mail",
                "--app",
                "Mail"
            ]
        );
        assert_eq!(
            args(window, &m)[8..],
            ["--title", "--mute in $(title)", "--machine", id]
        );
    }
}
