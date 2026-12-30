//! The way to the phone without its cable. While it is on the cable, and trusts this computer
//! for that, both make keys for each other. With them, they meet again in the same network.
use super::phone::{self, Phone};
use anyhow::{Context, Result, anyhow, ensure};
use idevice::{
    IdeviceError, IdeviceService,
    remote_pairing::{
        PeerDevice, RemotePairingClient, RemotePairingLockdownService, RpPairingFile,
        RpPairingSocket, RpPairingSocketProvider, connect_tls_psk_tunnel_native,
    },
    tcp::{adapter::Adapter, handle::AdapterHandle},
};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use omaportal_session::{
    connection::phone_keys,
    settings::atomic_write,
    system::{computer, private_folder},
};
use plist::{Dictionary, Value};
use ring::{aead, hkdf, signature};
use serde::Serialize;
use socket2::SockRef;
use std::{
    collections::HashMap,
    fs, io,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use uuid::Uuid;

/// What phones offer in a network to those who have their keys.
const SERVICE: &str = "_remotepairing._tcp.local.";
/// How long to look for one. It answers within a second, unless it sleeps.
const LOOK: Duration = Duration::from_secs(3);
/// How long it may take to let somebody in.
const ANSWER: Duration = Duration::from_secs(5);
/// How long nothing may arrive there until it counts as gone.
const GONE: Duration = Duration::from_secs(5);
/// How long to wait for somebody to unlock it.
const PATIENCE: Duration = Duration::from_secs(120);

const SILENT: &str = "The iPhone doesn’t answer in this network";

/// How the phone lists this computer.
fn here() -> String {
    format!("Omaportal on {}", computer())
}

/// What both know about each other.
struct Keys {
    ours: RpPairingFile,
    phone: Identity,
}

/// The phone, as it introduced itself on the cable.
#[derive(Debug, PartialEq)]
struct Identity {
    name: Vec<u8>,
    /// It signs with the other half of this one.
    key: Vec<u8>,
}

impl Keys {
    fn load(id: &str) -> Option<Self> {
        Self::read(&fs::read(phone_keys(id)).ok()?)
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let all: Dictionary = plist::from_bytes(bytes).ok()?;
        let part = |what| Some(all.get(what)?.as_data()?.to_vec());
        let (name, key) = (part("phone_name")?, part("phone_key")?);
        let ours = RpPairingFile::from_bytes(bytes).ok()?;
        ours.alt_irk()?;
        Some(Self {
            ours,
            phone: Identity { name, key },
        })
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        let mut all: Dictionary = plist::from_bytes(&self.ours.to_bytes())?;
        let Identity { name, key } = &self.phone;
        all.insert("phone_name".into(), Value::Data(name.clone()));
        all.insert("phone_key".into(), Value::Data(key.clone()));
        let mut bytes = vec![];
        plist::to_writer_xml(&mut bytes, &all)?;
        Ok(bytes)
    }

    /// Where the phone is. What it calls itself there says nothing to anybody else.
    fn find(&self) -> Result<Option<SocketAddr>> {
        let network = ServiceDaemon::new()?;
        let answers = network.browse(SERVICE)?;
        let end = Instant::now() + LOOK;
        let place = loop {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(answer) = answers.recv_timeout(left) else {
                break None;
            };
            let ServiceEvent::ServiceResolved(it) = answer else {
                continue;
            };
            let known = || {
                let name = it.get_property_val_str("identifier")?;
                let tag = it.get_property_val_str("authTag")?;
                Some(PeerDevice::validate_auth_tag(
                    self.ours.alt_irk()?,
                    name,
                    tag,
                ))
            };
            let address = it.get_addresses_v4().into_iter().next();
            if let Some(address) = address.filter(|_| known() == Some(true)) {
                break Some(SocketAddr::new(address.into(), it.get_port()));
            }
        };
        let _ = network.shutdown();
        Ok(place)
    }
}

/// While the phone is on its cable. It takes new keys without asking anybody then, and those
/// that it still knows stay.
pub async fn meet() -> Result<()> {
    let mut lock = Phone::connect().await?.lock().await?;
    let unlocked = async {
        while lock.closed().await? {
            sleep(Duration::from_secs(1)).await;
        }
        anyhow::Ok(())
    };
    timeout(PATIENCE, unlocked).await??;
    let phone = phone::wired().await?;
    let (id, cable) = phone.context("Connect the iPhone with its cable")?;
    let mut ours = match Keys::load(&id) {
        Some(keys) => keys.ours,
        None => {
            let mut ours = RpPairingFile::generate(&here());
            // This would come from the name of the computer, and others may have the same one.
            ours.identifier = Uuid::new_v4().to_string().to_uppercase();
            ours
        }
    };
    let service = RemotePairingLockdownService::connect(&cable).await?;
    let socket = service.idevice.get_socket().context("It hung up")?;
    let phone = introduce(RpPairingSocket::new(socket), &mut ours).await?;
    let Some(phone) = phone else { return Ok(()) };
    let keys = Keys { ours, phone }.bytes()?;
    let file = phone_keys(&id);
    private_folder(file.parent().unwrap())?;
    atomic_write(file, &keys)
}

/// Who the phone is, if it hasn't known this computer yet.
async fn introduce<S: RpPairingSocketProvider + Send>(
    socket: S,
    ours: &mut RpPairingFile,
) -> Result<Option<Identity>> {
    let said = Said::default();
    let mut client = RemotePairingClient::new(Witness(socket, said.clone()), &here());
    let before = ours.e_public_key;
    // The phone only asks for a number if it has no cable.
    client.connect(ours, async || "000000".into()).await?;
    if ours.e_public_key == before {
        return Ok(None);
    }
    let said = said.lock().unwrap();
    let phone = Identity::told(&said, client.encryption_key());
    phone.map(Some).context("The iPhone doesn’t say who it is")
}

/// Where the phone lets in those whom it knows. It stays open as long as they are there.
pub struct Door(RemotePairingClient<Witness<RpPairingSocket<TcpStream>>>);

/// The way in, and the port with the list of what there is. None if the phone isn't in this
/// network, or if they never met.
pub async fn reach() -> Result<Option<(AdapterHandle, u16, Door)>> {
    let Some(mut keys) = phone::wanted().and_then(|id| Keys::load(&id)) else {
        return Ok(None);
    };
    let Some(place) = keys.find().context(SILENT)? else {
        return Ok(None);
    };
    let way = timeout(ANSWER, async {
        let mut door = Door::open(place, &mut keys).await?;
        let (tunnel, port) = door.tunnel(place).await?;
        anyhow::Ok((tunnel, port, door))
    });
    way.await.map_err(|_| anyhow!(SILENT))?.map(Some)
}

impl Door {
    async fn open(place: SocketAddr, keys: &mut Keys) -> Result<Self> {
        let said = Said::default();
        let socket = RpPairingSocket::new(stream(place).await.context(SILENT)?);
        let client = RemotePairingClient::new(Witness(socket, said.clone()), &here());
        let mut door = Self(client);
        prove(&mut door.0, &said, keys).await?;
        Ok(door)
    }

    async fn tunnel(&mut self, place: SocketAddr) -> Result<(AdapterHandle, u16)> {
        let port = self.0.create_tcp_listener().await.context(SILENT)?;
        let stream = stream(SocketAddr::new(place.ip(), port)).await;
        let stream = stream.context(SILENT)?;
        let tunnel = connect_tls_psk_tunnel_native(stream, self.0.encryption_key()).await;
        let tunnel = tunnel.context(SILENT)?;
        let about = tunnel.info.clone();
        let (here, there) = (about.client_address.parse()?, about.server_address.parse()?);
        let mut adapter = Adapter::new(Box::new(tunnel.into_inner()), here, there);
        // As on the cable.
        adapter.set_mss(usize::from(about.mtu).min(8192) - 60);
        Ok((adapter.to_async_handle(), about.server_rsd_port))
    }
}

/// Both show each other that they still have the same keys.
async fn prove<S: RpPairingSocketProvider + Send>(
    client: &mut RemotePairingClient<Witness<S>>,
    said: &Said,
    keys: &mut Keys,
) -> Result<()> {
    client.attempt_pair_verify().await.context(SILENT)?;
    let done = client.validate_pairing(&mut keys.ours).await;
    let said = said.lock().unwrap();
    ensure!(
        !said.last().is_some_and(|last| last.contains_key(&ERROR)),
        "The iPhone has forgotten this computer. Connect it with its cable once."
    );
    done.context(SILENT)?;
    // Anybody in the network can repeat how it calls itself.
    ensure!(
        keys.phone.is_it(&said, client.encryption_key()),
        "Something else in this network poses as the iPhone"
    );
    Ok(())
}

async fn stream(to: SocketAddr) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(to).await?;
    // What a finger does is small, and shouldn't wait for more.
    stream.set_nodelay(true)?;
    // Otherwise the last picture stays for a quarter of an hour when somebody leaves with it.
    SockRef::from(&stream).set_tcp_user_timeout(Some(GONE))?;
    Ok(stream)
}

