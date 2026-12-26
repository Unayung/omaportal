//! Finds the desktop that someone is logged in to. Whoever comes over SSH has a session of
//! their own without any, and only Windows can start programs in another one.
use super::super::near::{WORKER, word};
use anyhow::{Context, Result, ensure};
use std::{
    env,
    ffi::OsStr,
    io,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    ptr, slice, thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage},
            Power::{
                ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            },
            RemoteDesktop::{
                ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW,
                WTS_SESSIONSTATE_LOCK, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSINFOEXW,
                WTSQuerySessionInformationW, WTSSessionInfoEx,
            },
            TaskScheduler::{
                ITaskService, TASK_CREATE, TASK_LOGON_INTERACTIVE_TOKEN, TASK_STATE_QUEUED,
                TaskScheduler,
            },
            Threading::{CREATE_NO_WINDOW, GetCurrentProcessId},
            Variant::VARIANT,
        },
    },
    core::{BSTR, PWSTR},
};

/// Why there is nothing to see.
pub const BLIND: &str = "Nobody is logged in to Windows on that computer";
const LOCKED: &str = "Wake and unlock that computer first";

/// The desktop of someone who is logged in.
struct Session {
    user: String,
    /// Its screen is on for them, and not for anybody else.
    active: bool,
    locked: bool,
}

impl Session {
    fn of(number: u32) -> Option<Self> {
        let (mut answer, mut size) = (PWSTR::null(), 0);
        let server = Some(WTS_CURRENT_SERVER_HANDLE);
        // SAFETY: The answer is this large, and goes when everything was copied.
        unsafe {
            WTSQuerySessionInformationW(server, number, WTSSessionInfoEx, &mut answer, &mut size)
                .ok()?;
            let known = size as usize >= size_of::<WTSINFOEXW>();
            let session = known.then(|| {
                let info = answer.0.cast::<WTSINFOEXW>().read_unaligned();
                let info = info.Data.WTSInfoExLevel1;
                let end = info.UserName.iter().position(|c| *c == 0);
                let user = &info.UserName[..end.unwrap_or(info.UserName.len())];
                Self {
                    user: String::from_utf16_lossy(user),
                    active: info.SessionState == WTSActive,
                    locked: info.SessionFlags == WTS_SESSIONSTATE_LOCK as i32,
                }
            });
            WTSFreeMemory(answer.0.cast());
            session
        }
    }

    fn all() -> Vec<Self> {
        let (mut list, mut count) = (ptr::null_mut::<WTS_SESSION_INFOW>(), 0);
        let server = Some(WTS_CURRENT_SERVER_HANDLE);
        // SAFETY: There are this many, and they go when their numbers were copied.
        unsafe {
            if WTSEnumerateSessionsW(server, 0, 1, &mut list, &mut count).is_err() {
                return vec![];
            }
            let numbers: Vec<_> = slice::from_raw_parts(list, count as usize)
                .iter()
                .map(|session| session.SessionId)
                .collect();
            WTSFreeMemory(list.cast());
            numbers.into_iter().filter_map(Self::of).collect()
        }
    }
}

/// The session that this process is in. The first one belongs to Windows itself.
fn own() -> u32 {
    let mut session = 0;
    // SAFETY: It only writes that number.
    let known = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    known.map_or(0, |()| session)
}

/// Starts this program again as a part of that desktop. It goes on when the connection
/// that asked for it is gone.
pub fn launch(args: &[impl AsRef<OsStr>]) -> Result<()> {
    let program = env::current_exe()?;
    let worker = program.with_file_name(WORKER);
    // Only an installation has both.
    let program = if worker.is_file() { worker } else { program };
    if own() != 0 {
        // It would get these, too, and whoever listens to us would wait for its end.
        let (output, error) = (io::stdout().as_raw_handle(), io::stderr().as_raw_handle());
        for handle in [output, error].map(HANDLE) {
            // SAFETY: Both stay open, and nothing else here starts programs.
            let _ = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
        }
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .context("could not start Omaportal")?;
        return Ok(());
    }
    let user = env::var("USERNAME").unwrap_or_default();
    let ours = |session: &Session| session.user.eq_ignore_ascii_case(&user);
    ensure!(Session::all().iter().any(ours), BLIND);
    let words: Vec<_> = args.iter().map(|arg| quoted(arg.as_ref())).collect();
    start(&program, &words.join(" ")).context("could not start Omaportal")
}

/// Paths may have spaces. None of what we say has quotes.
fn quoted(word: &OsStr) -> String {
    let word = word.to_string_lossy();
    if word.contains(' ') {
        format!("\"{word}\"")
    } else {
        word.into()
    }
}

/// Has Windows start a program on the desktop of this user, through a task that is there for
/// a moment. Everybody who uses this computer can make tasks. Nobody can make this one first
/// and let us use it, because nobody can guess its name.
fn start(program: &Path, arguments: &str) -> Result<()> {
    let none = VARIANT::default();
    let name = BSTR::from(format!("Omaportal {}", word()?));
    let task = BSTR::from(describe(&program.to_string_lossy()));
    let logon = TASK_LOGON_INTERACTIVE_TOKEN;
    // SAFETY: COM stays until the end of this process, and everything else is only read.
    unsafe {
        CoIncrementMTAUsage()?;
        let tasks: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        tasks.Connect(&none, &none, &none, &none)?;
        let folder = tasks.GetFolder(&BSTR::from("\\"))?;
        let task = folder.RegisterTask(&name, &task, TASK_CREATE.0, &none, &none, logon, &none)?;
        let run = task.RunEx(&VARIANT::from(arguments), 0, 0, &BSTR::new());
        if let Ok(run) = &run {
            // Once the program runs, it doesn't need the task anymore.
            for _ in 0..500 {
                if run.Refresh().is_err() || run.State().is_ok_and(|now| now != TASK_STATE_QUEUED) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        folder.DeleteTask(&name, 0)?;
        run?;
    }
    Ok(())
}

/// Tasks would otherwise wait for a charger, end after three days, and come after everything
/// else.
fn describe(program: &str) -> String {
    let program = program.replace('&', "&amp;");
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Shows windows of this computer on your other ones, when they ask for it over SSH.</Description></RegistrationInfo>
<Principals><Principal id="user"><LogonType>InteractiveToken</LogonType></Principal></Principals>
<Settings>
<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
<Priority>5</Priority>
</Settings>
<Actions Context="user"><Exec><Command>{program}</Command><Arguments>$(Arg0)</Arguments></Exec></Actions>
</Task>"#
    )
}

/// Whether there is a desktop to show. While it is locked, nobody may see or do anything.
pub fn check() -> Result<()> {
    let session = Session::of(own()).filter(|_| own() != 0);
    let session = session.context(BLIND)?;
    ensure!(session.active && !session.locked, LOCKED);
    Ok(())
}

/// The screen stays on for as long as this thread.
pub fn stay_awake() {
    // SAFETY: It only changes this thread.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
}

#[test]
fn words_of_a_command() {
    let quoted = |word: &str| self::quoted(word.as_ref());
    assert_eq!(quoted("wire2"), "wire2");
    let path = r"C:\Users\First Last\door";
    assert_eq!(quoted(path), format!("\"{path}\""));
    assert!(describe(r"C:\a & b\x.exe").contains(r"<Command>C:\a &amp; b\x.exe</Command>"));
}
