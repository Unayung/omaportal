mod clock;
mod helper;
mod manager;
mod viewer;

use omaportal_proto::{protocol, quic};
use omaportal_session::{connection, settings, trouble, versions};

/// Where another program of this installation is.
pub(crate) fn sibling(name: &str) -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    settings::home().join(".local/lib/omaportal").join(name)
}

fn exec_sibling(name: &str, args: &[std::ffi::OsString]) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::os::unix::process::CommandExt;
    let path = sibling(name);
    let err = std::process::Command::new(&path).args(args).exec();
    Err(err).with_context(|| format!("Could not start {}", path.display()))
}

/// Leaves a problem where people look for it: the terminal and the log.
pub(crate) fn note_error(summary: &str) {
    let message = format!("Error: {summary}\n");
    eprint!("{message}");
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(settings::cache);
    let _ = settings::atomic_write(dir.join("omaportal.log"), message.as_bytes());
}

fn report_viewer_error(err: &anyhow::Error) {
    let summary = format!("{err:#}");
    note_error(&summary);
    let body = summary
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Run the same command in a terminal for details.");
    let _ = std::process::Command::new("notify-send")
        .args(["Omaportal could not connect", body])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn main() -> anyhow::Result<()> {
    settings::move_in();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some("doctor") => return exec_sibling("doctor", &args[1..]),
        Some("manager") => return manager::run(),
        Some(viewer::KEEPER) => return viewer::keep_clipboard(&args[1..]),
        Some(viewer::PROMPT) => viewer::ask_password(&args[1..]),
        Some("unlock") => return exec_sibling("omaportal-unlock", &args[1..]),
        Some("setup" | "update") => return exec_sibling("omaportal-setup", &args),
        Some("launcher") => return exec_sibling("omaportal-launcher", &args[1..]),
        Some("pick") if args.len() == 1 => return exec_sibling("omaportal-launcher", &["--windows".into()]),
        Some("--machine") if args.get(2).and_then(|a| a.to_str()) == Some("launcher") => {
            let mut forwarded = vec!["--machine".into(), args[1].clone()];
            forwarded.extend_from_slice(&args[3..]);
            return exec_sibling("omaportal-launcher", &forwarded);
        }
        Some("--machine") if args.get(2).and_then(|a| a.to_str()) == Some("unlock") => {
            let mut forwarded = vec!["--machine".into(), args[1].clone()];
            forwarded.extend_from_slice(&args[3..]);
            return exec_sibling("omaportal-unlock", &forwarded);
        }
        _ => {}
    }
    if let Err(err) = viewer::run() {
        report_viewer_error(&err);
        std::process::exit(1);
    }
    Ok(())
}