/// The fields of a message, by their numbers.
type Fields = HashMap<u8, Vec<u8>>;
const NAME: u8 = 1;
const KEY: u8 = 3;
const SEALED: u8 = 5;
const ERROR: u8 = 7;
const SIGNATURE: u8 = 10;

fn fields(mut data: &[u8]) -> Option<Fields> {
    let mut fields = Fields::new();
    while let [kind, length, rest @ ..] = data {
        let (part, rest) = rest.split_at_checked(usize::from(*length))?;
        // A long one comes in several parts.
        fields.entry(*kind).or_default().extend(part);
        data = rest;
    }
    Some(fields)
}

/// What both sides said while they met, from the first to the last.
type Said = Arc<Mutex<Vec<Fields>>>;

/// Listens to that. The library doesn't keep who the phone is, and never asks later whether
/// it still is the same.
#[derive(Debug)]
struct Witness<S>(S, Said);
impl<S: RpPairingSocketProvider> Witness<S> {
    fn note(&self, message: &Value) {
        self.1.lock().unwrap().extend(heard::<S>(message));
    }
}

/// None if it is about something else.
fn heard<S: RpPairingSocketProvider>(message: &Value) -> Option<Fields> {
    let mut inner = message;
    for part in ["event", "_0", "pairingData", "_0", "data"] {
        inner = inner.as_dictionary()?.get(part)?;
    }
    fields(&S::deserialize_bytes(inner.clone())?)
}

