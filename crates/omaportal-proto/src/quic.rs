// Optional SSH-bootstrapped QUIC transport for PORTAL2 sessions.
//
// SSH authenticates the peer, launches the host's worker and exchanges an
// ephemeral UDP port, the SHA-256 fingerprint of an in-memory TLS 1.3
// certificate and a secret. With the fingerprint the viewer knows the host, and
// with the secret the host knows the viewer. Anybody on the network can reach
// that port, so without it nobody gets any further.
//
// The host's firewall may only let answers in. So the viewer opens its own port
// first and names it in the question, and the host sends something there before it
// says where it listens. For the firewall, the viewer then answers that.
//
// The firewall of a Mac is about programs instead. If a host reaches the viewer there
// first, it asks the user about that, and what the viewer sends meanwhile gets lost.
// So a viewer on a Mac names no port yet. It sends something itself, says from which
// port over SSH, and only then the host does its part.
//
// Behind a NAT, the host has another address for the viewer than for itself. So the
// viewer also tries the one that ssh went to.
//
// Audio uses unreliable QUIC datagrams; video, control/input, ACKs and bulk
// clipboard transfers use separate prioritized QUIC streams. Streams can
// overtake each other, which nobody has to expect who reads the other end, so
// whatever depends on an order says so. If UDP cannot connect, the session
// falls back transparently to the already-open SSH pipe.
use crate::{
    local::{self, AsyncStream, OwnedWriteHalf, Stream},
    protocol::wire::{ABLE, AUDIO, CHUNK, HEADER, Header, VIDEO, takes_turns},
};
use anyhow::{Context, Result, anyhow, ensure};
use quinn::{
    ClientConfig, Endpoint, EndpointConfig, ServerConfig, TokioRuntime, TransportConfig,
    congestion::CubicConfig,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader as AsyncBufReader},
    sync::{Mutex as AsyncMutex, watch},
    task::JoinHandle,
};

const MAX_CONTROL_FRAME: usize = 64 * 1024;
/// A viewer that gives up says so. Until then it may still be on its way.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(800);
/// How many may try to get in at the same time.
const GUESTS: usize = 8;
/// What the viewer says first, before its secret.
const HELLO: u8 = b'Q';
type Secret = [u8; 32];

// Stream kinds sent as a 1-byte header on host -> viewer uni-streams.
const UNI_VIDEO: u8 = b'V';
const UNI_BULK: u8 = b'B';

// Frame tags of the host, on the high-priority control bi-stream.
const TAG_LINE: u8 = b'H';
const TAG_CHUNK: u8 = b'C';

// Frame tags of the viewer. Commands use the control bi-stream, and the chunks
// of a transfer a low-priority uni-stream. Both begin with a number: how many
// frames of the other stream come before this one.
const TAG_CMD: u8 = b'A';
const TAG_XFER_CHUNK: u8 = b'X';
/// ACKs and pings, on another uni-stream, so that nothing holds them up.
const TAG_PULSE: u8 = b'P';

#[allow(deprecated)]
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(2 * bytes.len());
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn build_runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

fn handshake_outcome(line: &[u8]) -> Option<bool> {
    if line.starts_with(b"PORTAL2 ") {
        Some(true)
    } else if line.starts_with(b"FAIL2 ") || line == b"CHOOSE\n" {
        Some(false)
    } else {
        None
    }
}

async fn write_unix(w: &AsyncMutex<OwnedWriteHalf>, data: &[u8]) -> bool {
    w.lock().await.write_all(data).await.is_ok()
}

/// How many frames of the viewer the worker has got.
#[derive(Default)]
struct Passed {
    commands: watch::Sender<u64>,
    chunks: watch::Sender<u64>,
}

/// Hands on what comes on one of the viewer's streams. A large paste doesn't
/// delay a click, but it is complete when the command comes that uses it, and
/// whatever was typed after that command stays behind it.
async fn forward_viewer(
    mut recv: quinn::RecvStream,
    unix_write: Arc<AsyncMutex<OwnedWriteHalf>>,
    passed: Arc<Passed>,
) {
    while let Ok(Some((tag, payload))) = read_frame(&mut recv).await {
        let (these, others) = match tag {
            TAG_CMD => (&passed.commands, &passed.chunks),
            TAG_XFER_CHUNK => (&passed.chunks, &passed.commands),
            TAG_PULSE if write_unix(&unix_write, &payload).await => continue,
            _ => break,
        };
        let Some((before, payload)) = payload.split_first_chunk() else {
            break;
        };
        let before = u64::from_be_bytes(*before);
        let turn = others.subscribe().wait_for(|n| *n >= before).await.is_ok();
        if !turn || !write_unix(&unix_write, payload).await {
            break;
        }
        these.send_modify(|n| *n += 1);
    }
}

/// Whatever one side says before it closes the connection has arrived by then,
/// but the other one may still have to pass it on.
async fn last_words(conn: &quinn::Connection, passing_on: JoinHandle<()>) {
    let task = passing_on.abort_handle();
    if conn.close_reason().is_some() {
        let _ = tokio::time::timeout(Duration::from_secs(1), passing_on).await;
    }
    task.abort();
}

/// How much may be on its way at once.
const RECEIVE_WINDOW: u32 = 16 * 1024 * 1024;

fn make_transport() -> Result<TransportConfig> {
    let mut transport = TransportConfig::default();
    transport.datagram_receive_buffer_size(Some(512 * 1024));
    transport.datagram_send_buffer_size(512 * 1024);
    transport.max_idle_timeout(Some(Duration::from_secs(15).try_into()?));
    transport.keep_alive_interval(Some(Duration::from_secs(2)));
    transport.receive_window(RECEIVE_WINDOW.into());
    transport.stream_receive_window((4 * 1024 * 1024u32).into());
    transport.send_window(16 * 1024 * 1024);
    transport.congestion_controller_factory(Arc::new(CubicConfig::default()));
    Ok(transport)
}

/// Until somebody has shown the secret, a hello is all they can send.
fn make_reserved_transport() -> Result<TransportConfig> {
    let mut transport = make_transport()?;
    transport.max_concurrent_bidi_streams(1u32.into());
    transport.max_concurrent_uni_streams(0u32.into());
    transport.receive_window(1024u32.into());
    // Viewers never send any. Without a buffer, the Mac couldn't either.
    transport.datagram_receive_buffer_size(Some(0));
    Ok(transport)
}

#[derive(Debug)]
struct PinnedCertVerifier {
    expected_sha256: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if sha256_hex(end_entity.as_ref()) == self.expected_sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::Other(rustls::OtherError(Arc::new(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "QUIC certificate fingerprint mismatch",
                )))),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

async fn write_frame(w: &mut quinn::SendStream, tag: u8, payload: &[u8]) -> Result<()> {
    let mut header = [0u8; 5];
    header[0] = tag;
    header[1..5].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    w.write_all(&header).await?;
    w.write_all(payload).await?;
    Ok(())
}

