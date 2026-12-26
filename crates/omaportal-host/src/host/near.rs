//! Lines to other processes of this program. Nobody else who uses this computer gets one.
#[cfg_attr(unix, path = "near/unix.rs")]
#[cfg_attr(windows, path = "near/windows.rs")]
mod system;
pub use system::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        thread,
        time::Duration,
    };

    #[test]
    fn a_worker_finds_the_door_of_its_bridge() {
        let door = Door::open().unwrap();
        let sign = door.sign().to_str().unwrap().to_owned();
        let worker = thread::spawn(move || {
            let mut line = knock(&sign).unwrap();
            line.write_all(b"here").unwrap();
            // The door is gone as soon as somebody came in.
            assert_eq!(line.read(&mut [0]).unwrap(), 1);
            knock(&sign).is_err()
        });
        let mut line = door.wait(Duration::from_secs(5)).unwrap();
        let mut said = [0; 4];
        line.read_exact(&mut said).unwrap();
        assert_eq!(&said, b"here");
        line.write_all(b"1").unwrap();
        assert!(worker.join().unwrap());
        let nobody = Door::open().unwrap().wait(Duration::from_millis(20));
        assert!(nobody.unwrap_err().to_string().contains("timed out"));
    }
}