type Later<'a, T> = Pin<Box<dyn Future<Output = Result<T, IdeviceError>> + Send + 'a>>;
impl<S: RpPairingSocketProvider + Send> RpPairingSocketProvider for Witness<S> {
    fn send_plain(&mut self, value: impl Serialize, seq: usize) -> Later<'_, ()> {
        match plist::to_value(&value) {
            Ok(value) => {
                self.note(&value);
                self.0.send_plain(value, seq)
            }
            Err(e) => Box::pin(async { Err(e.into()) }),
        }
    }
    fn send_encrypted(&mut self, sealed: Vec<u8>, seq: usize) -> Later<'_, ()> {
        self.0.send_encrypted(sealed, seq)
    }
    fn recv_plain<'a>(&'a mut self) -> Later<'a, Value> {
        Box::pin(async {
            let value = self.0.recv_plain().await?;
            self.note(&value);
            Ok(value)
        })
    }
    fn serialize_bytes(bytes: &[u8]) -> Value {
        S::serialize_bytes(bytes)
    }
    fn deserialize_bytes(value: Value) -> Option<Vec<u8>> {
        S::deserialize_bytes(value)
    }
}

/// What seals the message with this number between the two who share this secret.
fn seal(secret: &[u8], step: &str, number: &[u8; 8]) -> Option<(aead::LessSafeKey, aead::Nonce)> {
    let [salt, info] = ["Salt", "Info"].map(|end| format!("{step}-Encrypt-{end}"));
    let secret = hkdf::Salt::new(hkdf::HKDF_SHA512, salt.as_bytes()).extract(secret);
    let info = [info.as_bytes()];
    let key = secret.expand(&info, &aead::CHACHA20_POLY1305).ok()?;
    let mut nonce = [0; aead::NONCE_LEN];
    nonce[4..].copy_from_slice(number);
    let nonce = aead::Nonce::assume_unique_for_key(nonce);
    Some((aead::LessSafeKey::new(key.into()), nonce))
}

fn unseal(message: &Fields, secret: &[u8], step: &str, number: &[u8; 8]) -> Option<Fields> {
    let (key, nonce) = seal(secret, step, number)?;
    let mut sealed = message.get(&SEALED)?.clone();
    fields(
        key.open_in_place(nonce, aead::Aad::empty(), &mut sealed)
            .ok()?,
    )
}

impl Identity {
    /// The last thing that the phone says when it gets new keys is who it is.
    fn told(said: &[Fields], secret: &[u8]) -> Option<Self> {
        let mut phone = unseal(said.last()?, secret, "Pair-Setup", b"PS-Msg06")?;
        let (name, key) = (phone.remove(&NAME)?, phone.remove(&KEY)?);
        Some(Self { name, key })
    }