async fn read_frame(r: &mut quinn::RecvStream) -> Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 5];
    match r.read_exact(&mut header).await {
        Ok(()) => {}
        Err(quinn::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let tag = header[0];
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    ensure!(len <= MAX_CONTROL_FRAME, "QUIC frame too large");
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(Some((tag, buf)))
}

async fn read_portal_chunk<R: tokio::io::AsyncRead + Unpin>(
    r: &mut R,
) -> Result<Option<(Header, Vec<u8>)>> {
    let mut raw = [0u8; HEADER];
    match r.read_exact(&mut raw).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let h = Header::from_bytes(&raw);
    ensure!(
        h.len <= CHUNK && h.offset + h.len <= h.total,
        "Invalid PORTAL2 chunk"
    );
    let mut buf = vec![0u8; HEADER + h.len];
    buf[..HEADER].copy_from_slice(&raw);
    if h.len > 0 {
        r.read_exact(&mut buf[HEADER..]).await?;
    }
    Ok(Some((h, buf)))
}

/// The addresses of this computer and the viewer's, as far as SSH is concerned.
fn ssh_ends(connection: &str) -> Option<(IpAddr, IpAddr)> {
    let words: Vec<_> = connection.split_ascii_whitespace().collect();
    let [viewer, _, here, _] = words[..] else {
        return None;
    };
    let (here, viewer): (IpAddr, _) = (here.parse().ok()?, viewer.parse().ok()?);
    (!here.is_unspecified()).then_some((here, viewer))
}

fn unhex(text: &str) -> Option<Secret> {
    let digits = |b: &u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 64 || !text.as_bytes().iter().all(digits) {
        return None;
    }
    let mut bytes = Secret::default();
    for (byte, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

/// Where the Mac listens, its certificate's fingerprint and what lets us in.
fn parse_bootstrap(line: &str) -> Option<(SocketAddr, String, Secret)> {
    let rest = line.strip_prefix("QUIC2 ")?.trim_end_matches(['\r', '\n']);
    let mut parts = rest.split(' ');
    let ip: IpAddr = parts.next()?.parse().ok()?;
    let port: u16 = parts.next()?.parse().ok()?;
    let fingerprint = parts.next()?;
    unhex(fingerprint)?;
    let secret = unhex(parts.next()?)?;
    if parts.next().is_some() || port == 0 || ip.is_unspecified() {
        return None;
    }
    Some((SocketAddr::new(ip, port), fingerprint.to_owned(), secret))
}

pub enum ServeOutcome {
    Done,
    Fallback(Stream),
}

/// Only the viewer that came over SSH knows the secret. Others can be faster,
/// but they neither get anything nor keep that viewer out.
async fn admit(endpoint: &Endpoint, secret: Secret) -> Option<Viewer> {
    let mut guests = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            incoming = endpoint.accept(), if guests.len() < GUESTS => {
                guests.spawn(identify(incoming?, secret));
            }
            Some(guest) = guests.join_next() => {
                if let Ok(Ok(viewer)) = guest {
                    // All others go when their tasks do. Nobody else can come.
                    endpoint.set_server_config(None);
                    return Some(viewer);
                }
            }
        }
    }
}

type Viewer = (quinn::Connection, quinn::SendStream, quinn::RecvStream);

async fn identify(incoming: quinn::Incoming, secret: Secret) -> Result<Viewer> {
    let conn = incoming.await?;
    let (send, mut recv) = conn.accept_bi().await?;
    let mut hello = [0; 1 + size_of::<Secret>()];
    recv.read_exact(&mut hello).await?;
    let differs = hello[1..]
        .iter()
        .zip(&secret)
        .fold(hello[0] ^ HELLO, |all, (a, b)| all | (a ^ b));
    if differs != 0 {
        conn.close(1u32.into(), b"unknown viewer");
        return Err(anyhow!("Unknown viewer"));
    }
    conn.set_max_concurrent_uni_streams(16u32.into());
    conn.set_receive_window(RECEIVE_WINDOW.into());
    Ok((conn, send, recv))
}

/// Host side: bootstrap an ephemeral QUIC server over SSH stdout, then
/// bridge the already-open worker's `Stream` across QUIC streams and
/// unreliable datagrams. Returns `Fallback(socket)` if the client falls back
/// to SSH or fails to connect over UDP within `HANDSHAKE_TIMEOUT`. The port is
/// the one that the viewer comes from, or 0 if it says so later.
pub fn serve(socket: Stream, port: u16) -> Result<ServeOutcome> {
    let connection = std::env::var("SSH_CONNECTION").unwrap_or_default();
    let Some((bind_ip, viewer)) = ssh_ends(&connection) else {
        let mut out = io::stdout().lock();
        writeln!(out, "QUIC_UNAVAILABLE")?;
        out.flush()?;
        return Ok(ServeOutcome::Fallback(socket));
    };
    serve_with_io(
        socket,
        bind_ip,
        SocketAddr::new(viewer, port),
        io::stdin(),
        io::stdout(),
        HANDSHAKE_TIMEOUT,
    )
}

fn serve_with_io<R, W>(
    socket: Stream,
    advertised_ip: IpAddr,
    viewer: SocketAddr,
    mut ctrl_in: R,
    mut ctrl_out: W,
    timeout: Duration,
) -> Result<ServeOutcome>
where
    R: Read + Send + 'static,
    W: Write,
{
    let certified = rcgen::generate_simple_self_signed(vec!["omaportal.local".into()])?;
    let cert_der: CertificateDer<'static> = certified.cert.der().clone();
    let fingerprint = sha256_hex(cert_der.as_ref());
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
    let tls_server = rustls::ServerConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)?;
    let mut server_config =
        ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls_server)?));
    server_config.transport_config(Arc::new(make_reserved_transport()?));
    server_config.max_incoming(2 * GUESTS);
    // While they wait, too.
    server_config.incoming_buffer_size(16 * 1024);
    let mut secret = Secret::default();
    crypto_provider()
        .secure_random
        .fill(&mut secret)
        .map_err(|_| anyhow!("Could not get random numbers"))?;

    let rt = build_runtime()?;
    // Whatever comes from there is an answer now. Nobody has to get this, and a
    // single byte is no QUIC packet.
    let reach = move |udp: &UdpSocket, port| {
        let _ = udp.send_to(&[0], (viewer.ip(), port));
    };
    // Only on the network that SSH came from.
    let listen = async || {
        let udp = UdpSocket::bind((advertised_ip, 0))?;
        let later = match viewer.port() {
            0 => Some(udp.try_clone()?),
            port => {
                reach(&udp, port);
                None
            }
        };
        let (config, runtime) = (EndpointConfig::default(), Arc::new(TokioRuntime));
        let endpoint = Endpoint::new(config, Some(server_config), udp, runtime)?;
        io::Result::Ok((endpoint, later))
    };
    let Ok((endpoint, mut later)) = rt.block_on(listen()) else {
        writeln!(ctrl_out, "QUIC_UNAVAILABLE")?;
        ctrl_out.flush()?;
        return Ok(ServeOutcome::Fallback(socket));
    };
    let port = endpoint.local_addr()?.port();

    writeln!(
        ctrl_out,
        "QUIC2 {advertised_ip} {port} {fingerprint} {}",
        hex(&secret)
    )?;
    ctrl_out.flush()?;

    // Watch SSH stdin for the viewer's port, FALLBACK or early disconnect.
    let (ssh_tx, mut ssh_rx) = tokio::sync::mpsc::unbounded_channel::<bool>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(&mut ctrl_in);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = ssh_tx.send(false);
                    return;
                }
                Ok(_) => {
                    let line = line.trim_end_matches(['\r', '\n']);
                    if line == "FALLBACK" {
                        let _ = ssh_tx.send(true);
                        return;
                    }
                    let port = line.strip_prefix("PORT ").and_then(|port| port.parse().ok());
                    if let (Some(port), Some(udp)) = (port, later.take()) {
                        reach(&udp, port);
                    }
                }
            }
        }
    });

    let viewer = rt.block_on(async {
        tokio::select! {
            viewer = tokio::time::timeout(timeout, admit(&endpoint, secret)) => viewer.ok().flatten(),
            _ = ssh_rx.recv() => None,
        }
    });

    let Some((conn, mut ctrl_send, ctrl_recv)) = viewer else {
        drop(endpoint);
        return Ok(ServeOutcome::Fallback(socket));
    };

    socket.set_nonblocking(true)?;
    let result = rt.block_on(async move {
        let unix = AsyncStream::from_std(socket)?;
        let (unix_read, unix_write) = unix.into_split();
        let unix_write = Arc::new(AsyncMutex::new(unix_write));

        let _ = ctrl_send.set_priority(10);

        let mut video_send = conn.open_uni().await?;
        let _ = video_send.set_priority(0);
        video_send.write_all(&[UNI_VIDEO]).await?;

        let mut bulk_send = conn.open_uni().await?;
        let _ = bulk_send.set_priority(-10);
        bulk_send.write_all(&[UNI_BULK]).await?;

        // Reverse high-priority control commands.
        let passed = Arc::new(Passed::default());
        let ctrl_rx_task = tokio::spawn(forward_viewer(
            ctrl_recv,
            unix_write.clone(),
            passed.clone(),
        ));

        // Reverse uni-streams: transfers (X + raw bytes), and A and PING.
        let conn_uni = conn.clone();
        let uw_uni = unix_write.clone();
        let uni_rx_task = tokio::spawn(async move {
            while let Ok(stream) = conn_uni.accept_uni().await {
                tokio::spawn(forward_viewer(stream, uw_uni.clone(), passed.clone()));
            }
        });

        // If the bootstrapping SSH channel closes, tear down the QUIC session.
        let conn_ssh = conn.clone();
        let ssh_watch = tokio::spawn(async move {
            while let Some(fallback) = ssh_rx.recv().await {
                if !fallback {
                    conn_ssh.close(0u32.into(), b"ssh closed");
                    break;
                }
            }
        });

        // Forward pre-stream handshake lines, then PORTAL2 binary chunks.
        let mut reader = AsyncBufReader::new(unix_read);
        let mut started = false;
        loop {
            let mut line = String::new();
            let n = tokio::select! {
                res = reader.read_line(&mut line) => res.unwrap_or(0),
                _ = conn.closed() => 0,
            };
            if n == 0 || write_frame(&mut ctrl_send, TAG_LINE, line.as_bytes()).await.is_err() {
                break;
            }
            if let Some(ok) = handshake_outcome(line.as_bytes()) {
                started = ok;
                break;
            }
        }

        if started {
            loop {
                let chunk_opt = tokio::select! {
                    res = read_portal_chunk(&mut reader) => res.ok().flatten(),
                    _ = conn.closed() => None,
                };
                let Some((h, chunk)) = chunk_opt else {
                    break;
                };
                let ok = match h.kind {
                    VIDEO => video_send.write_all(&chunk).await.is_ok(),
                    kind if takes_turns(kind, &chunk[HEADER..]) => {
                        bulk_send.write_all(&chunk).await.is_ok()
                    }
                    // One that doesn't fit is lost like others on their way.
                    AUDIO => matches!(
                        conn.send_datagram(chunk.into()),
                        Ok(()) | Err(quinn::SendDatagramError::TooLarge)
                    ),
                    _ => write_frame(&mut ctrl_send, TAG_CHUNK, &chunk).await.is_ok(),
                };
                if !ok {
                    break;
                }
            }
        }

        let _ = video_send.finish();
        let _ = bulk_send.finish();
        let _ = ctrl_send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(1), ctrl_send.stopped()).await;
        last_words(&conn, ctrl_rx_task).await;
        uni_rx_task.abort();
        ssh_watch.abort();
        // The worker ends when its input does.
        let _ = unix_write.lock().await.shutdown().await;
        conn.close(0u32.into(), b"done");
        let _ = tokio::time::timeout(Duration::from_millis(50), endpoint.wait_idle()).await;
        Ok::<(), anyhow::Error>(())
    });

    let _ = result;
    Ok(ServeOutcome::Done)
}

