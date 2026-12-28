// One worker per stream. No queue lock is held while writing to SSH's bridge.
use super::{WIRE, near, system::ABILITIES};
use crate::{
    local::Stream,
    protocol::{MAX_TRANSFER, wire::*},
};
use std::{
    collections::VecDeque,
    io::{self, Write},
    net::Shutdown,
    sync::{
        Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(super) static OUTPUT: OnceLock<Output> = OnceLock::new();
pub(super) static GEOMETRY: AtomicU64 = AtomicU64::new(1);
/// What a press means depends on it. Pictures say which one they were taken with.
pub(super) fn geometry_changed() {
    GEOMETRY.fetch_add(1, Ordering::SeqCst);
}
pub(super) fn geometry() -> u64 {
    GEOMETRY.load(Ordering::SeqCst)
}

struct Flight {
    id: u64,
    sent: Instant,
    queued_us: u64,
    bytes: u32,
}

pub(super) struct Feedback {
    pub ack_us: u64,
    pub decode_us: u64,
    pub queued_us: u64,
    pub bytes: u32,
}

struct Packet {
    h: Header,
    data: Vec<u8>,
    // One of the transfers, which take turns.
    bulk: bool,
    created: Instant,
}
#[derive(Default)]
struct Queue {
    items: VecDeque<Packet>,
    bytes: usize,
    bulk: bool,
    media_chunks: usize,
    seq: u64,
    audio: u64,
    frame: u64,
    in_flight: VecDeque<Flight>,
    /// What the viewer knows, or soon does.
    title: Vec<u8>,
}
impl Queue {
    fn next(&mut self) -> Option<Packet> {
        let index = self
            .items
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| match p.h.kind {
                AUDIO | PONG | NAK | BLOCKED | CHILD_WINDOW | KEPT | WANTED | CARET | AWAKE => 0,
                _ if p.bulk && self.media_chunks >= 8 => 1,
                _ if p.bulk => 3,
                _ => 2,
            })?
            .0;
        let p = self.items.remove(index)?;
        if p.bulk {
            self.media_chunks = 0;
        } else {
            self.media_chunks += 1;
        }
        Some(p)
    }
    fn push(&mut self, mut h: Header, data: Vec<u8>) -> bool {
        if h.kind == TITLE {
            if data.is_empty() || data == self.title {
                return true;
            }
            self.title.clone_from(&data);
            // Some apps change it all the time. Only the last one matters.
            if let Some(p) = self.items.iter_mut().find(|p| p.h.kind == TITLE) {
                self.bytes = self.bytes + data.len() - p.data.len();
                p.h.total = data.len();
                p.data = data;
                return true;
            }
        }
        // Bulk has its own single-transfer budget and cannot evict media.
        let bulk = takes_turns(h.kind, &data);
        if bulk {
            if self.bulk || data.len() > MAX_TRANSFER {
                return false;
            }
            self.bulk = true;
        } else {
            if self.items.len() >= 64 || self.bytes + data.len() > 2 * VIDEO_LIMIT {
                return false;
            }
            self.bytes += data.len();
        }
        match h.kind {
            VIDEO => {
                self.frame += 1;
                h.id = self.frame;
            }
            AUDIO => {
                self.audio += 1;
                h.id = self.audio;
            }
            PONG => {}
            _ => {
                self.seq += 1;
                h.id = self.seq;
            }
        }
        h.total = data.len();
        self.items.push_back(Packet {
            h,
            data,
            bulk,
            created: Instant::now(),
        });
        true
    }
}

pub(super) struct Output {
    pub view: bool,
    started: AtomicBool,
    ack_us: AtomicU64,
    queue: Mutex<Queue>,
    ready: Condvar,
    // The last transfer is through.
    idle: Condvar,
    writing: Mutex<()>,
}
impl Output {
    pub(super) fn new(view: bool) -> Self {
        Self {
            view,
            started: AtomicBool::new(false),
            ack_us: AtomicU64::new(0),
            queue: Mutex::default(),
            ready: Condvar::new(),
            idle: Condvar::new(),
            writing: Mutex::new(()),
        }
    }
    pub fn start(view: bool) -> io::Result<()> {
        let socket = WIRE.get().unwrap();
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        let out = OUTPUT.get_or_init(|| Self::new(view));
        thread::Builder::new().name("wire".into()).spawn(move || {
            if out.write_loop(socket).is_err() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        })?;
        Ok(())
    }

    fn write_loop(&self, mut socket: &Stream) -> io::Result<()> {
        loop {
            let mut q = self.queue.lock().unwrap();
            while q.items.is_empty() {
                q = self.ready.wait(q).unwrap();
            }
            let mut p = q.next().unwrap();
            if p.h.kind == VIDEO && p.h.offset == 0 {
                let sent = Instant::now();
                q.in_flight.push_back(Flight {
                    id: p.h.id,
                    sent,
                    queued_us: sent.duration_since(p.created).as_micros() as u64,
                    bytes: p.h.total as u32,
                });
            }
            drop(q);
            let h = &mut p.h;
            h.len = (h.total - h.offset).min(CHUNK);
            h.wait_us = p.created.elapsed().as_micros().min(u32::MAX as u128) as u32;
            {
                let _guard = self.writing.lock().unwrap();
                socket.write_all(&h.bytes())?;
                socket.write_all(&p.data[h.offset..h.offset + h.len])?;
            }
            h.offset += h.len;
            let mut q = self.queue.lock().unwrap();
            if h.offset < h.total {
                q.items.push_front(p);
            } else if p.bulk {
                q.bulk = false;
                self.idle.notify_all();
            } else {
                q.bytes -= h.total;
            }
        }
    }

    pub fn ack(&self, id: u64, decode_us: u64) -> Option<Feedback> {
        let mut q = self.queue.lock().unwrap();
        if q.in_flight.front()?.id != id {
            return None;
        }
        let frame = q.in_flight.pop_front()?;
        let ack_us = frame.sent.elapsed().as_micros() as u64;
        self.ack_us.store(ack_us, Ordering::Relaxed);
        Some(Feedback {
            ack_us,
            // Decode is a duration inside the host-measured ACK interval.
            decode_us: decode_us.min(ack_us),
            queued_us: frame.queued_us,
            bytes: frame.bytes,
        })
    }
    pub fn pong(&self, id: u64) {
        self.enqueue(
            Header {
                kind: PONG,
                id,
                time_us: self.ack_us.load(Ordering::Relaxed),
                ..Default::default()
            },
            &[],
        );
    }
    pub(super) fn enqueue(&self, h: Header, data: &[u8]) {
        let bytes = data.to_vec();
        if self.queue.lock().unwrap().push(h, bytes) {
            self.ready.notify_one();
        } else {
            // Never silently discard encoded reference frames or ACKs.
            let _ = WIRE.get().unwrap().shutdown(Shutdown::Both);
        }
    }
    /// A copy or the answer to a drag, after the one that is on its way.
    pub(super) fn transfer(&self, h: Header, data: &[u8]) {
        let bytes = data.to_vec();
        let q = self.queue.lock().unwrap();
        let mut q = self.idle.wait_while(q, |q| q.bulk).unwrap();
        q.push(h, bytes);
        self.ready.notify_one();
    }

    // Native callers may exit immediately after CHOOSE, END or ERROR.
    // Never wait behind a writer or splice a packet.
    fn immediate(&self, data: &[u8]) {
        let s = WIRE.get().unwrap();
        let Ok(_guard) = self.writing.try_lock() else {
            return;
        };
        if !near::send_now(s, data) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
    pub fn record(&self, kind: [u8; 4], data: &[u8]) {
        if kind == END {
            let packet = if self.started.load(Ordering::Acquire) {
                Header {
                    kind: END,
                    ..Default::default()
                }
                .bytes()
                .to_vec()
            } else {
                b"FAIL2 failed Window closed.\n".to_vec()
            };
            self.immediate(&packet);
            return;
        }
        let h = Header {
            kind,
            ..Default::default()
        };
        if takes_turns(kind, data) {
            self.transfer(h, data);
        } else {
            self.enqueue(h, data);
        }
    }
    pub fn send(&self, data: &[u8]) {
        if let Some(rest) = data.strip_prefix(b"READY ") {
            self.immediate(
                format!("{CAPS} {} 0\n", String::from_utf8_lossy(rest).trim()).as_bytes(),
            );
            self.started.store(true, Ordering::Release);
            self.record(ABLE, ABILITIES.as_bytes());
            return;
        }
        if data.starts_with(b"TARGET\t") || data == b"CHOOSE\n" {
            self.immediate(data);
            return;
        }
        // Notifications have a connection of their own, so they can wait.
        if data.starts_with(b"NOTIFICATIONS ") || data.starts_with(b"{") {
            let mut socket = WIRE.get().unwrap();
            if socket.write_all(data).is_err() {
                let _ = socket.shutdown(Shutdown::Both);
            }
            return;
        }
        if let Some(rest) = data.strip_prefix(b"ERROR ") {
            let text = String::from_utf8_lossy(rest);
            let code = if text.contains("Wake and unlock") {
                "locked"
            } else if text.starts_with("Mac display is asleep")
                || text.starts_with("macOS could not start display capture. Wake")
            {
                "asleep"
            } else {
                "failed"
            };
            let msg = format!(
                "{code} {}\n",
                text.trim()
                    .replace(['\r', '\n'], " ")
                    .chars()
                    .take(116)
                    .collect::<String>()
            )
            .into_bytes();
            let mut packet = if self.started.load(Ordering::Acquire) {
                Header {
                    kind: ERROR,
                    len: msg.len(),
                    total: msg.len(),
                    ..Default::default()
                }
                .bytes()
                .to_vec()
            } else {
                b"FAIL2 ".to_vec()
            };
            packet.extend(msg);
            self.immediate(&packet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_writer_deadline_and_ack_order() {
        let (socket, _blocked) = crate::local::pair().unwrap();
        socket
            .set_write_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let out = Output::new(false);
        out.enqueue(
            Header {
                kind: VIDEO,
                ..Default::default()
            },
            &vec![1; 4 * 1024 * 1024],
        );
        let start = Instant::now();
        assert!(out.write_loop(&socket).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(out.ack(2, 0).is_none());
        let feedback = out.ack(1, u64::MAX).unwrap();
        assert_eq!(feedback.bytes, 4 * 1024 * 1024);
        assert_eq!(feedback.decode_us, feedback.ack_us);
        assert!(out.ack(1, 0).is_none());
    }
    #[test]
    fn transfers_take_turns() {
        use std::{io::Read, sync::Arc};
        let (socket, mut peer) = crate::local::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let out = Arc::new(Output::new(false));
        let packet = |kind| Header {
            kind,
            ..Default::default()
        };
        out.transfer(packet(DRAG), &vec![1; 2 * CHUNK]);
        // The next drag has no files, and the one after that has some. Only what
        // announces them doesn't wait.
        let next = out.clone();
        let drag = thread::spawn(move || {
            next.record(FILES, &[0, KEPT_FOLDER]);
            next.transfer(packet(DRAG), &[2]);
        });
        thread::sleep(Duration::from_millis(50));
        assert!(!drag.is_finished());
        out.record(FILES, b"\x01a.txt");
        thread::spawn(move || out.write_loop(&socket));
        for (kind, len) in [
            (FILES, 6),
            (DRAG, CHUNK),
            (DRAG, CHUNK),
            (FILES, 2),
            (DRAG, 1),
        ] {
            let mut head = Header::default().bytes();
            peer.read_exact(&mut head).unwrap();
            assert_eq!(head[..4], kind);
            peer.read_exact(&mut vec![0; len]).unwrap();
        }
        drag.join().unwrap();
    }
    #[test]
    fn bounded_priority() {
        let mut q = Queue::default();
        let packet = |kind| Header {
            kind,
            ..Default::default()
        };
        assert!(q.push(packet(CLIP), vec![1; 10]));
        assert!(!q.push(packet(CLIP), vec![1; 10]));
        assert!(q.push(packet(VIDEO), vec![2; 10]));
        assert!(q.push(packet(AUDIO), vec![3; 10]));
        for k in [AUDIO, VIDEO, CLIP] {
            assert_eq!(q.next().unwrap().h.kind, k);
        }
        q.bytes = 2 * VIDEO_LIMIT;
        assert!(!q.push(packet(VIDEO), vec![1]));
    }
    #[test]
    fn only_the_last_title_matters() {
        let mut q = Queue::default();
        let title = Header {
            kind: TITLE,
            ..Default::default()
        };
        for i in 0..1000 {
            assert!(q.push(title, format!("Working {i}").into()));
        }
        assert!(q.push(title, vec![]));
        assert_eq!((q.items.len(), q.bytes), (1, 11));
        assert_eq!(q.next().unwrap().data, b"Working 999");
        // The viewer knows that one.
        assert!(q.push(title, b"Working 999".into()));
        assert!(q.next().is_none());
        assert!(q.push(title, b"Done".into()));
        assert_eq!(q.next().unwrap().data, b"Done");
    }
}
