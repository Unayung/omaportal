pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
use std::{io, net::Shutdown, path::Path};
pub use tokio::net::{UnixStream as AsyncStream, unix::OwnedWriteHalf};

pub fn pair() -> io::Result<(Stream, Stream)> {
    Stream::pair()
}

pub fn connect(path: impl AsRef<Path>) -> io::Result<Stream> {
    Stream::connect(path)
}

/// Ends a line. The other end still hears everything that was said.
pub fn hang_up(line: &Stream, _: impl FnMut() -> bool) {
    let _ = line.shutdown(Shutdown::Both);
}