pub enum ConnectOutcome {
    /// Connected over QUIC; read/write PORTAL2 on the returned local socketpair.
    Quic(Stream),
    /// QUIC bootstrap failed; continue over SSH on the returned socket.
    Fallback(Stream),
    /// The same, because nothing came back by UDP. A firewall can be the reason.
    Silence(Stream),
    /// Host replied with a non-QUIC line (e.g. `FAIL2 ...` or legacy host error).
    NonQuic(String, Stream),
}

fn read_line_unbuffered(sock: &mut Stream) -> io::Result<String> {
    let mut bytes = Vec::with_capacity(128);
    let mut b = [0u8; 1];
    while bytes.len() < 16384 {
        match sock.read(&mut b)? {
            0 => break,
            _ => {
                bytes.push(b[0]);
                if b[0] == b'\n' {
                    break;
                }
            }
        }
    }
    String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF8"))
}

async fn dial(
    endpoint: &Endpoint,
    addr: SocketAddr,
    fingerprint: String,
) -> Result<quinn::Connection> {
    let provider = crypto_provider();
    let verifier = Arc::new(PinnedCertVerifier {
        expected_sha256: fingerprint,
        provider: provider.clone(),
    });
    let tls_client = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let mut client_config = ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls_client)?));
    client_config.transport_config(Arc::new(make_transport()?));

    endpoint
        .connect_with(client_config, addr, "omaportal.local")?
        .await
        .context("QUIC connect failed")
}

/// The viewer's end, which exists before the host gets the question.
pub struct Caller {
    rt: tokio::runtime::Runtime,
    /// There is none yet if the viewer has to send something first.
    endpoint: Option<Endpoint>,
    known: Option<Receiver<Vec<SocketAddr>>>,
}
impl Caller {
    pub fn new() -> Result<Self> {
        Self::open(cfg!(target_os = "macos"))
    }

    fn open(speaks_first: bool) -> Result<Self> {
        let rt = build_runtime()?;
        let open = async || {
            // This can do IPv4, too. Only SSH knows which one it is going to be.
            let both = Endpoint::client((Ipv6Addr::UNSPECIFIED, 0).into());
            both.or_else(|_| Endpoint::client((Ipv4Addr::UNSPECIFIED, 0).into()))
        };
        let endpoint = match speaks_first {
            true => None,
            false => Some(rt.block_on(open())?),
        };
        Ok(Self {
            rt,
            endpoint,
            known: None,
        })
    }

    /// Takes the addresses that ssh finds the host at, whenever they come.
    pub fn knowing(mut self, places: Receiver<Vec<SocketAddr>>) -> Self {
        self.known = Some(places);
        self
    }

    fn port(&self) -> io::Result<u16> {
        let own = self.endpoint.as_ref().map(Endpoint::local_addr);
        Ok(own.transpose()?.map_or(0, |own| own.port()))
    }

    /// What a question for QUIC begins with.
    pub fn prefix(&self) -> Result<String> {
        Ok(format!("quic {}", self.port()?))
    }
}

