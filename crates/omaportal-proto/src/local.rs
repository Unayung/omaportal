//! Lines between two programs of this computer, or between two threads of one.
#[cfg_attr(unix, path = "local/unix.rs")]
#[cfg_attr(windows, path = "local/windows.rs")]
mod system;
pub use system::{AsyncStream, Listener, OwnedWriteHalf, Stream, connect, hang_up, pair};

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{ErrorKind, Read, Write},
        net::Shutdown,
        time::Duration,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn both_ends_hear_each_other_until_one_hangs_up() -> std::io::Result<()> {
        let (mut ours, mut theirs) = pair()?;
        ours.write_all(b"ping")?;
        let mut said = [0; 4];
        theirs.read_exact(&mut said)?;
        assert_eq!(&said, b"ping");
        theirs.set_read_timeout(Some(Duration::from_millis(20)))?;
        let silence = theirs.read(&mut said).unwrap_err().kind();
        assert!(matches!(
            silence,
            ErrorKind::WouldBlock | ErrorKind::TimedOut
        ));
        // One direction can end before the other.
        let mut copy = ours.try_clone()?;
        ours.shutdown(Shutdown::Write)?;
        assert_eq!(theirs.read(&mut said)?, 0);
        theirs.write_all(b"pong")?;
        drop(theirs);
        copy.read_exact(&mut said)?;
        assert_eq!((&said, copy.read(&mut [0])?), (b"pong", 0));
        Ok(())
    }

    #[test]
    fn others_find_it_in_its_folder() -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("listener");
        assert!(connect(&path).is_err());
        let listener = Listener::bind(&path)?;
        let mut caller = connect(&path)?;
        let (mut answers, _) = listener.accept()?;
        answers.write_all(b"yes")?;
        let mut said = [0; 3];
        caller.read_exact(&mut said)?;
        assert_eq!(&said, b"yes");
        // Nobody listens there anymore, but the name is still taken.
        drop(listener);
        assert!(path.symlink_metadata().is_ok() && connect(&path).is_err());
        assert!(Listener::bind(&path).is_err());
        std::fs::remove_file(&path)?;
        Listener::bind(&path)?;
        Ok(())
    }

    #[test]
    fn a_runtime_can_wait_for_it() -> std::io::Result<()> {
        let (ours, mut theirs) = pair()?;
        ours.set_nonblocking(true)?;
        let echo = std::thread::spawn(move || {
            let mut all = vec![];
            theirs.read_to_end(&mut all)?;
            theirs.write_all(&all)
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        // More than fits at once.
        let sent = vec![7; 3 << 20];
        let heard = runtime.block_on(async {
            let (mut read, mut write) = AsyncStream::from_std(ours)?.into_split();
            write.write_all(&sent).await?;
            write.shutdown().await?;
            let mut heard = vec![];
            read.read_to_end(&mut heard).await?;
            std::io::Result::Ok(heard)
        })?;
        assert!(heard == sent);
        echo.join().unwrap()
    }
}
