use crate::auth::{validate_password_bytes, validate_user};
use anyhow::{Context, Result, bail, ensure};
use std::env;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const PROMPT_TIMEOUT: Duration = Duration::from_secs(240);
/// The exit code of the prompt if it can't show a window.
const NO_WINDOW: i32 = 3;

/// Reads a 2-byte big-endian length-prefixed password from `reader` into a
/// zeroizing buffer and validates its length (1..=256) and printable ASCII range.
pub fn read_framed_password<R: Read>(reader: &mut R) -> Result<Zeroizing<Vec<u8>>> {
    let mut len_buf = [0u8; 2];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => bail!("Unlock cancelled"),
        Err(e) => return Err(e).context("reading password length"),
    }
    let len = u16::from_be_bytes(len_buf) as usize;
    ensure!(
        (1..=256).contains(&len),
        "invalid password length ({len})"
    );
    let mut pw = Zeroizing::new(vec![0u8; len]);
    reader
        .read_exact(&mut pw)
        .context("reading password bytes")?;
    validate_password_bytes(&pw)?;
    Ok(pw)
}

fn run_hyprctl(args: &[&str]) {
    if let Ok(mut child) = Command::new("hyprctl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while std::time::Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct HyprlandRules {
    active: bool,
}

impl HyprlandRules {
    fn install() -> Self {
        let active = env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
            .is_some_and(|v| !v.is_empty());
        if active {
            run_hyprctl(&[
                "eval",
                r#"local r={name="omaportal-password",enabled=true,match={class="^omaportal-password$"},float=true,center=true,dim_around=true}; if hl.plugin and hl.plugin.hyprbars then r["hyprbars:no_bar"]=true end; hl.window_rule(r)"#,
            ]);
        }
        Self { active }
    }
}

impl Drop for HyprlandRules {
    fn drop(&mut self) {
        if self.active {
            run_hyprctl(&[
                "eval",
                r#"hl.window_rule({name="omaportal-password",enabled=false,match={class="^omaportal-password$"}})"#,
            ]);
        }
    }
}

/// The viewer, which can draw a window like all others of Omaportal.
fn viewer() -> PathBuf {
    let sibling = env::current_exe().map(|exe| exe.with_file_name("omaportal"));
    sibling
        .ok()
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "omaportal".into())
}

/// Asks for the password in a window of its own, which answers over a private
/// `UnixStream::pair()`. Dropping it closes the window.
pub struct Prompt {
    child: Child,
    socket: UnixStream,
    _rules: HyprlandRules,
}

impl Prompt {
    pub fn open(user: &str, host: &str) -> Result<Self> {
        let mut prompt = Command::new(viewer());
        Self::run(prompt.args(["--ask-password", user, host]), user, host)
    }

    fn run(helper: &mut Command, user: &str, host: &str) -> Result<Self> {
        validate_user(user)?;
        ensure!(!host.is_empty(), "empty host");
        let _rules = HyprlandRules::install();
        let (socket, theirs) =
            UnixStream::pair().context("creating private password socket pair")?;
        socket.set_read_timeout(Some(PROMPT_TIMEOUT))?;
        let child = helper
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(Stdio::null())
            .spawn()
            .context("Could not start the password prompt")?;
        Ok(Self {
            child,
            socket,
            _rules,
        })
    }

    pub fn answer(mut self) -> Result<Zeroizing<Vec<u8>>> {
        let typed = read_framed_password(&mut self.socket);
        // It is closing by now, unless nobody answered.
        let deadline = Instant::now() + Duration::from_secs(2);
        let status = loop {
            match self.child.try_wait()? {
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                status => break status,
            }
        };
        ensure!(
            status.and_then(|status| status.code()) != Some(NO_WINDOW),
            "Could not open a window to ask for the password"
        );
        let typed = typed?;
        ensure!(
            status.is_some_and(|status| status.success()),
            "Unlock cancelled"
        );
        Ok(typed)
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn framed_password_delivery_and_validation() -> Result<()> {
        let (mut r, mut w) = UnixStream::pair()?;
        w.write_all(&6u16.to_be_bytes())?;
        w.write_all(b"Abc!12")?;
        drop(w);
        let pw = read_framed_password(&mut r)?;
        assert_eq!(&*pw, b"Abc!12");

        // Closed stream -> cancelled.
        let (mut r2, w2) = UnixStream::pair()?;
        drop(w2);
        assert!(read_framed_password(&mut r2).is_err());

        // Length 0 or > 256 rejected.
        let (mut r3, mut w3) = UnixStream::pair()?;
        w3.write_all(&0u16.to_be_bytes())?;
        drop(w3);
        assert!(read_framed_password(&mut r3).is_err());

        let (mut r4, mut w4) = UnixStream::pair()?;
        w4.write_all(&257u16.to_be_bytes())?;
        drop(w4);
        assert!(read_framed_password(&mut r4).is_err());

        // What the helper itself does.
        let ask =
            |script: &str| Prompt::run(Command::new("sh").args(["-c", script]), "alice", "studio");
        let typed = ask(r"printf '\000\003abc' >&0")?.answer()?;
        assert_eq!(&*typed, b"abc");
        let error = |script: &str| {
            ask(script)
                .and_then(Prompt::answer)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(error("exit 1"), "Unlock cancelled");
        assert_eq!(
            error(r"printf '\000\003abc' >&0; exit 1"),
            "Unlock cancelled"
        );
        assert!(error("exit 3").contains("window"));
        // It doesn't outlive the attempt.
        let open = ask("exec sleep 100")?;
        let pid = open.child.id();
        drop(open);
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());

        // Non-ASCII rejected.
        let (mut r5, mut w5) = UnixStream::pair()?;
        w5.write_all(&3u16.to_be_bytes())?;
        w5.write_all(b"a\x00b")?;
        drop(w5);
        assert!(read_framed_password(&mut r5).is_err());
        Ok(())
    }
}