/// Opens the viewer's port by sending something, and waits until the host has done so,
/// too. If that gets lost, QUIC may still get through.
fn speak_first(
    host: SocketAddr,
    other: Option<SocketAddr>,
    mut ssh: &Stream,
) -> io::Result<UdpSocket> {
    let any: IpAddr = match host {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let udp = UdpSocket::bind((any, 0))?;
    let sent = udp.send_to(&[0], host);
    match other {
        Some(other) => udp.send_to(&[0], other).or(sent),
        None => sent,
    }?;
    ssh.write_all(format!("PORT {}\n", udp.local_addr()?.port()).as_bytes())?;
    udp.set_read_timeout(Some(CONNECT_TIMEOUT / 2))?;
    let _ = udp.recv_from(&mut [0]);
    udp.set_read_timeout(None)?;
    Ok(udp)
}

/// The first one that gets through. If none does, the reason is that of `a`.
async fn either<T>(
    a: impl Future<Output = Result<T>>,
    b: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(a, b);
    tokio::select! {
        done = &mut a => match done {
            Err(e) => b.await.map_err(|_| e),
            done => done,
        },
        done = &mut b => match done {
            Err(_) => a.await,
            done => done,
        },
    }
}

/// Viewer side: read the `QUIC2` bootstrap line from `ssh_sock`, connect
/// directly over QUIC with exact SHA-256 certificate pinning, and return a
/// local `Stream` speaking standard PORTAL2 to `view()`.
pub fn connect(caller: Caller, mut ssh_sock: Stream) -> Result<ConnectOutcome> {
    let prev_timeout = ssh_sock.read_timeout().ok().flatten();
    let _ = ssh_sock.set_read_timeout(Some(Duration::from_secs(10)));
    let line = read_line_unbuffered(&mut ssh_sock)?;
    let _ = ssh_sock.set_read_timeout(prev_timeout);

    if line.trim_end_matches(['\r', '\n']) == "QUIC_UNAVAILABLE" {
        return Ok(ConnectOutcome::Fallback(ssh_sock));
    }
    let Some((addr, fingerprint, secret)) = parse_bootstrap(&line) else {
        return Ok(ConnectOutcome::NonQuic(line, ssh_sock));
    };

    let Caller {
        rt,
        endpoint,
        known,
    } = caller;
    // ssh has been there meanwhile, so this is only late if something is wrong.
    let known = known.and_then(|known| known.recv_timeout(Duration::from_millis(100)).ok());
    let mut places = known.into_iter().flatten();
    let mut other = places
        .find(|place| place.is_ipv4() == addr.is_ipv4())
        .filter(|place| place.ip() != addr.ip());
    if let Some(other) = &mut other {
        other.set_port(addr.port());
    }
    let dialled = async {
        let endpoint = match endpoint {
            Some(endpoint) => endpoint,
            None => {
                let udp = speak_first(addr, other, &ssh_sock)?;
                let (config, runtime) = (EndpointConfig::default(), Arc::new(TokioRuntime));
                Endpoint::new(config, None, udp, runtime)?
            }
        };
        let there = dial(&endpoint, addr, fingerprint.clone());
        let instead = async { dial(&endpoint, other.context("None")?, fingerprint).await };
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, either(there, instead));
        anyhow::Ok(conn.await.map(|conn| conn.map(|conn| (endpoint, conn))))
    };
    let (endpoint, conn) = match rt.block_on(dialled).unwrap_or_else(|e| Ok(Err(e))) {
        Ok(Ok(both)) => both,
        problem => {
            let _ = ssh_sock.write_all(b"FALLBACK\n");
            let _ = ssh_sock.flush();
            return Ok(if let Ok(Err(e)) = problem {
                eprintln!("QUIC unavailable ({e}), falling back to SSH");
                ConnectOutcome::Fallback(ssh_sock)
            } else {
                eprintln!("Nothing came back by UDP, falling back to SSH");
                ConnectOutcome::Silence(ssh_sock)
            });
        }
    };

    let (viewer_sock, bridge_sock) = local::pair()?;
    bridge_sock.set_nonblocking(true)?;

    std::thread::Builder::new()
        .name("quic-client".into())
        .spawn(move || {
            rt.spawn(watch_ssh(ssh_sock, conn.clone()));
            rt.block_on(async {
                let _ = run_client_bridge(&conn, secret, bridge_sock).await;
                conn.close(0u32.into(), b"viewer closed");
                // If ssh is gone already, only this tells the Mac.
                let _ = tokio::time::timeout(Duration::from_millis(50), endpoint.wait_idle()).await;
            });
        })?;

    Ok(ConnectOutcome::Quic(viewer_sock))
}

/// Keeps ssh, which ends with this. The Mac closes the session along with ssh, so
/// if that comes first, either the Mac's side died, or only ssh lost its network.
async fn watch_ssh(ssh: Stream, conn: quinn::Connection) -> Result<()> {
    ssh.set_nonblocking(true)?;
    let mut ssh = AsyncStream::from_std(ssh)?;
    while matches!(ssh.read(&mut [0; 64]).await, Ok(1..)) {}
    let answer = async {
        let mut nothing = conn.open_uni().await?;
        nothing.finish()?;
        nothing.stopped().await?;
        anyhow::Ok(())
    };
    let answer = tokio::time::timeout(CONNECT_TIMEOUT, answer).await;
    if !matches!(answer, Ok(Ok(()))) {
        conn.close(0u32.into(), b"no answer");
    }
    Ok(())
}

