//! Windows has sockets that are in a folder, too, but Rust doesn't offer them yet. Once
//! connected, they are like those of a network.
use socket2::{Domain, SockAddr, Socket, Type};
pub use std::net::TcpStream as Stream;
use std::{
    io,
    net::{Ipv4Addr, Shutdown, TcpListener},
    path::Path,
    thread,
    time::{Duration, Instant},
};
pub use tokio::net::{TcpStream as AsyncStream, tcp::OwnedWriteHalf};

fn socket() -> io::Result<Socket> {
    Socket::new(Domain::UNIX, Type::STREAM, None)
}

pub fn connect(path: impl AsRef<Path>) -> io::Result<Stream> {
    let socket = socket()?;
    socket.connect(&SockAddr::unix(path)?)?;
    Ok(socket.into())
}

pub struct Listener(Socket);
impl Listener {
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        let socket = socket()?;
        socket.bind(&SockAddr::unix(path)?)?;
        socket.listen(128)?;
        Ok(Self(socket))
    }
    pub fn accept(&self) -> io::Result<(Stream, SockAddr)> {
        let (socket, from) = self.0.accept()?;
        Ok((socket.into(), from))
    }
    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> {
        std::iter::repeat_with(|| Ok(self.accept()?.0))
    }
    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }
    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.0.set_nonblocking(on)
    }
}

/// There are no pairs of those. And once in a few hundred times, Windows doesn't tell one end
/// of them that the other one hung up. This never leaves the computer, either.
pub fn pair() -> io::Result<(Stream, Stream)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let ours = Stream::connect(listener.local_addr()?)?;
    let theirs = loop {
        let (theirs, caller) = listener.accept()?;
        // Somebody else may have been faster.
        if caller == ours.local_addr()? {
            break theirs;
        }
    };
    ours.set_nodelay(true)?;
    theirs.set_nodelay(true)?;
    Ok((ours, theirs))
}

/// Ends a line. As long as there is anything left to hear at this end, Windows would forget
/// what the other one hasn't heard yet. So somebody has to listen until that one hangs up,
/// too, and says here when they are done.
pub fn hang_up(line: &Stream, mut done: impl FnMut() -> bool) {
    let _ = line.shutdown(Shutdown::Write);
    let patience = Instant::now() + Duration::from_millis(500);
    while !done() && Instant::now() < patience {
        thread::sleep(Duration::from_millis(5));
    }
    let _ = line.shutdown(Shutdown::Both);
}
