//! One window or desktop of another computer.
use crate::{
    ssh::{self, Machine},
    video::Packer,
};
use anyhow::{Context, Result, bail, ensure};
use omaportal_proto::{
    local::{self, Stream},
    protocol::{Abilities, Command, HEVC, line, wire::*},
    quic::{self, Caller, ConnectOutcome},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

/// What happens in a session, in the numbers of omaportal.h.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    /// The last one, with the reason unless it ended as it should.
    Ended = 0,
    /// Width, height, whether input is allowed, and quic or ssh.
    Connected = 1,
    Format = 2,
    Frame = 3,
    Cursor = 4,
    Audio = 5,
    Able = 6,
    Caret = 7,
    Blocked = 8,
    Child = 9,
    Clip = 10,
    /// Microseconds until the host's answer to a ping, as the time.
    Pulse = 11,
}
#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    pub kind: Kind,
    pub id: u64,
    pub geometry: u64,
    pub time: u64,
    pub data: &'a [u8],
}

enum Order {
    Ack(u64, u64),
    Input(u64, Command),
}
pub struct Session {
    orders: Sender<Order>,
    inbox: Mutex<Option<Receiver<Order>>>,
    line: Mutex<Option<Stream>>,
    closed: AtomicBool,
    /// The last ping, the last answer, and when the last ping left.
    pings: (AtomicU64, AtomicU64),
    left: Mutex<Instant>,
}
impl Default for Session {
    fn default() -> Self {
        let (orders, inbox) = channel();
        Self {
            orders,
            inbox: Mutex::new(Some(inbox)),
            line: Mutex::default(),
            closed: AtomicBool::default(),
            pings: Default::default(),
            left: Mutex::new(Instant::now()),
        }
    }
}
impl Session {
    pub fn ack(&self, id: u64, decode_us: u64) {
        let _ = self.orders.send(Order::Ack(id, decode_us));
    }
    pub fn input(&self, geometry: u64, command: &str) -> Result<()> {
        let _ = self.orders.send(Order::Input(geometry, command.parse()?));
        Ok(())
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(line) = &*self.line.lock().unwrap() {
            local::hang_up(line, || false);
        }
    }

    /// Goes on until either side ends it.
    pub fn run(&self, machine: &Machine, request: &str, tell: impl Fn(Event)) {
        let result = self.stream(machine, request, &tell);
        self.close_line();
        let why = match result {
            _ if self.closed.load(Ordering::Acquire) => String::new(),
            Err(e) if e.is::<std::io::Error>() => "The connection was lost".into(),
            Err(e) => format!("{e:#}"),
            Ok(()) => String::new(),
        };
        tell(plain(Kind::Ended, why.as_bytes()));
    }
    fn close_line(&self) {
        if let Some(line) = self.line.lock().unwrap().take() {
            local::hang_up(&line, || false);
        }
    }