    /// Both start with one half of a new secret each. Only the phone can sign those two.
    fn is_it(&self, said: &[Fields], secret: &[u8]) -> bool {
        let signed = || {
            let [ours, theirs, ..] = said else {
                return None;
            };
            let proof = unseal(theirs, secret, "Pair-Verify", b"PV-Msg02")?;
            let halves = [theirs.get(&KEY)?, &self.name, ours.get(&KEY)?].map(Vec::as_slice);
            let key = signature::UnparsedPublicKey::new(&signature::ED25519, &self.key);
            key.verify(&halves.concat(), proof.get(&SIGNATURE)?).ok()
        };
        signed().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use idevice_srp::{client::SrpClient, groups::G_3072, server::SrpServer};
    use ring::{
        agreement,
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };
    use serde_json::json;
    use sha2::Sha512;
    use tokio::net::UnixStream;

    const SALT: u8 = 2;
    const PROOF: u8 = 4;
    const STATE: u8 = 6;
    const ABOUT: u8 = 17;

    /// Plays the phone, or whoever answers instead.
    struct Other {
        name: &'static str,
        key: Ed25519KeyPair,
        knows: bool,
        signs: bool,
    }
    fn phone(name: &'static str, seed: u8) -> Other {
        Other {
            name,
            key: Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap(),
            knows: true,
            signs: true,
        }
    }

    struct Socket(RpPairingSocket<UnixStream>);
    impl Socket {
        async fn hear(&mut self) -> Result<Fields> {
            let message = self.0.recv_plain().await?;
            heard::<RpPairingSocket<UnixStream>>(&message).context("about something else")
        }

        async fn say(&mut self, fields: &[(u8, &[u8])]) -> Result<()> {
            let data = RpPairingSocket::<UnixStream>::serialize_bytes(&message(fields));
            let event = json!({ "event": { "_0": { "pairingData": { "_0": { "data": data } } } } });
            Ok(self.0.send_plain(event, 0).await?)
        }
    }
    fn message(fields: &[(u8, &[u8])]) -> Vec<u8> {
        let part = |(kind, part): &(u8, &[u8])| [&[*kind, part.len() as u8], *part].concat();
        fields.iter().flat_map(part).collect()
    }
    fn sealed(fields: &[(u8, &[u8])], secret: &[u8], step: &str, number: &[u8; 8]) -> Vec<u8> {
        let mut sealed = message(fields);
        let (key, nonce) = seal(secret, step, number).unwrap();
        key.seal_in_place_append_tag(nonce, aead::Aad::empty(), &mut sealed)
            .unwrap();
        sealed
    }

    impl Other {
        fn identity(&self) -> Identity {
            Identity {
                name: self.name.into(),
                key: self.key.public_key().as_ref().into(),
            }
        }

        /// Returns what the computer says about itself.
        async fn answer(&self, socket: &mut Socket) -> Result<Fields> {
            socket.0.recv_plain().await?;
            let hello = json!({ "response": { "_1": { "handshake": { "_0": {} } } } });
            socket.0.send_plain(hello, 0).await?;

            let theirs = socket.hear().await?.remove(&KEY).unwrap();
            let random = SystemRandom::new();
            let half = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &random);
            let half = half.unwrap();
            let ours = half.compute_public_key().unwrap();
            let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, &theirs);
            let shared = agreement::agree_ephemeral(half, &peer, <[u8]>::to_vec).unwrap();

            let name = self.name.as_bytes();
            let signature = self.key.sign(&[ours.as_ref(), name, &theirs].concat());
            let proof = [(NAME, name), (SIGNATURE, signature.as_ref())];
            let proof = sealed(&proof, &shared, "Pair-Verify", b"PV-Msg02");
            let mut answer = vec![(KEY, ours.as_ref())];
            answer.extend(self.signs.then_some((SEALED, &proof[..])));
            socket.say(&answer).await?;

            let computer = socket.hear().await?;
            let end = if self.knows { STATE } else { ERROR };
            socket.say(&[(end, &[4])]).await?;
            let computer = unseal(&computer, &shared, "Pair-Verify", b"PV-Msg03");
            computer.context("sealed in another way")
        }

