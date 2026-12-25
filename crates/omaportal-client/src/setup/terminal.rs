//! What the user sees of it, and other programs that take a while.
use crate::settings;
use anyhow::{Context, Result, bail};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, IsTerminal, Read, Write},
    path::PathBuf,
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

fn read() -> Option<String> {
    let _ = io::stdout().flush();
    let mut answer = String::new();
    match io::stdin().read_line(&mut answer) {
        Ok(1..) => Some(answer.trim().to_owned()),
        // The next line would go on behind the question.
        _ => {
            println!();
            None
        }
    }
}

/// Repeats a question until there is an answer.
pub fn ask(question: &str) -> Result<String> {
    loop {
        print!("{question}");
        match read() {
            Some(answer) if answer.is_empty() => {}
            Some(answer) => return Ok(answer),
            None => bail!("Stopped. Run the same command to go on."),
        }
    }
}

/// A question without an answer means no, for example in a script.
pub fn agree(question: &str) -> bool {
    print!("{question} [Y/n] ");
    read().is_some_and(|answer| matches!(answer.to_lowercase().as_str(), "" | "y" | "yes"))
}

/// Whether anybody can answer.
pub fn attended() -> bool {
    io::stdin().is_terminal()
}

/// Lets some time pass. Tests are in a hurry.
pub fn pause(seconds: u64) {
    let hurry = env::var_os("OMAPORTAL_HURRY").is_some();
    thread::sleep(match hurry {
        true => Duration::from_millis(10),
        false => Duration::from_secs(seconds),
    });
}

static STOPPED: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: libc::c_int) {
    STOPPED.store(true, Ordering::Relaxed);
}

/// Looks again and again until it is so. Ctrl+C ends only the waiting, so that the
/// rest can still be done. The words that say so appear once that is true.
pub fn wait_until(words: &str, mut so: impl FnMut() -> Result<bool>) -> Result<bool> {
    STOPPED.store(false, Ordering::Relaxed);
    let handler: extern "C" fn(libc::c_int) = stop;
    // SAFETY: The handler only sets a flag.
    let before = unsafe { libc::signal(libc::SIGINT, handler as libc::sighandler_t) };
    println!("{words}");
    let result = loop {
        for _ in 0..3 {
            if !STOPPED.load(Ordering::Relaxed) {
                pause(1);
            }
        }
        // It also ends an ssh that is at work.
        let answer = so();
        if STOPPED.load(Ordering::Relaxed) {
            println!();
            break Ok(false);
        }
        match answer {
            Ok(false) => {}
            done => break done,
        }
    };
    // SAFETY: As it was.
    unsafe { libc::signal(libc::SIGINT, before) };
    result
}

/// The last line of a long story. The whole story goes to a log.
pub struct Progress {
    label: String,
    pub path: PathBuf,
    log: fs::File,
    live: bool,
}
impl Progress {
    pub fn new(label: String) -> Result<Self> {
        let path = settings::cache().join("omaportal/setup.log");
        let folder = path.parent().unwrap();
        fs::create_dir_all(folder)
            .and_then(|()| fs::File::options().create(true).append(true).open(&path))
            .with_context(|| format!("Could not write {}", path.display()))
            .map(|log| {
                let live = io::stdout().is_terminal();
                if !live {
                    println!("{label}…");
                }
                Self {
                    label,
                    path,
                    log,
                    live,
                }
            })
    }

    pub fn line(&mut self, text: &str) {
        let _ = writeln!(self.log, "{text}");
        if self.live && !text.is_empty() && !text.contains(char::is_control) {
            // The terminal cuts it off at its edge instead of starting another line.
            print!("\r\x1b[K\x1b[?7l{}: {text}\x1b[?7h", self.label);
            let _ = io::stdout().flush();
        }
    }
}
impl Drop for Progress {
    fn drop(&mut self) {
        if self.live {
            print!("\r\x1b[K");
            let _ = io::stdout().flush();
        }
    }
}

/// What a program left behind.
pub struct Said {
    pub status: ExitStatus,
    pub out: Vec<u8>,
    /// Its standard error, without empty lines.
    pub lines: Vec<String>,
}
impl Said {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }

    pub fn last(&self) -> &str {
        self.lines.last().map_or("", String::as_str)
    }

    /// The end of what it said about a failure.
    pub fn reason(&self) -> String {
        let start = self.lines.len().saturating_sub(12);
        match self.lines[start..].join("\n") {
            nothing if nothing.is_empty() => format!("It stopped with {}.", self.status),
            lines => lines,
        }
    }
}

/// Runs a program with this input and hears every line that it says meanwhile.
pub fn converse(
    command: &mut Command,
    mut input: impl Read + Send,
    mut hear: impl FnMut(&str),
) -> io::Result<Said> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let (out, lines) = thread::scope(|scope| {
        // If it doesn't listen any more, it says why.
        scope.spawn(move || {
            let _ = io::copy(&mut input, &mut stdin);
        });
        let out = scope.spawn(move || {
            let mut out = vec![];
            stdout.read_to_end(&mut out).map(|_| out)
        });
        let mut lines = vec![];
        for line in stderr.split(b'\n') {
            let line = String::from_utf8_lossy(&line?).trim_end().to_owned();
            hear(&line);
            if !line.is_empty() {
                lines.push(line);
            }
        }
        Ok::<_, io::Error>((out.join().unwrap()?, lines))
    })?;
    let status = child.wait()?;
    Ok(Said { status, out, lines })
}

/// What a program says that needs nobody's answer.
pub fn hear(command: &mut Command) -> io::Result<Said> {
    converse(command, io::empty(), |_| {})
}

#[test]
fn converses_with_programs() -> Result<()> {
    let mut lines = vec![];
    let mut shell = Command::new("sh");
    shell.args(["-c", "echo one >&2; echo >&2; wc -c; echo two >&2; exit 3"]);
    // More than any pipe holds.
    let input = vec![0; 1 << 20];
    let said = converse(&mut shell, input.as_slice(), |line| {
        lines.push(line.to_owned())
    })?;
    assert_eq!(
        (said.status.code(), said.text().trim()),
        (Some(3), "1048576")
    );
    assert_eq!(
        (lines.as_slice(), said.reason().as_str()),
        (["one", "", "two"].map(str::to_owned).as_slice(), "one\ntwo")
    );
    assert_eq!(said.last(), "two");
    // It doesn't have to listen.
    let said = converse(&mut Command::new("true"), input.as_slice(), |_| {})?;
    assert!(said.status.success() && said.lines.is_empty());
    assert!(
        hear(&mut Command::new("false"))?
            .reason()
            .contains("exit status: 1")
    );
    Ok(())
}