    fn stream(&self, machine: &Machine, request: &str, tell: &impl Fn(Event)) -> Result<()> {
        let (stream, way) = connect(machine, request)?;
        *self.line.lock().unwrap() = Some(stream.try_clone()?);
        ensure!(!self.closed.load(Ordering::Acquire));
        let mut reader = BufReader::with_capacity(1 << 17, stream.try_clone()?);
        let greeting = greeting(&mut reader)?;
        tell(plain(
            Kind::Connected,
            format!("{greeting} {way}").as_bytes(),
        ));
        let inbox = self
            .inbox
            .lock()
            .unwrap()
            .take()
            .context("It has begun already")?;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = self.write(&stream, inbox);
                local::hang_up(&stream, || false);
            });
            let result = self.read(&mut reader, tell);
            local::hang_up(&stream, || false);
            result
        })
    }

    fn write(&self, mut stream: &Stream, inbox: Receiver<Order>) -> Result<()> {
        let mut next = Instant::now();
        let mut kept = None;
        loop {
            if Instant::now() >= next {
                let id = self.pings.0.fetch_add(1, Ordering::AcqRel) + 1;
                let answered = self.pings.1.load(Ordering::Acquire);
                ensure!(id - answered <= 8, "It doesn't answer anymore");
                *self.left.lock().unwrap() = Instant::now();
                writeln!(stream, "PING {id}")?;
                next += Duration::from_secs(1);
            }
            let order = match kept.take() {
                Some(order) => order,
                None => match inbox.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(order) => order,
                    Err(RecvTimeoutError::Timeout) => {
                        // The reader ends first if the host does.
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                },
            };
            match order {
                Order::Ack(id, us) => writeln!(stream, "A {id} {us}")?,
                Order::Input(geometry, command) => {
                    // Only the last place of a pointer counts if several wait.
                    if matches!(command, Command::Move(..))
                        && let Ok(after) = inbox.try_recv()
                    {
                        let newer =
                            matches!(after, Order::Input(g, Command::Move(..)) if g == geometry);
                        kept = Some(after);
                        if newer {
                            continue;
                        }
                    }
                    writeln!(stream, "I {geometry} {command}")?;
                }
            }
        }
    }

    fn read(&self, r: &mut impl BufRead, tell: &impl Fn(Event)) -> Result<()> {
        let (mut video, mut cursor, mut bulk) = (
            Assembly::default(),
            Assembly::default(),
            Assembly::default(),
        );
        let mut packer = Packer::default();
        let mut last = 0;
        loop {
            let h = Header::read(r)?;
            match h.kind {
                VIDEO => {
                    ensure!(h.id == last + 1, "Out-of-order frame");
                    if video.push(h, r)? {
                        last = h.id;
                        let (format, picture) = packer.pack(&video.finish(h.id)?);
                        if let Some(format) = format {
                            tell(event(&h, Kind::Format, &format));
                        }
                        tell(event(&h, Kind::Frame, &picture));
                    }
                }
                CURSOR => {
                    if cursor.push(h, r)? {
                        tell(event(&h, Kind::Cursor, &cursor.finish(h.id)?));
                    }
                }
                CLIP | DRAG => {
                    if bulk.push(h, r)? {
                        let data = bulk.finish(h.id)?;
                        if h.kind == CLIP {
                            tell(event(&h, Kind::Clip, &data));
                        }
                    }
                }
                PONG => {
                    self.pings.1.store(h.id, Ordering::Release);
                    if h.id == self.pings.0.load(Ordering::Acquire) {
                        let time = self.left.lock().unwrap().elapsed().as_micros() as u64;
                        tell(Event {
                            time,
                            ..event(&h, Kind::Pulse, &[])
                        });
                    }
                }
                ERROR => {
                    let text = inline(r, h)?;
                    bail!(reason(&String::from_utf8_lossy(&text)));
                }
                END => return Ok(()),
                NAK => {}
                kind => {
                    let data = inline(r, h)?;
                    let known = match kind {
                        AUDIO => Kind::Audio,
                        ABLE => {
                            let host = Abilities::parse(&String::from_utf8_lossy(&data));
                            if host.has(Abilities::HEVC) {
                                let _ = self.orders.send(Order::Input(0, Command::Picture(HEVC)));
                            }
                            Kind::Able
                        }
                        CARET => Kind::Caret,
                        BLOCKED => Kind::Blocked,
                        CHILD_WINDOW => Kind::Child,
                        _ => continue,
                    };
                    tell(event(&h, known, &data));
                }
            }
        }
    }
}

fn event<'a>(h: &Header, kind: Kind, data: &'a [u8]) -> Event<'a> {
    Event {
        kind,
        id: h.id,
        geometry: h.geometry,
        time: h.time_us,
        data,
    }
}

fn plain(kind: Kind, data: &[u8]) -> Event<'_> {
    Event {
        kind,
        id: 0,
        geometry: 0,
        time: 0,
        data,
    }
}