        /// Takes new keys, and returns what the computer says about itself.
        async fn learn(&self, socket: &mut Socket) -> Result<Fields> {
            // It has heard that the phone doesn't know it.
            socket.0.recv_plain().await?;
            socket.hear().await?;
            let (user, salt, own) = (b"Pair-Setup", [5; 16], [9; 32]);
            let known = SrpClient::<Sha512>::new(&G_3072).compute_verifier(user, b"000000", &salt);
            let srp = SrpServer::<Sha512>::new(&G_3072);
            let half = srp.compute_public_ephemeral(&own, &known);
            let (start, rest) = half.split_at(255);
            let answer = [(SALT, &salt[..]), (KEY, start), (KEY, rest)];
            socket.say(&answer).await?;
            let theirs = socket.hear().await?.remove(&KEY).unwrap();
            let srp = srp.process_reply(&own, &known, &theirs, user, &salt);
            let srp = srp.unwrap();
            socket.say(&[(PROOF, srp.proof())]).await?;

            let computer = socket.hear().await?;
            let text = |text: &str| [&[0x40 + text.len() as u8], text.as_bytes()].concat();
            let mut about = [&[0xe5][..], &text("altIRK"), &[0x80], &[7; 16]].concat();
            for name in ["accountID", "model", "name", "remotepairing_udid"] {
                about.extend([text(name), text("?")].concat());
            }
            let Identity { name, key } = self.identity();
            let told = [(NAME, &name[..]), (KEY, &key), (ABOUT, &about)];
            let told = sealed(&told, srp.key(), "Pair-Setup", b"PS-Msg06");
            socket.say(&[(SEALED, &told)]).await?;
            let computer = unseal(&computer, srp.key(), "Pair-Setup", b"PS-Msg05");
            computer.context("sealed in another way")
        }
    }

    fn connected() -> Result<(RpPairingSocket<UnixStream>, Socket)> {
        let (here, there) = UnixStream::pair()?;
        Ok((
            RpPairingSocket::new(here),
            Socket(RpPairingSocket::new_device(there)),
        ))
    }

    #[tokio::test]
    async fn a_phone_on_the_cable_says_who_it_is() -> Result<()> {
        let mut phone = phone("a phone", 1);
        let mut ours = RpPairingFile::generate("a computer");
        phone.knows = false;
        let (here, mut there) = connected()?;
        let both = async {
            tokio::try_join!(introduce(here, &mut ours), async {
                phone.answer(&mut there).await?;
                phone.learn(&mut there).await
            })
        };
        let (told, computer) = timeout(ANSWER, both).await??;
        assert_eq!(told, Some(phone.identity()));
        assert_eq!(computer[&NAME], ours.identifier.as_bytes());
        assert_eq!(computer[&KEY], ours.e_public_key.as_bytes());

        let saved = Keys {
            ours,
            phone: phone.identity(),
        };
        let saved = saved.bytes()?;
        let mut keys = Keys::read(&saved).unwrap();
        assert_eq!(keys.bytes()?, saved);
        assert_eq!(keys.ours.alt_irk(), Some(&[7; 16][..]));
        assert!(Keys::read(&saved[..saved.len() / 2]).is_none());

        phone.knows = true;
        let (here, mut there) = connected()?;
        let both =
            async { tokio::try_join!(introduce(here, &mut keys.ours), phone.answer(&mut there)) };
        assert_eq!(timeout(ANSWER, both).await??.0, None);
        assert_eq!(keys.bytes()?, saved);
        Ok(())
    }

    /// How it goes in the network if this one answers.
    async fn meet_again(other: Other) -> Result<()> {
        let (here, mut there) = connected()?;
        let ours = RpPairingFile::generate("a computer");
        let name = ours.identifier.clone();
        let phone = phone("a phone", 1).identity();
        let mut keys = Keys { ours, phone };
        let said = Said::default();
        let mut client = RemotePairingClient::new(Witness(here, said.clone()), "a computer");
        let answer = timeout(ANSWER, other.answer(&mut there));
        let (done, computer) = tokio::join!(prove(&mut client, &said, &mut keys), answer);
        assert_eq!(computer??[&NAME], name.as_bytes());
        done
    }

    #[tokio::test]
    async fn nobody_else_gets_what_somebody_types() -> Result<()> {
        meet_again(phone("a phone", 1)).await?;
        let silent = Other {
            signs: false,
            ..phone("a phone", 1)
        };
        for other in [phone("a phone", 2), phone("another", 1), silent] {
            let refused = meet_again(other).await.unwrap_err().to_string();
            assert!(refused.contains("poses as the iPhone"), "{refused}");
        }
        let forgetful = Other {
            knows: false,
            ..phone("a phone", 1)
        };
        let refused = meet_again(forgetful).await.unwrap_err().to_string();
        assert!(refused.contains("forgotten this computer"), "{refused}");
        Ok(())
    }
}
