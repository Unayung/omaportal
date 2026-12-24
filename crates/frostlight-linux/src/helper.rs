//! Programs that run for a while, and what they say when something is wrong.
use std::{
    io::{self, BufRead, BufReader},
    process::{Child, ChildStderr},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// The exit code of a process that ended by itself.
pub fn reap_within(mut child: Child, timeout: Duration) -> io::Result<Option<i32>> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(status.code());
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    child.wait()?;
    Ok(None)
}

/// What a program says on stderr. A talkative one never has to wait.
pub struct Said {
    text: Arc<Mutex<String>>,
    listener: JoinHandle<()>,
}

impl Said {
    pub fn listen(stderr: ChildStderr, echo: bool) -> Self {
        let text = Arc::<Mutex<String>>::default();
        let heard = text.clone();
        let listener = thread::spawn(move || {
            for line in BufReader::new(stderr)
                .split(b'\n')
                .map_while(io::Result::ok)
            {
                let line = String::from_utf8_lossy(&line);
                if echo {
                    eprintln!("{line}");
                }
                let mut heard = heard.lock().unwrap();
                // The reason comes last, or in the first lines of a banner.
                if heard.len() + line.len() < 16 * 1024 {
                    heard.push_str(&line);
                    heard.push('\n');
                }
            }
        });
        Self { text, listener }
    }

    /// Everything it said, once it has ended.
    pub fn text(&self) -> String {
        // Its own helpers may still hold the pipe.
        for _ in 0..20 {
            if self.listener.is_finished() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        self.text.lock().unwrap().clone()
    }
}