fn inline(r: &mut impl Read, h: Header) -> Result<Vec<u8>> {
    ensure!(h.offset == 0 && h.len == h.total, "Invalid record");
    let mut data = vec![0; h.len];
    r.read_exact(&mut data)?;
    Ok(data)
}

/// The host's words without the code in front.
fn reason(text: &str) -> String {
    let text = text.trim();
    let words = text.split_once(' ').map_or(text, |(_, detail)| detail);
    words.replace(char::is_control, " ")
}

/// Over QUIC if that gets through, or else over SSH.
fn connect(machine: &Machine, request: &str) -> Result<(Stream, &'static str)> {
    let over_ssh = || {
        Ok((
            ssh::stream(machine, &format!("wire2 control {request}"))?,
            "ssh",
        ))
    };
    let Ok(caller) = Caller::new() else {
        return over_ssh();
    };
    let (place, known) = channel();
    let _ = place.send(machine.places());
    let caller = caller.knowing(known);
    let stream = ssh::stream(
        machine,
        &format!("{} wire2 control {request}", caller.prefix()?),
    )?;
    match quic::connect(caller, stream)? {
        ConnectOutcome::Quic(stream) => Ok((stream, "quic")),
        ConnectOutcome::Fallback(stream) | ConnectOutcome::Silence(stream) => Ok((stream, "ssh")),
        ConnectOutcome::NonQuic(line, _) => match line.strip_prefix("FAIL2 ") {
            Some(error) => bail!(reason(error)),
            None if line.is_empty() => bail!("Omaportal didn't start there"),
            None => over_ssh(),
        },
    }
}

/// "width height allowed". An app says which window it is first.
fn greeting(reader: &mut impl BufRead) -> Result<String> {
    let mut text = String::new();
    for _ in 0..2 {
        line(reader, &mut text)?;
        if let Some(error) = text.strip_prefix("FAIL2 ") {
            bail!(reason(error));
        }
        ensure!(
            text != "CHOOSE",
            "It has several windows. Choose one of them."
        );
        if let Some(rest) = text.strip_prefix("PORTAL2 ") {
            let fields: Vec<&str> = rest.split(' ').take(3).collect();
            ensure!(fields.len() == 3 && fields.iter().all(|f| f.parse::<u16>().is_ok()));
            return Ok(fields.join(" "));
        }
        ensure!(text.starts_with("TARGET"), "Unexpected answer");
    }
    bail!("Unexpected answer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greetings() {
        let read = |text: &str| greeting(&mut text.as_bytes()).map_err(|e| e.to_string());
        assert_eq!(
            read("PORTAL2 1280 720 1 640 360 0\n").unwrap(),
            "1280 720 1"
        );
        assert_eq!(
            read("TARGET\t1\t2\tA\tB\nPORTAL2 2 2 0 1 1 0\n").unwrap(),
            "2 2 0"
        );
        assert_eq!(
            read("FAIL2 locked It is locked\n").unwrap_err(),
            "It is locked"
        );
        assert!(read("CHOOSE\n").unwrap_err().contains("several"));
        assert!(read("Welcome!\n").is_err());
    }

    #[test]
    fn only_the_last_move_counts() -> Result<()> {
        let session = Session::default();
        for command in ["M 1 1 0 0", "M 2 2 0 0", "B 0 1 1 0", "M 3 3 0 0"] {
            session.input(7, command)?;
        }
        assert!(session.input(7, "nonsense").is_err());
        session.ack(4, 90);
        let (ours, theirs) = local::pair()?;
        let inbox = session.inbox.lock().unwrap().take().unwrap();
        let mut said = BufReader::new(theirs).lines();
        std::thread::scope(|scope| {
            scope.spawn(|| session.write(&ours, inbox));
            for expected in [
                "PING 1",
                "I 7 M 2 2 0 0",
                "I 7 B 0 1 1 0",
                "I 7 M 3 3 0 0",
                "A 4 90",
            ] {
                assert_eq!(said.next().unwrap().unwrap(), expected);
            }
            local::hang_up(&ours, || false);
        });
        Ok(())
    }
}