async fn run_client_bridge(
    conn: &quinn::Connection,
    secret: Secret,
    bridge_sock: Stream,
) -> Result<()> {
    let unix = AsyncStream::from_std(bridge_sock)?;
    let (unix_read, unix_write) = unix.into_split();
    let unix_write = Arc::new(AsyncMutex::new(unix_write));

    let (mut ctrl_send, mut ctrl_recv) = conn.open_bi().await?;
    let _ = ctrl_send.set_priority(10);
    // QUIC open_bi() is lazy, so nothing comes before this.
    ctrl_send.write_all(&[HELLO]).await?;
    ctrl_send.write_all(&secret).await?;

    // Wait for pre-stream handshake lines on the control stream before starting
    // concurrent video/audio/bulk forwarding so PORTAL2 always arrives first, and
    // then what the Mac can do. A Mac without that would be an old one.
    let mut started = false;
    while let Ok(Some((tag, payload))) = read_frame(&mut ctrl_recv).await {
        unix_write.lock().await.write_all(&payload).await?;
        started = tag == TAG_CHUNK && payload.starts_with(&ABLE);
        if started || (tag == TAG_LINE && handshake_outcome(&payload) == Some(false)) {
            break;
        }
    }

    if !started {
        let _ = unix_write.lock().await.shutdown().await;
        return Ok(());
    }

    // Not any sooner. Whoever refuses may be gone by now, and then this fails.
    let mut xfer_send = conn.open_uni().await?;
    let _ = xfer_send.set_priority(-10);
    let mut pulse_send = conn.open_uni().await?;
    let _ = pulse_send.set_priority(10);

    // Forward ongoing control stream chunks: everything but media and transfers.
    let uw_ctrl = unix_write.clone();
    let ctrl_rx_task = tokio::spawn(async move {
        while let Ok(Some((TAG_CHUNK, chunk))) = read_frame(&mut ctrl_recv).await {
            if !write_unix(&uw_ctrl, &chunk).await {
                break;
            }
        }
    });

    // Forward host -> viewer uni-streams (video and bulk clipboard/drag).
    let conn_uni = conn.clone();
    let uw_uni = unix_write.clone();
    let uni_rx_task = tokio::spawn(async move {
        while let Ok(mut stream) = conn_uni.accept_uni().await {
            let uw = uw_uni.clone();
            tokio::spawn(async move {
                let mut kind_byte = [0u8; 1];
                if stream.read_exact(&mut kind_byte).await.is_err()
                    || !matches!(kind_byte[0], UNI_VIDEO | UNI_BULK)
                {
                    return;
                }
                while let Ok(Some((_h, chunk))) = read_portal_chunk(&mut stream).await {
                    if !write_unix(&uw, &chunk).await {
                        break;
                    }
                }
            });
        }
    });

    // Forward unreliable QUIC datagrams (AUD2 audio). Rewrite their IDs
    // monotonically when datagrams are lost so the viewer's strict audio
    // sequence check accepts natural UDP drops cleanly.
    let conn_dg = conn.clone();
    let uw_dg = unix_write.clone();
    let dg_rx_task = tokio::spawn(async move {
        let mut last_seen_audio: u64 = 0;
        let mut delivered_audio: u64 = 0;
        while let Ok(dg) = conn_dg.read_datagram().await {
            let Ok(raw): std::result::Result<&[u8; HEADER], _> =
                dg.get(..HEADER).unwrap_or(&[]).try_into()
            else {
                continue;
            };
            let h = Header::from_bytes(raw);
            if dg.len() != HEADER + h.len || h.kind != AUDIO || h.id <= last_seen_audio {
                continue; // drop late/reordered audio datagram
            }
            last_seen_audio = h.id;
            delivered_audio += 1;
            let mut chunk = dg.to_vec();
            chunk[8..16].copy_from_slice(&delivered_audio.to_be_bytes());
            if !write_unix(&uw_dg, &chunk).await {
                break;
            }
        }
    });

    // Read viewer -> host commands from the local stream and route:
    // - X <id> <total> <offset> <len>\n + <len> bytes -> low-priority transfer stream
    // - A, PING -> a stream of their own
    // - anything else -> high-priority control stream
    let mut reader = AsyncBufReader::new(unix_read);
    // What went out so far, and which command was the last to end a transfer.
    let (mut chunks, mut commands, mut ended) = (0u64, 0u64, 0u64);
    loop {
        let mut line = String::new();
        let n = tokio::select! {
            // To close with pictures unread is an error, but no reason to
            // skip the goodbye.
            res = reader.read_line(&mut line) => res.unwrap_or(0),
            _ = conn.closed() => 0,
        };
        if n == 0 {
            break;
        }
        let sent = match line.split(' ').next() {
            Some("X") => {
                let len: usize = line
                    .split_ascii_whitespace()
                    .nth(4)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| anyhow!("Invalid X chunk header"))?;
                ensure!(len <= CHUNK, "Oversized X chunk");
                let mut payload = [&ended.to_be_bytes(), line.as_bytes()].concat();
                let start = payload.len();
                payload.resize(start + len, 0);
                reader.read_exact(&mut payload[start..]).await?;
                chunks += 1;
                write_frame(&mut xfer_send, TAG_XFER_CHUNK, &payload).await
            }
            Some("A" | "PING") => write_frame(&mut pulse_send, TAG_PULSE, line.as_bytes()).await,
            word => {
                commands += 1;
                let mut before = 0;
                // Without I 0 C, the Mac takes no transfers at all.
                let first = line.ends_with(" C\n");
                if first || matches!(word, Some("COMMIT" | "CANCEL" | "GIVE")) {
                    ended = commands;
                    before = chunks;
                }
                let payload = [&before.to_be_bytes(), line.as_bytes()].concat();
                write_frame(&mut ctrl_send, TAG_CMD, &payload).await
            }
        };
        if sent.is_err() {
            break;
        }
    }

    let _ = xfer_send.finish();
    let _ = pulse_send.finish();
    let _ = ctrl_send.finish();
    last_words(conn, ctrl_rx_task).await;
    uni_rx_task.abort();
    dg_rx_task.abort();
    let _ = unix_write.lock().await.shutdown().await;
    // The last command may be the one to close the window on the Mac.
    let _ = tokio::time::timeout(Duration::from_millis(200), ctrl_send.stopped()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::wire::{Assembly, CLIP, CURSOR, DRAG, END, FILES, PONG};
    use anyhow::bail;
    use std::{
        net::Shutdown,
        sync::atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn parse_bootstrap_validation() {
        let fp = "a".repeat(64);
        let secret = std::array::from_fn(|i| 7 * i as u8);
        let line = format!("QUIC2 127.0.0.1 45678 {fp} {}\n", hex(&secret));
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 45678);
        assert_eq!(parse_bootstrap(&line), Some((addr, fp.clone(), secret)));
        for bad in [
            "FAIL2 locked Wake and unlock the Mac\n".into(),
            format!("QUIC1 127.0.0.1 45678 {fp}\n"),
            format!("QUIC2 127.0.0.1 45678 {fp}\n"),
            format!("QUIC2 127.0.0.1 0 {fp} {fp}\n"),
            format!("QUIC2 0.0.0.0 45678 {fp} {fp}\n"),
            format!("QUIC2 127.0.0.1 45678 {fp} {}\n", "A".repeat(64)),
            format!("QUIC2 127.0.0.1 45678 {fp} {fp}a\n"),
            format!("QUIC2 127.0.0.1 45678 aaaa {fp}\n"),
            format!("QUIC2 127.0.0.1 45678 {fp} {fp} {fp}\n"),
        ] {
            assert_eq!(parse_bootstrap(&bad), None, "{bad}");
        }
    }

    /// The worker's end, ssh's end and what the Mac's side comes to.
    type Host = (
        Stream,
        Stream,
        std::thread::JoinHandle<Result<ServeOutcome>>,
    );

    fn host() -> Result<Host> {
        host_for((Ipv4Addr::LOCALHOST, 9).into())
    }

    fn host_for(viewer: SocketAddr) -> Result<Host> {
        let (worker, bridge) = local::pair()?;
        let (ssh_host, ssh_client) = local::pair()?;
        let out = ssh_host.try_clone()?;
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let patience = Duration::from_secs(5);
        let serve = move || serve_with_io(bridge, ip, viewer, ssh_host, out, patience);
        Ok((worker, ssh_client, std::thread::spawn(serve)))
    }

    fn quic(ssh: Stream) -> Result<Stream> {
        match connect(Caller::new()?, ssh)? {
            ConnectOutcome::Quic(viewer) => Ok(viewer),
            _ => bail!("expected QUIC connection"),
        }
    }

    /// Somebody who didn't come over SSH.
    async fn call(addr: SocketAddr, fingerprint: String) -> Result<(Endpoint, quinn::Connection)> {
        let endpoint = Endpoint::client((Ipv4Addr::UNSPECIFIED, 0).into())?;
        let conn = dial(&endpoint, addr, fingerprint).await?;
        Ok((endpoint, conn))
    }

    /// All chunks of a record, as the Mac's writer makes them.
    fn record(kind: [u8; 4], id: u64, data: &[u8]) -> Vec<u8> {
        let chunk = |(i, part): (usize, &[u8])| {
            let h = Header {
                kind,
                id,
                total: data.len(),
                offset: i * CHUNK,
                len: part.len(),
                ..Default::default()
            };
            [&h.bytes(), part].concat()
        };
        data.chunks(CHUNK).enumerate().flat_map(chunk).collect()
    }

    /// Hands the line on, as if somebody had looked at the port meanwhile. Comes
    /// back with both ends of what the viewer takes for ssh.
    fn relay(line: &str) -> Result<(Stream, Stream)> {
        let (mut ssh, viewer) = local::pair()?;
        ssh.write_all(line.as_bytes())?;
        Ok((ssh, viewer))
    }

    /// Connects over a network that loses every fifth packet, so that streams
    /// really do overtake each other, and every packet once that is said.
    fn poorly(host: &mut Stream) -> Result<(Stream, Stream, Arc<AtomicBool>)> {
        let line = read_line_unbuffered(host)?;
        let (addr, ..) = parse_bootstrap(&line).unwrap();
        let here = (Ipv4Addr::LOCALHOST, 0);
        let (near, far) = (UdpSocket::bind(here)?, UdpSocket::bind(here)?);
        far.connect(addr)?;
        let line = line.replace(
            &format!(" {} ", addr.port()),
            &format!(" {} ", near.local_addr()?.port()),
        );
        let gone = Arc::new(AtomicBool::new(false));
        let lost = gone.clone();
        std::thread::spawn(move || -> io::Result<()> {
            let mut packet = [0; 65536];
            let (_, viewer) = near.peek_from(&mut packet)?;
            near.connect(viewer)?;
            let there = (near.try_clone()?, far.try_clone()?);
            let lose = |(from, to): (UdpSocket, UdpSocket)| {
                let mut packet = [0; 65536];
                for n in 1.. {
                    let Ok(len) = from.recv(&mut packet) else {
                        break;
                    };
                    // The start is not what this is about.
                    let arrives = (n < 20 || n % 5 > 0) && !lost.load(Ordering::Relaxed);
                    if arrives && to.send(&packet[..len]).is_err() {
                        break;
                    }
                }
            };
            std::thread::scope(|both| {
                both.spawn(|| lose(there));
                lose((far, near));
            });
            Ok(())
        });
        let (ssh, viewer) = relay(&line)?;
        Ok((quic(viewer)?, ssh, gone))
    }

    #[test]
    fn strangers_get_nothing_and_are_not_in_the_way() -> Result<()> {
        let (mut worker, mut ssh, server) = host()?;
        let line = read_line_unbuffered(&mut ssh)?;
        let (addr, fingerprint, secret) = parse_bootstrap(&line).unwrap();
        worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
        worker.write_all(&record(ABLE, 1, b"0.3.0"))?;
        let rt = build_runtime()?;
        // Anybody can take the certificate from the first answer.
        let stranger = || {
            let patience = Duration::from_millis(500);
            rt.block_on(async {
                tokio::time::timeout(patience, call(addr, fingerprint.clone())).await?
            })
        };
        let mut wrong = secret;
        wrong[31] ^= 1;
        let silent = stranger()?;
        for words in [
            [&[HELLO][..], &wrong].concat(),
            [&[HELLO ^ 1][..], &secret].concat(),
            // What let everybody in before.
            [&[HELLO][..], &[0; 32], b"A\0\0\0\x07I x key"].concat(),
        ] {
            let (_endpoint, conn) = stranger()?;
            let reason = rt.block_on(async {
                let (mut send, mut recv) = conn.open_bi().await?;
                send.write_all(&words).await?;
                assert!(recv.read(&mut [0]).await.is_err(), "The Mac answered");
                anyhow::Ok(conn.closed().await)
            })?;
            assert!(reason.to_string().contains("unknown viewer"), "{reason}");
        }
        // They can't even fill the Mac's memory.
        let (_endpoint, greedy) = stranger()?;
        rt.block_on(async {
            let short = Duration::from_millis(100);
            let opened = tokio::time::timeout(short, greedy.open_uni()).await;
            assert!(opened.is_err());
            assert!(greedy.send_datagram(vec![0].into()).is_err());
            let (mut send, _recv) = greedy.open_bi().await?;
            let all = [0; 64 * 1024];
            let sent = tokio::time::timeout(short, send.write_all(&all)).await;
            assert!(!matches!(sent, Ok(Ok(()))));
            anyhow::Ok(())
        })?;

        let (_ssh, viewer) = relay(&line)?;
        let viewer = quic(viewer)?;
        let mut greeting = String::new();
        BufReader::new(viewer.try_clone()?).read_line(&mut greeting)?;
        assert_eq!(greeting, "PORTAL2 1280 800 1 640 400 0\n");
        // Whoever was waiting is gone, and nobody else comes in, not even with the secret.
        rt.block_on(silent.1.closed());
        assert!(stranger().is_err());
        (&viewer).write_all(b"PING 1\n")?;
        let mut said = String::new();
        BufReader::new(worker.try_clone()?).read_line(&mut said)?;
        assert_eq!(said, "PING 1\n");
        viewer.shutdown(Shutdown::Both)?;
        drop(worker);
        assert!(matches!(server.join().unwrap()?, ServeOutcome::Done));
        Ok(())
    }

    #[test]
    fn a_crowd_only_makes_it_slower() -> Result<()> {
        let (_worker, mut ssh, server) = host()?;
        let line = read_line_unbuffered(&mut ssh)?;
        let (addr, fingerprint, _) = parse_bootstrap(&line).unwrap();
        let rt = build_runtime()?;
        let crowd: Vec<_> = (0..GUESTS)
            .map(|_| rt.block_on(call(addr, fingerprint.clone())))
            .collect::<Result<_>>()?;
        // The words for that come over SSH, which still works.
        let (_ssh, mut viewer) = relay(&line)?;
        assert!(matches!(
            connect(Caller::new()?, viewer.try_clone()?)?,
            ConnectOutcome::Silence(_)
        ));
        viewer.set_nonblocking(true)?;
        assert!(viewer.read(&mut [0]).is_err());
        ssh.write_all(b"FALLBACK\n")?;
        assert!(matches!(server.join().unwrap()?, ServeOutcome::Fallback(_)));
        drop(crowd);
        Ok(())
    }

    #[test]
    fn the_host_speaks_first() -> Result<()> {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        udp.set_read_timeout(Some(Duration::from_secs(5)))?;
        let (_worker, mut ssh, server) = host_for(udp.local_addr()?)?;
        let line = read_line_unbuffered(&mut ssh)?;
        // It is there by the time that the viewer knows where to go.
        udp.set_nonblocking(true)?;
        let (len, from) = udp.recv_from(&mut [0; 9])?;
        assert_eq!((len, from), (1, parse_bootstrap(&line).unwrap().0));
        ssh.write_all(b"FALLBACK\n")?;
        assert!(matches!(server.join().unwrap()?, ServeOutcome::Fallback(_)));
        for (said, ends) in [
            (
                "192.0.2.7 5022 192.0.2.1 22",
                Some(("192.0.2.1", "192.0.2.7")),
            ),
            (
                "2001:db8::7 5022 2001:db8::1 22",
                Some(("2001:db8::1", "2001:db8::7")),
            ),
            ("192.0.2.7 5022 0.0.0.0 22", None),
            ("fe80::7%en0 5022 fe80::1%en0 22", None),
            ("", None),
        ] {
            let ends = ends.map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
            assert_eq!(ssh_ends(said), ends, "{said}");
        }
        Ok(())
    }

    #[test]
    fn the_host_waits_for_a_viewer_that_speaks_first() -> Result<()> {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        let (_worker, mut ssh, server) = host_for((Ipv4Addr::LOCALHOST, 0).into())?;
        let host = parse_bootstrap(&read_line_unbuffered(&mut ssh)?).unwrap().0;
        udp.send_to(&[0], host)?;
        writeln!(ssh, "PORT {}", udp.local_addr()?.port())?;
        udp.set_read_timeout(Some(Duration::from_secs(5)))?;
        assert_eq!(udp.recv_from(&mut [0; 9])?, (1, host));
        ssh.write_all(b"FALLBACK\n")?;
        assert!(matches!(server.join().unwrap()?, ServeOutcome::Fallback(_)));

        // That is all it takes.
        let (worker, ssh, server) = host_for((Ipv4Addr::LOCALHOST, 0).into())?;
        let outcome = connect(Caller::open(true)?, ssh)?;
        assert!(matches!(outcome, ConnectOutcome::Quic(_)));
        drop((outcome, worker));
        assert!(matches!(server.join().unwrap()?, ServeOutcome::Done));
        Ok(())
    }

    #[test]
    fn the_host_may_not_know_its_address() -> Result<()> {
        for speaks_first in [false, true] {
            let (worker, mut far, server) = host_for((Ipv4Addr::LOCALHOST, 0).into())?;
            let line = read_line_unbuffered(&mut far)?;
            let wrong = line.replace("127.0.0.1", "127.0.0.9");
            assert_ne!(line, wrong);
            let (mut near, ssh) = relay(&wrong)?;
            let mut answers = far.try_clone()?;
            std::thread::spawn(move || io::copy(&mut near, &mut answers));
            let (tell, known) = std::sync::mpsc::channel();
            tell.send(vec![
                (Ipv6Addr::LOCALHOST, 0).into(),
                (Ipv4Addr::LOCALHOST, 0).into(),
            ])?;
            let outcome = connect(Caller::open(speaks_first)?.knowing(known), ssh)?;
            assert!(matches!(outcome, ConnectOutcome::Quic(_)), "{speaks_first}");
            drop((outcome, worker));
            assert!(matches!(server.join().unwrap()?, ServeOutcome::Done));
        }
        Ok(())
    }

    #[test]
    #[ignore = "tests/firewall runs it behind one"]
    fn gets_through_a_firewall() -> Result<()> {
        for speaks_first in [false, true] {
            let caller = Caller::open(speaks_first)?;
            let port = caller.port()?;
            let (worker, ssh, _server) = host_for((Ipv4Addr::LOCALHOST, port).into())?;
            let ConnectOutcome::Quic(viewer) = connect(caller, ssh)? else {
                bail!("The viewer didn't get in ({speaks_first})");
            };
            (&worker).write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
            let mut greeting = String::new();
            BufReader::new(viewer).read_line(&mut greeting)?;
            assert_eq!(greeting, "PORTAL2 1280 800 1 640 400 0\n");
        }
        // From another port, nothing gets there. So there was a firewall.
        let (_worker, ssh, _server) = host()?;
        let shut = connect(Caller::new()?, ssh)?;
        assert!(matches!(shut, ConnectOutcome::Silence(_)));
        Ok(())
    }

    #[test]
    fn loopback_round_trip_streams_and_datagrams() -> Result<()> {
        let (host_worker, ssh_client, server_thread) = host()?;
        let viewer = quic(ssh_client)?;

        // Host worker sends greeting + video + audio datagrams (with a gap to test monotonic ID rewrite) + pong.
        let mut hw = host_worker.try_clone()?;
        let host_send = std::thread::spawn(move || -> Result<()> {
            hw.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
            hw.write_all(&record(ABLE, 1, b"0.3.0"))?;
            hw.write_all(&record(VIDEO, 1, &[0x55; CHUNK + 17]))?;
            for id in [1u64, 2, 4] {
                hw.write_all(&record(AUDIO, id, &[id as u8; 120]))?;
            }
            let pong = Header {
                kind: PONG,
                id: 1,
                ..Default::default()
            };
            hw.write_all(&pong.bytes())?;
            hw.flush()?;
            Ok(())
        });

        // Viewer reads greeting + chunks (in any cross-stream order) and sends reverse commands + paste.
        let mut v_write = viewer.try_clone()?;
        let mut v_read = BufReader::new(viewer);
        let mut greeting = String::new();
        v_read.read_line(&mut greeting)?;
        assert_eq!(greeting, "PORTAL2 1280 800 1 640 400 0\n");

        v_write.write_all(b"PING 1\nA 1 4200\nX 1 3 0 3\nabcCOMMIT 1 1\n")?;
        v_write.flush()?;

        let mut vid_bytes = 0usize;
        let mut audio_ids = Vec::new();
        let mut got_pong = false;
        while vid_bytes < CHUNK + 17 || audio_ids.len() < 3 || !got_pong {
            let mut hb = [0u8; HEADER];
            v_read.read_exact(&mut hb)?;
            let h = Header::from_bytes(&hb);
            let mut body = vec![0u8; h.len];
            v_read.read_exact(&mut body)?;
            match h.kind {
                VIDEO => vid_bytes += h.len,
                AUDIO => audio_ids.push(h.id),
                PONG => got_pong = true,
                _ => {}
            }
        }
        assert_eq!(vid_bytes, CHUNK + 17);
        assert_eq!(audio_ids, vec![1, 2, 3]); // gap (1,2,4) rewritten monotonically to (1,2,3)!

        // Verify host worker received all reverse commands cleanly without splicing
        // before shutting down the client side of the QUIC bridge.
        host_send.join().unwrap()?;
        let mut hr = BufReader::new(host_worker);
        let mut seen_ping = false;
        let mut seen_ack = false;
        let mut seen_x = false;
        let mut seen_commit = false;
        let mut line = String::new();
        while !(seen_ping && seen_ack && seen_x && seen_commit) {
            line.clear();
            let n = hr.read_line(&mut line)?;
            ensure!(n > 0, "host_worker closed before all reverse commands arrived");
            if line == "PING 1\n" {
                seen_ping = true;
            } else if line == "A 1 4200\n" {
                seen_ack = true;
            } else if line == "X 1 3 0 3\n" {
                let mut data = [0u8; 3];
                hr.read_exact(&mut data)?;
                assert_eq!(&data, b"abc");
                seen_x = true;
            } else if line == "COMMIT 1 1\n" {
                assert!(seen_x, "COMMIT arrived before X chunk");
                seen_commit = true;
            }
        }
        let _ = v_write.shutdown(Shutdown::Both);
        drop(v_read);
        drop(hr);

        assert!(matches!(server_thread.join().unwrap()?, ServeOutcome::Done));
        Ok(())
    }

    #[test]
    fn a_paste_is_complete_when_it_is_used() -> Result<()> {
        let (mut worker, mut host, _server) = host()?;
        worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
        worker.write_all(&record(ABLE, 1, b"0.3.0"))?;
        let (mut viewer, _ssh, _) = poorly(&mut host)?;
        let patience = Some(Duration::from_secs(10));
        viewer.set_write_timeout(patience)?;
        worker.set_read_timeout(patience)?;
        // Nobody reads yet, so all of that is on its way at once.
        let mut upload = |id: u64, size: usize, then: &str| -> io::Result<()> {
            for at in (0..size).step_by(CHUNK) {
                let part = vec![id as u8; CHUNK.min(size - at)];
                writeln!(viewer, "X {id} {size} {at} {}", part.len())?;
                viewer.write_all(&part)?;
            }
            viewer.write_all(then.as_bytes())
        };
        upload(0, 0, "I 1 click\n")?;
        upload(1, 2 * 1024 * 1024, "COMMIT 1 1\nA 1 5\nI 1 return\n")?;
        upload(2, 3, "GIVE 2\nI 1 key\n")?;
        upload(3, CHUNK, "CANCEL 3\n")?;
        upload(4, CHUNK + 1, "COMMIT 4 1\nI 1 end\n")?;

        let mut worker = BufReader::new(worker);
        let (mut paste, mut said) = (Assembly::default(), Vec::new());
        while said.last().is_none_or(|last| last != "I 1 end") {
            let mut line = String::new();
            ensure!(worker.read_line(&mut line)? > 0, "The connection ended");
            let number = |i| line.split_whitespace().nth(i).unwrap().parse::<usize>();
            match line.split(' ').next() {
                Some("X") => {
                    let h = Header {
                        kind: CLIP,
                        id: number(1)? as u64,
                        total: number(2)?,
                        offset: number(3)?,
                        len: number(4)?,
                        ..Default::default()
                    };
                    paste.push(h, &mut worker)?;
                }
                Some("CANCEL") => paste.cancel(number(1)? as u64)?,
                Some("COMMIT" | "GIVE") => {
                    let bytes = paste.finish(number(1)? as u64)?;
                    said.push(format!("{} of {}", bytes.len(), bytes[0]));
                }
                _ => said.push(line.trim_end().into()),
            }
        }
        let expected = [
            "I 1 click",
            // This one waits for nothing.
            "A 1 5",
            "2097152 of 1",
            "I 1 return",
            "3 of 2",
            "I 1 key",
            "16385 of 4",
            "I 1 end",
        ];
        assert_eq!(said, expected);
        Ok(())
    }

    #[test]
    fn the_mac_introduces_itself_before_pictures_and_its_last_cursor_wins() -> Result<()> {
        let (mut worker, mut host, _server) = host()?;
        let (mut viewer, _ssh, _) = poorly(&mut host)?;
        viewer.set_read_timeout(Some(Duration::from_secs(10)))?;
        worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
        // As if the packet with the introduction got lost at first.
        worker.write_all(&record(VIDEO, 1, &[1]))?;
        std::thread::sleep(Duration::from_millis(100));
        worker.write_all(&record(ABLE, 1, b"0.3.0"))?;
        // An arrow takes two chunks, and the one for text a single one.
        for id in 2..100 {
            worker.write_all(&record(CURSOR, id, &vec![1; CHUNK + id as usize % 2]))?;
        }
        read_line_unbuffered(&mut viewer)?;
        assert_eq!(Header::read(&mut viewer)?.kind, ABLE);
        viewer.read_exact(&mut [0; 5])?;
        let (mut cursor, mut last) = (Assembly::default(), 1);
        while last < 99 {
            let h = Header::read(&mut viewer)?;
            if h.kind != CURSOR {
                viewer.read_exact(&mut vec![0; h.len])?;
            } else if cursor.push(h, &mut viewer)? {
                cursor.finish(h.id)?;
                assert_eq!(h.id, last + 1);
                last = h.id;
            }
        }
        Ok(())
    }

    #[test]
    fn drags_are_answered_in_order() -> Result<()> {
        let (mut worker, mut host, _server) = host()?;
        worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
        worker.write_all(&record(ABLE, 1, b"0.3.0"))?;
        let (mut viewer, _ssh, _) = poorly(&mut host)?;
        viewer.set_read_timeout(Some(Duration::from_secs(10)))?;
        read_line_unbuffered(&mut viewer)?;
        // The second drag had no files. That is a short answer.
        let words = [
            record(DRAG, 2, &vec![7; 1024 * 1024]),
            record(FILES, 3, &[0, 2]),
            record(DRAG, 4, b"F"),
        ]
        .concat();
        let writing = std::thread::spawn(move || worker.write_all(&words).map(|()| worker));
        let mut answers = vec![];
        while answers.len() < 3 {
            let h = Header::read(&mut viewer)?;
            viewer.read_exact(&mut vec![0; h.len])?;
            if h.offset + h.len == h.total && matches!(h.kind, DRAG | FILES) {
                answers.push(h.id);
            }
        }
        assert_eq!(answers, [2, 3, 4]);
        writing.join().unwrap()?;
        Ok(())
    }

    #[test]
    fn the_end_of_ssh_only_matters_if_the_mac_is_gone() -> Result<()> {
        for dead in [false, true] {
            let (mut worker, mut host, _server) = host()?;
            worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
            worker.write_all(&record(ABLE, 1, b"0.3.0"))?;
            let (mut viewer, ssh, gone) = poorly(&mut host)?;
            read_line_unbuffered(&mut viewer)?;
            viewer.read_exact(&mut [0; HEADER + 5])?;
            gone.store(dead, Ordering::Relaxed);
            drop(ssh);
            viewer.set_read_timeout(Some(2 * CONNECT_TIMEOUT))?;
            let ended = matches!(viewer.read(&mut [0]), Ok(0));
            assert_eq!(ended, dead);
            if !dead {
                viewer.write_all(b"PING 1\n")?;
                assert_eq!(read_line_unbuffered(&mut worker)?, "PING 1\n");
            }
        }
        Ok(())
    }

    #[test]
    fn no_command_is_too_late() -> Result<()> {
        // Another packet gets lost every time.
        let round = |count| -> Result<()> {
            let (mut worker, mut host, _server) = host()?;
            let introduction = record(ABLE, 1, b"0.3.0");
            worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
            worker.write_all(&introduction)?;
            let (mut viewer, _ssh, _) = poorly(&mut host)?;
            read_line_unbuffered(&mut viewer)?;
            viewer.read_exact(&mut vec![0; introduction.len()])?;
            worker.set_read_timeout(Some(Duration::from_secs(5)))?;
            // The Mac takes nothing before it has heard the first of these.
            for _ in 0..count {
                viewer.write_all(b"I 0 C\nX 1 0 0 0\n")?;
                assert_eq!(read_line_unbuffered(&mut worker)?, "I 0 C\n");
                assert_eq!(read_line_unbuffered(&mut worker)?, "X 1 0 0 0\n");
            }
            // And it is still there for the last one.
            viewer.write_all(b"I 1 Q\n")?;
            drop(viewer);
            assert_eq!(read_line_unbuffered(&mut worker)?, "I 1 Q\n");
            Ok(())
        };
        // More at once would need more files than macOS lets a program open.
        std::thread::scope(|both| {
            let half = both.spawn(|| (15..19).try_for_each(round));
            (19..23).try_for_each(round)?;
            half.join().unwrap()
        })
    }

    #[test]
    fn the_last_command_arrives_and_so_does_the_end() -> Result<()> {
        // More than fits into the worker's socket before it reads.
        let last = "I 1 K 0 1 0 0\n".repeat(1000) + "I 1 Q\n";
        for last in [&last, ""] {
            let (mut worker, mut host, _server) = host()?;
            worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
            // Only this side knows that ssh broke.
            let (ssh, viewer) = relay(&read_line_unbuffered(&mut host)?)?;
            let mut viewer = quic(viewer)?;
            read_line_unbuffered(&mut viewer)?;
            drop(ssh);
            let introduction = record(ABLE, 1, b"0.3.0");
            if last.is_empty() {
                // It may close as early as this.
                drop(viewer);
                worker.write_all(&introduction)?;
            } else {
                worker.write_all(&introduction)?;
                viewer.read_exact(&mut vec![0; introduction.len()])?;
                // Nobody wants the pictures anymore that arrive meanwhile.
                worker.write_all(&record(VIDEO, 1, &[1; CHUNK]))?;
                std::thread::sleep(Duration::from_millis(50));
                viewer.write_all(last.as_bytes())?;
                let mut rest = viewer.try_clone()?;
                local::hang_up(&viewer, || !matches!(rest.read(&mut [0; CHUNK]), Ok(1..)));
                drop((viewer, rest));
            }
            worker.set_read_timeout(Some(Duration::from_secs(5)))?;
            std::thread::sleep(Duration::from_millis(100));
            let mut words = String::new();
            worker.read_to_string(&mut words)?;
            assert!(words == last, "{} of {} bytes", words.len(), last.len());
        }
        Ok(())
    }

    #[test]
    fn the_macs_last_word_arrives() -> Result<()> {
        let (mut worker, mut host, server) = host()?;
        worker.write_all(b"PORTAL2 1280 800 1 640 400 0\n")?;
        let (_ssh, viewer) = relay(&read_line_unbuffered(&mut host)?)?;
        let mut viewer = quic(viewer)?;
        read_line_unbuffered(&mut viewer)?;
        let mut words = record(ABLE, 1, b"0.3.0");
        for n in 1..1000 {
            words.extend(record(PONG, n, b"x"));
        }
        words.extend(record(END, 1, b"x"));
        worker.write_all(&words)?;
        drop(worker);
        server.join().unwrap()?;
        // Now the connection is closed, but most of it didn't fit in here yet.
        std::thread::sleep(Duration::from_millis(50));
        let mut heard = vec![];
        viewer.set_read_timeout(Some(Duration::from_secs(5)))?;
        viewer.read_to_end(&mut heard)?;
        assert!(heard == words, "{} of {} bytes", heard.len(), words.len());
        Ok(())
    }

    #[test]
    fn a_quick_refusal_arrives() -> Result<()> {
        // It may be there before anything else is.
        for _ in 0..15 {
            let (mut worker, ssh, server) = host()?;
            worker.write_all(b"FAIL2 locked now\n")?;
            drop(worker);
            let mut viewer = quic(ssh)?;
            let mut said = String::new();
            viewer.read_to_string(&mut said)?;
            assert_eq!(said, "FAIL2 locked now\n");
            drop(viewer);
            server.join().unwrap()?;
        }
        Ok(())
    }

    #[test]
    fn a_mac_that_cannot_listen_uses_ssh() -> Result<()> {
        let (_worker, bridge) = local::pair()?;
        let (ssh_host, ssh) = local::pair()?;
        // Reserved for documentation, so no computer has it.
        let nowhere = IpAddr::from([192, 0, 2, 1]);
        let out = ssh_host.try_clone()?;
        let viewer = (Ipv4Addr::LOCALHOST, 9).into();
        let outcome = serve_with_io(bridge, nowhere, viewer, ssh_host, out, Duration::ZERO)?;
        assert!(matches!(outcome, ServeOutcome::Fallback(_)));
        let outcome = connect(Caller::new()?, ssh)?;
        assert!(matches!(outcome, ConnectOutcome::Fallback(_)));
        Ok(())
    }

    #[test]
    fn non_quic_and_unavailable_outcomes() -> Result<()> {
        let (mut host, client) = local::pair()?;
        host.write_all(b"QUIC_UNAVAILABLE\n")?;
        drop(host);
        match connect(Caller::new()?, client)? {
            ConnectOutcome::Fallback(mut sock) => {
                let mut rest = Vec::new();
                sock.read_to_end(&mut rest)?;
                assert!(rest.is_empty());
            }
            _ => bail!("expected Fallback"),
        }

        let (mut host, client) = local::pair()?;
        host.write_all(b"FAIL2 locked Wake and unlock the Mac\n")?;
        drop(host);
        match connect(Caller::new()?, client)? {
            ConnectOutcome::NonQuic(line, mut sock) => {
                assert_eq!(line, "FAIL2 locked Wake and unlock the Mac\n");
                let mut rest = Vec::new();
                sock.read_to_end(&mut rest)?;
                assert!(rest.is_empty());
            }
            _ => bail!("expected NonQuic"),
        }
        Ok(())
    }

    #[test]
    fn fallback_when_udp_unreachable() -> Result<()> {
        let (mut worker, mut ssh_client, server_thread) = host()?;
        let line = read_line_unbuffered(&mut ssh_client)?;
        assert!(parse_bootstrap(&line).is_some());
        ssh_client.write_all(b"FALLBACK\n")?;
        ssh_client.flush()?;

        match server_thread.join().unwrap()? {
            ServeOutcome::Fallback(mut sock) => {
                worker.write_all(b"FAIL2\n")?;
                assert_eq!(read_line_unbuffered(&mut sock)?, "FAIL2\n");
            }
            ServeOutcome::Done => bail!("expected Fallback"),
        }
        Ok(())
    }
}
