//! SSH without a program for it, which an iPad doesn't have.
use anyhow::{Context, Result, bail, ensure};
use omaportal_proto::local;
use russh::{
    ChannelMsg,
    client::{self, Handle},
    keys::{
        Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
        ssh_key::LineEnding,
    },
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::{SocketAddr, ToSocketAddrs},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, runtime::Runtime, time::timeout};

pub static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("No threads for the network")
});
const CONNECT: Duration = Duration::from_secs(8);
const ANSWER: Duration = Duration::from_secs(15);
/// What an error begins with if the user has to look at the fingerprint after it.
pub const UNKNOWN: &str = "UNKNOWN_HOST ";
pub const CHANGED: &str = "CHANGED_HOST ";
/// This computer doesn't take the key of the iPad.
pub const REFUSED: &str = "KEY_REFUSED";

// The same as in omaportal-session, which needs a desktop.
const BRIDGE: &str = r#"exec /bin/sh -c 'for p in ~/Applications/Omaportal.app/Contents/MacOS/omaportal ~/.local/lib/omaportal/omaportal-host /usr/lib/omaportal/omaportal-host; do [ -x "$p" ] && exec "$p" --bridge "$@"; done; exit 127' omaportal"#;
const WINDOWS: &str = r"AppData\Local\Programs\Omaportal\omaportal-host.exe";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
pub struct Machine {
    pub host: String,
    #[serde(default = "port")]
    pub port: u16,
    pub user: String,
    /// The iPad's private key, as OpenSSH writes it.
    pub key: String,
    /// The fingerprint that the user has agreed to.
    #[serde(default)]
    pub known: Option<String>,
    #[serde(default)]
    pub windows: bool,
}
fn port() -> u16 {
    22
}
impl Machine {
    fn bridge(&self, request: &str) -> Result<String> {
        // This becomes part of a command line over there.
        let harmless = |b: u8| b.is_ascii_alphanumeric() || b" -_.".contains(&b);
        ensure!(request.bytes().all(harmless), "Invalid request");
        Ok(if self.windows {
            format!(r#"cmd /d /s /c "{WINDOWS} --bridge {request}""#)
        } else {
            format!("{BRIDGE} {request}")
        })
    }
    pub fn places(&self) -> Vec<SocketAddr> {
        let found = (self.host.as_str(), self.port).to_socket_addrs();
        found.map(Iterator::collect).unwrap_or_default()
    }
}

/// A new private key and its public half, each as OpenSSH writes it.
pub fn new_key() -> Result<String> {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)?;
    Ok(key.to_openssh(LineEnding::LF)?.to_string())
}
pub fn public_half(key: &str) -> Result<String> {
    let mut public = PrivateKey::from_openssh(key)?.public_key().clone();
    let android = cfg!(target_os = "android");
    public.set_comment(if android { "omaportal-android" } else { "omaportal-ipad" });
    Ok(public.to_openssh()?)
}

struct Check {
    known: Option<String>,
    seen: Arc<Mutex<String>>,
}
impl client::Handler for Check {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let print = key.fingerprint(HashAlg::Sha256).to_string();
        let same = self.known.as_ref() == Some(&print);
        *self.seen.lock().unwrap() = print;
        Ok(same)
    }
}

type Line = Arc<Handle<Check>>;
/// One connection for each computer, which all questions and windows share.
static LINES: LazyLock<Mutex<HashMap<Machine, Line>>> = LazyLock::new(Default::default);

async fn line(machine: &Machine) -> Result<Line> {
    let known = LINES.lock().unwrap().get(machine).cloned();
    if let Some(line) = known.filter(|line| !line.is_closed()) {
        return Ok(line);
    }
    // Nobody waits for this one with the lock. Two at once do no harm.
    let line = timeout(CONNECT, connect(machine)).await;
    let line = Arc::new(line.context("It doesn't answer")??);
    LINES.lock().unwrap().insert(machine.clone(), line.clone());
    Ok(line)
}

/// After the iPad slept, a connection may look alive that nobody holds anymore.
pub fn forget() {
    LINES.lock().unwrap().clear()
}

async fn connect(machine: &Machine) -> Result<Handle<Check>> {
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(5));
    config.keepalive_max = 2;
    config.nodelay = true;
    let seen = Arc::new(Mutex::new(String::new()));
    let check = Check {
        known: machine.known.clone(),
        seen: seen.clone(),
    };
    let address = (machine.host.as_str(), machine.port);
    let mut handle = match client::connect(Arc::new(config), address, check).await {
        Ok(handle) => handle,
        Err(russh::Error::UnknownKey) => {
            let kind = machine.known.as_ref().map_or(UNKNOWN, |_| CHANGED);
            bail!("{kind}{}", seen.lock().unwrap());
        }
        Err(e) => return Err(e).context("Could not connect"),
    };
    let key = PrivateKeyWithHashAlg::new(Arc::new(PrivateKey::from_openssh(&machine.key)?), None);
    let done = handle.authenticate_publickey(&machine.user, key).await?;
    ensure!(done.success(), REFUSED);
    Ok(handle)
}

/// Asks the host something, like the launcher does.
pub fn ask(machine: &Machine, request: &str) -> Result<Vec<u8>> {
    let command = machine.bridge(request)?;
    RUNTIME.block_on(async {
        let asked = async {
            let mut channel = line(machine).await?.channel_open_session().await?;
            channel.exec(true, command).await?;
            channel.eof().await?;
            let (mut out, mut said, mut code) = (vec![], vec![], None);
            while let Some(message) = channel.wait().await {
                match message {
                    ChannelMsg::Data { data } => out.extend_from_slice(&data),
                    ChannelMsg::ExtendedData { data, .. } => said.extend_from_slice(&data),
                    ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                    _ => {}
                }
            }
            match code {
                Some(0) => Ok(out),
                Some(127) => bail!("Omaportal isn't installed there"),
                _ => bail!("{}", String::from_utf8_lossy(&said).trim()),
            }
        };
        timeout(ANSWER, asked).await.context("It doesn't answer")?
    })
}

/// Starts a stream. What the host says comes out of a local socket, like from ssh.
pub fn stream(machine: &Machine, request: &str) -> Result<local::Stream> {
    let command = machine.bridge(request)?;
    let (ours, theirs) = local::pair()?;
    theirs.set_nonblocking(true)?;
    RUNTIME.block_on(async {
        let channel = line(machine).await?.channel_open_session().await?;
        channel.exec(false, command).await?;
        let mut near = local::AsyncStream::from_std(theirs)?;
        tokio::spawn(async move {
            let mut far = channel.into_stream();
            let _ = tokio::io::copy_bidirectional_with_sizes(&mut near, &mut far, 1 << 16, 1 << 16)
                .await;
            let _ = far.shutdown().await;
        });
        anyhow::Ok(())
    })?;
    Ok(ours)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_two_halves() -> Result<()> {
        let key = new_key()?;
        assert!(public_half(&key)?.starts_with("ssh-ed25519 "));
        assert_ne!(key, new_key()?);
        Ok(())
    }

    #[test]
    fn requests_stay_one_command() {
        let text = r#"{"host":"mini","user":"me","key":""}"#;
        let machine: Machine = serde_json::from_str(text).unwrap();
        assert_eq!(machine.port, 22);
        assert!(machine.bridge("window 12 34 30").is_ok());
        for bad in ["status; ls", "a\nb", "$(ls)", "a'b", "a|b"] {
            assert!(machine.bridge(bad).is_err(), "{bad}");
        }
    }
}
