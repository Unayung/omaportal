pub use super::outbound::Sender;
use super::{
    audio::Audio,
    display, menu,
    overlay::BannerKind,
    system::codec::{Decoder, Frame},
    typing::Caret,
};
use crate::protocol::{Abilities, Command, LIMIT, LONGEST_LINK, Size, line, wire::*};
use anyhow::{Result, bail, ensure};
use std::{
    io::{BufRead, Read},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::Instant,
};
struct Encoded {
    h: Header,
    data: Vec<u8>,
    queued: Instant,
}

/// An error the Mac reported itself.
#[derive(Debug, PartialEq)]
pub(super) struct Reported {
    pub code: String,
    pub detail: String,
}
impl std::fmt::Display for Reported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}
impl std::error::Error for Reported {}

/// Text from the Mac, fit for a line on the screen. Cairo gives up at a zero byte.
pub(super) fn legible(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn reported(message: &str) -> anyhow::Error {
    let (code, detail) = message
        .trim()
        .split_once(' ')
        .unwrap_or(("failed", message));
    Reported {
        code: code.into(),
        detail: legible(detail),
    }
    .into()
}

// A pinned app can fail before TARGET or CHOOSE. Only consume the error
// prefix here, so the resolver keeps ownership of its longer metadata row.
pub(super) fn check_pinned(reader: &mut impl BufRead) -> Result<()> {
    if matches!(reader.fill_buf()?.first(), Some(b'F')) {
        let mut msg = String::new();
        line(reader, &mut msg)?;
        if let Some(error) = msg.strip_prefix("FAIL2 ") {
            return Err(reported(error));
        }
        bail!("Invalid pinned response");
    }
    Ok(())
}

// Losing the route partway through a line is still a transport failure.
// A complete invalid line or an overlong one is a protocol error.
pub(super) fn read_line_bounded(
    reader: &mut impl BufRead,
    limit: usize,
    oversize_msg: &'static str,
) -> Result<String> {
    let mut buf = String::new();
    let n = reader.take(limit as u64).read_line(&mut buf)?;
    if n < limit && !buf.ends_with('\n') {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    ensure!(buf.pop() == Some('\n'), "{oversize_msg}");
    Ok(buf)
}

#[cfg(test)]
fn hello(reader: &mut impl BufRead) -> Result<(Size, bool)> {
    greeting(reader, false)
}
pub fn greeting(reader: &mut impl BufRead, view: bool) -> Result<(Size, bool)> {
    let buf = read_line_bounded(reader, 512, "Oversized stream greeting")?;
    if let Some(msg) = buf.strip_prefix("FAIL2 ") {
        return Err(reported(msg));
    }
    // A shell that prints something on every login gets in the way.
    if !buf.starts_with("PORTAL") {
        let text: String = buf.chars().filter(|c| !c.is_control()).take(60).collect();
        bail!(reported(&format!(
            "failed Its shell says “{text}” before Omaportal can start. Remove that from the startup files there."
        )));
    }
    let mut fields = buf.split_ascii_whitespace();
    ensure!(fields.next() == Some(CAPS), "Unexpected stream greeting");
    let mut value = || -> Result<i32> { Ok(fields.next().unwrap_or("").parse()?) };
    let (w, h, allowed) = (value()?, value()?, value()?);
    ensure!(
        (2..=LIMIT).contains(&w)
            && (2..=LIMIT).contains(&h)
            && (w | h) & 1 == 0
            && matches!(allowed, 0 | 1),
        "Invalid omaportal greeting"
    );
    let (_, _, reserved) = (value()?, value()?, value()?);
    ensure!(reserved == 0, "Unexpected greeting flags");
    ensure!(!view || allowed == 0, "View-only request refused");
    ensure!(fields.next().is_none(), "Unexpected greeting fields");
    Ok((Size(w, h), allowed == 1))
}

fn number(r: &mut impl Read) -> Result<i32> {
    let mut bytes = [0; 2];
    r.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes) as i32)
}
pub struct Shape {
    pub size: Size,
    pub hot: (i32, i32),
    pub rgba: Vec<u8>,
}
impl Shape {
    fn read(r: &mut impl Read) -> Result<Self> {
        r.read_exact(&mut [0; 4])?; // Remote bounds. Cursor scale is configured locally.
        let (w, h, x, y) = (number(r)?, number(r)?, number(r)?, number(r)?);
        ensure!(
            (1..=128).contains(&w) && (1..=128).contains(&h) && x < w && y < h,
            "Invalid cursor"
        );
        let mut rgba = vec![0; (16 * w * h) as usize];
        r.read_exact(&mut rgba)?;
        Ok(Self {
            size: Size(w, h),
            hot: (x, y),
            rgba,
        })
    }
    pub fn scaled(&self, percent: u32) -> (Size, i32, i32) {
        let Size(w, h) = self.size;
        // SDL takes logical dimensions and picks the HiDPI image itself.
        // A 28×40 Mac arrow contains about 18 points of visible artwork.
        let scale = f64::from(percent) / 100.;
        let px = |v: i32| (v as f64 * scale).round() as i32;
        let (w, h) = (px(w).max(1), px(h).max(1));
        (
            Size(w, h),
            px(self.hot.0).min(w - 1),
            px(self.hot.1).min(h - 1),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildWindow {
    pub id: u32,
    pub pid: i32,
    pub floating: bool,
    pub app: String,
    pub title: String,
}
impl ChildWindow {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(data)?;
        let fields: Vec<_> = text.splitn(6, '\t').collect();
        let [id, pid, mode, app, title] = fields.as_slice() else {
            bail!("Invalid child window record");
        };
        let id = id.parse()?;
        let pid = pid.parse()?;
        let floating = match *mode {
            "float" => true,
            "tile" => false,
            _ => bail!("Invalid child window mode"),
        };
        ensure!(
            id > 0 && pid > 0 && !app.is_empty() && !title.is_empty() && !text.contains('\0'),
            "Invalid child window fields"
        );
        Ok(Self {
            id,
            pid,
            floating,
            app: (*app).into(),
            title: (*title).into(),
        })
    }
}

#[derive(Default)]
pub struct Update {
    pub closed: bool,
    pub geometry: u64,
    pub frame: Option<Frame>,
    pub cursor: Option<Shape>,
    pub blocked: Option<Option<BannerKind>>,
    pub children: Vec<ChildWindow>,
    pub caret: Option<Caret>,
    pub awake: Option<bool>,
    /// What the window is called now.
    pub title: Option<String>,
    pub menu: Vec<menu::Part>,
    pub links: Vec<String>,
    /// What the Mac app began to drag.
    pub files: Option<String>,
    pub host: Option<Abilities>,
    pub error: Option<anyhow::Error>,
}
#[derive(Default)]
pub struct Stream {
    bytes: AtomicU64,
    ack_us: AtomicU64,
    audio_gap_us: AtomicU64,
    writer_us: AtomicU64,
    decode_us: AtomicU64,
    queue_us: AtomicU64,
    decoded: AtomicU64,
    pending: Mutex<Update>,
    audio: Mutex<Option<Audio>>,
    /// How the Mac should compress the picture, if it has a choice.
    picture: i32,
}
#[derive(Default)]
pub struct Stats {
    pub bytes: u64,
    pub decoded: u64,
}
impl Stream {
    pub fn new(picture: i32) -> Self {
        Self {
            picture,
            ..Self::default()
        }
    }
    /// From now on, with sound.
    pub fn play(&self, audio: Option<Audio>) {
        *self.audio.lock().unwrap() = audio;
    }
    pub fn telemetry(&self, tx: &Sender) -> String {
        let (starved, trimmed) = self
            .audio
            .lock()
            .unwrap()
            .as_ref()
            .map(Audio::metrics)
            .unwrap_or_default();
        let get = |v: &AtomicU64| v.load(Ordering::Relaxed);
        let n = get(&self.decoded);
        format!(
            "decoded={n} ack_us={} ack_wait_max_us={} writer_max_us={} decode_queue_max_us={} decode_mean_us={} audio_gap_max_us={} starved_ms={} trimmed_ms={}",
            get(&self.ack_us),
            tx.max_ack_wait(),
            get(&self.writer_us),
            get(&self.queue_us),
            get(&self.decode_us) / n.max(1),
            get(&self.audio_gap_us),
            starved / 48,
            trimmed / 48
        )
    }
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }
    pub fn toggle_audio(&self) -> Option<bool> {
        self.audio.lock().unwrap().as_mut().map(Audio::toggle)
    }
    pub fn take(&self) -> Update {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
    // Keep only the latest of each kind. One wakeup covers a burst of packets.
    fn publish(&self, set: impl FnOnce(&mut Update)) {
        let mut pending = self.pending.lock().unwrap();
        let wake = pending.frame.is_none()
            && pending.cursor.is_none()
            && pending.blocked.is_none()
            && pending.caret.is_none()
            && pending.awake.is_none()
            && pending.title.is_none()
            && pending.menu.is_empty()
            && pending.links.is_empty()
            && pending.files.is_none()
            && pending.host.is_none()
            && pending.children.is_empty();
        set(&mut pending);
        drop(pending);
        if wake {
            display::wake();
        }
    }
    pub fn run(&self, mut reader: impl BufRead, tx: &Sender) -> Stats {
        std::thread::scope(|scope| {
            // The sender has at most four unacknowledged frames. No compressed
            // reference frame may be discarded, including during a render stall.
            let (feed, frames) = sync_channel::<Encoded>(4);
            let decoder = scope.spawn(move || {
                if let Err(e) = self.decode(frames, tx) {
                    self.publish(|p| p.error = Some(e));
                }
            });
            let result = self.read(&mut reader, tx, &feed);
            drop(feed);
            decoder.join().unwrap();
            if let Err(e) = result {
                self.publish(|p| {
                    p.error.get_or_insert(e);
                });
            }
            Stats {
                bytes: self.bytes(),
                decoded: self.decoded.load(Ordering::Relaxed),
            }
        })
    }

    fn decode(&self, frames: Receiver<Encoded>, tx: &Sender) -> Result<()> {
        let mut decoder = Decoder::new()?;
        for Encoded { h, data, queued } in frames {
            self.queue_us
                .fetch_max(queued.elapsed().as_micros() as u64, Ordering::Relaxed);
            let start = Instant::now();
            let frame = decoder.decode(&data)?;
            let us = start.elapsed().as_micros() as u64;
            self.decode_us.fetch_add(us, Ordering::Relaxed);
            self.decoded.fetch_add(1, Ordering::Relaxed);
            tx.ack(h.id, us)?;
            self.publish(|p| {
                p.frame = Some(frame);
                p.geometry = h.geometry;
            });
        }
        Ok(())
    }

    fn video(&self, feed: &SyncSender<Encoded>, h: Header, data: Vec<u8>) -> Result<()> {
        self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
        feed.try_send(Encoded {
            h,
            data,
            queued: Instant::now(),
        })
        .map_err(|_| anyhow::anyhow!("Decoder unavailable or frame credit exceeded"))
    }

    fn read(&self, r: &mut impl BufRead, tx: &Sender, feed: &SyncSender<Encoded>) -> Result<()> {
        let (mut video, mut cursor, mut bulk) = (
            Assembly::default(),
            Assembly::default(),
            Assembly::default(),
        );
        let (mut frame_id, mut audio_id, mut pong) = (0, 0, 0);
        let mut last_audio = None::<Instant>;
        // Older hosts don't introduce themselves before the first picture.
        let mut introduced = false;
        let mut introduce = |host| {
            if !introduced {
                introduced = true;
                self.publish(|p| p.host = Some(host));
            }
        };
        loop {
            let h = Header::read(r)?;
            self.writer_us
                .fetch_max(h.wait_us as u64, Ordering::Relaxed);
            match h.kind {
                VIDEO => {
                    introduce(Abilities::default());
                    ensure!(h.id == frame_id + 1, "Out-of-order frame");
                    if video.push(h, r)? {
                        frame_id = h.id;
                        self.video(feed, h, video.finish(h.id)?)?;
                    }
                }
                AUDIO => {
                    ensure!(h.id == audio_id + 1 && h.offset == 0, "Out-of-order audio");
                    audio_id = h.id;
                    let mut data = [0; 1275];
                    r.read_exact(&mut data[..h.len])?;
                    if let Some(last) = last_audio.replace(Instant::now()) {
                        self.audio_gap_us
                            .fetch_max(last.elapsed().as_micros() as u64, Ordering::Relaxed);
                    }
                    if let Some(audio) = self.audio.lock().unwrap().as_mut() {
                        audio.play(&data[..h.len]);
                    }
                }
                PONG => {
                    ensure!(h.id == pong + 1, "Invalid pong");
                    pong = h.id;
                    tx.pong(h.id);
                    self.ack_us.store(h.time_us, Ordering::Relaxed);
                }
                CLIP | DRAG if tx.transfers() => {
                    if bulk.push(h, r)? {
                        let data = bulk.finish(h.id)?;
                        if h.kind == DRAG {
                            tx.files(data);
                        } else {
                            tx.copied(data, h.time_us as u32);
                        }
                    }
                }
                NAK if tx.transfers() => tx.failed(),
                ABLE => {
                    let data = read_inline(r, h, 512)?;
                    let host = Abilities::parse(&String::from_utf8_lossy(&data));
                    tx.able(&host);
                    if host.has(Abilities::HEVC) {
                        tx.send(Command::Picture(self.picture))?;
                    }
                    introduce(host);
                }
                KEPT if tx.transfers() => match read_inline(r, h, 5)?[..] {
                    [why, a, b, c, d] => tx.kept(why, u32::from_be_bytes([a, b, c, d])),
                    _ => bail!("Invalid clipboard change"),
                },
                FILES if tx.transfers() => match read_inline(r, h, 256)?[..] {
                    [0, why] => tx.no_files(why),
                    [count, ref name @ ..] if count > 0 => {
                        let label = match std::str::from_utf8(name)? {
                            name if count == 1 && !name.is_empty() => legible(name),
                            _ => format!("{count} file{}", if count == 1 { "" } else { "s" }),
                        };
                        self.publish(|p| p.files = Some(label));
                    }
                    _ => bail!("Invalid files"),
                },
                WANTED if tx.transfers() => {
                    let change = read_inline(r, h, 4)?;
                    tx.give(u32::from_be_bytes(change[..].try_into()?));
                }
                CARET => {
                    let data = read_inline(r, h, 8)?;
                    ensure!(data.len() == 8, "Invalid caret");
                    let part = |i: usize| u16::from_be_bytes([data[2 * i], data[2 * i + 1]]);
                    self.publish(|p| p.caret = Some([0, 1, 2, 3].map(part)));
                }
                MENU => {
                    let part = menu::Part::parse(&read_inline(r, h, CHUNK)?)?;
                    self.publish(|p| p.menu.push(part));
                }
                LINK => {
                    let link = String::from_utf8(read_inline(r, h, LONGEST_LINK)?)?;
                    self.publish(|p| p.links.push(link));
                }
                AWAKE => {
                    let on = read_inline(r, h, 1)? == [1];
                    self.publish(|p| p.awake = Some(on));
                }
                TITLE => {
                    let data = read_inline(r, h, CHUNK)?;
                    let title = legible(&String::from_utf8_lossy(&data));
                    self.publish(|p| p.title = Some(title));
                }
                CURSOR => {
                    if cursor.push(h, r)? {
                        let bytes = cursor.finish(h.id)?;
                        let mut data = bytes.as_slice();
                        let shape = Shape::read(&mut data)?;
                        ensure!(data.is_empty(), "Extra cursor bytes");
                        self.publish(|p| p.cursor = Some(shape));
                    }
                }
                ERROR => {
                    let data = read_inline(r, h, 512)?;
                    return Err(reported(std::str::from_utf8(&data)?));
                }
                END => {
                    self.publish(|p| p.closed = true);
                    return Ok(());
                }
                BLOCKED => {
                    let data = read_inline(r, h, 1)?;
                    ensure!(data.len() == 1);
                    let blocked = match data[0] {
                        1 => Some(BannerKind::SameApp),
                        2 => Some(BannerKind::OtherApp),
                        _ => None,
                    };
                    self.publish(|p| p.blocked = Some(blocked));
                }
                CHILD_WINDOW => {
                    let data = read_inline(r, h, 1024)?;
                    if let Ok(child) = ChildWindow::parse(&data) {
                        self.publish(|p| p.children.push(child));
                    }
                }
                tag if tag[0].is_ascii_lowercase() => {
                    let _ = read_inline(r, h, CHUNK)?;
                }
                _ => bail!("Unexpected record"),
            }
        }
    }
}

fn read_inline(r: &mut impl Read, h: Header, max_len: usize) -> Result<Vec<u8>> {
    ensure!(h.offset == 0 && h.len <= max_len);
    let mut data = vec![0; h.len];
    r.read_exact(&mut data)?;
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_talkative_shell_is_called_out() {
        let error = hello(&mut &b"\x1b[1mWelcome!\nPORTAL2 2 2 1 1 1 0\n"[..]).unwrap_err();
        let Reported { code, detail } = error.downcast_ref().unwrap();
        assert_eq!(code, "failed");
        assert!(detail.contains("“[1mWelcome!”"), "{detail}");
    }
    #[test]
    fn greetings() {
        assert_eq!(
            hello(&mut &b"PORTAL2 2880 1864 1 1440 932 0\n"[..]).unwrap(),
            (Size(2880, 1864), true)
        );
        for bad in [
            "PORTAL2 0 0 1 640 360 0\n",
            "PORTAL2 1280 720 2 640 360 0\n",
            "PORTAL1 1280 720 1",
        ] {
            assert!(hello(&mut bad.as_bytes()).is_err());
        }
    }
    #[test]
    fn confirmed_greeting() {
        for (msg, view, accept) in [
            ("PORTAL2 1280 800 0 640 400 0", true, true),
            ("PORTAL2 1280 800 1 640 400 0", true, false),
            ("PORTAL2 1280 800 1 640 400 1", false, false),
            ("PORTAL1 1280 800 1 640 400", false, false),
            ("PORTAL2 1280 800 1 640 400 0", false, true),
        ] {
            assert_eq!(
                greeting(&mut format!("{msg}\n").as_bytes(), view).is_ok(),
                accept
            );
        }
    }
    #[test]
    fn pinned_prefix() {
        for response in ["CHOOSE\n", "TARGET\t123\t456\tExample\tApp\n"] {
            let mut r = response.as_bytes();
            check_pinned(&mut r).unwrap();
            assert_eq!(r, response.as_bytes());
        }
        for message in [
            "FAIL2 locked detail\n",
            "FAIL2 asleep Mac display is asleep.\n",
        ] {
            let error = check_pinned(&mut message.as_bytes()).unwrap_err();
            let reported = error.downcast_ref::<Reported>().unwrap();
            assert_eq!(
                message,
                format!("FAIL2 {} {}\n", reported.code, reported.detail)
            );
        }
        assert!(
            !check_pinned(&mut &b"FAIL2 failed refused\n"[..])
                .unwrap_err()
                .is::<std::io::Error>()
        );
    }

    #[test]
    fn decode_framed_video() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use std::{io::BufReader, time::Duration};
        // A single synthetic IDR. No display or audio hardware is opened.
        let nal = STANDARD.decode(crate::viewer::video::TINY)?;
        let (s, peer) = crate::local::pair()?;
        peer.set_read_timeout(Some(Duration::from_secs(2)))?;
        let tx = Sender::start(&s, false, None)?;
        let mut bytes = Vec::new();
        for (kind, payload) in [
            (*b"ext1", &[7u8][..]),
            (BLOCKED, &[1u8][..]),
            (AWAKE, &[1u8][..]),
            (TITLE, b"Holiday\0"),
            (CHILD_WINDOW, &b"2580\t1315\tfloat\tMessages\tPhoto"[..]),
            (LINK, b"https://a.example/"),
            (ABLE, &b"9.0.0 hevc"[..]),
            (VIDEO, nal.as_slice()),
            (END, &[]),
        ] {
            bytes.extend_from_slice(
                &Header {
                    kind,
                    id: 1,
                    geometry: 8,
                    total: payload.len(),
                    len: payload.len(),
                    ..Default::default()
                }
                .bytes(),
            );
            bytes.extend_from_slice(payload);
        }
        let stream = Stream::new(2);
        let stats = stream.run(bytes.as_slice(), &tx);
        let update = stream.take();
        assert!(update.closed && update.error.is_none());
        assert_eq!(update.blocked, Some(Some(BannerKind::SameApp)));
        assert_eq!(update.links, ["https://a.example/"]);
        assert_eq!(update.awake, Some(true));
        assert_eq!(update.title.as_deref(), Some("Holiday "));
        assert_eq!(
            update.children,
            vec![ChildWindow {
                id: 2580,
                pid: 1315,
                floating: true,
                app: "Messages".into(),
                title: "Photo".into(),
            }]
        );
        assert_eq!(stats.decoded, 1);
        assert_eq!(update.geometry, 8);
        let mut reader = BufReader::new(peer);
        let mut buf = String::new();
        line(&mut reader, &mut buf)?;
        assert_eq!(buf, "PING 1");
        // The acknowledgement may overtake the request.
        let mut said = [String::new(), String::new()];
        for text in &mut said {
            line(&mut reader, text)?;
        }
        said.sort();
        assert!(said[0].starts_with("A 1 ") && said[1] == "I 0 E 2");
        Ok(())
    }
    #[test]
    fn cursor() {
        let mut bytes = vec![5, 160, 3, 132, 0, 3, 0, 2, 0, 2, 0, 1];
        bytes.resize(12 + 96, 1);
        let mut shape = Shape::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(shape.rgba.len(), 96);
        assert_eq!(shape.scaled(80), (Size(2, 2), 1, 1));
        bytes[9] = 3;
        assert!(Shape::read(&mut bytes.as_slice()).is_err());
        shape.size = Size(28, 40);
        shape.hot = (5, 5);
        assert_eq!(shape.scaled(80), (Size(22, 32), 4, 4));
    }
}
