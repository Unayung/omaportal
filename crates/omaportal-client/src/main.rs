mod clock;
mod doctor;
mod helper;
mod manager;
mod setup;
mod viewer;

use omaportal_proto::{protocol, quic};
use omaportal_session::{connection, settings, trouble, versions};

fn exec_sibling(name: &str, args: &[std::ffi::OsString]) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::os::unix::process::CommandExt;
    let path = settings::program(name);
    let err = std::process::Command::new(&path).args(args).exec();
    Err(err).with_context(|| format!("Could not start {}", path.display()))
}

/// Leaves a problem where people look for it: the terminal and the log.
pub(crate) fn note_error(summary: &str) {
    let message = format!("Error: {summary}\n");
    eprint!("{message}");
    let dir = settings::runtime().unwrap_or_else(settings::cache);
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
    trouble::tell("Omaportal could not connect", body);
}

fn main() -> anyhow::Result<()> {
    settings::move_in();
    let args = viewer::arguments();
    match args.first().and_then(|a| a.to_str()) {
        Some("manager") => return manager::run(),
        Some(viewer::PROMPT) => viewer::ask_password(&args[1..]),
        Some("unlock") => return exec_sibling("omaportal-unlock", &args[1..]),
        Some(tool @ ("doctor" | "setup" | "update" | "share")) => {
            let done = match tool {
                "doctor" => doctor::run(&args[1..]),
                _ => setup::run(&args),
            };
            if let Err(problem) = done {
                eprintln!("{problem:#}");
                std::process::exit(1);
            }
            return Ok(());
        }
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
    if let Some(done) = viewer::chore(&args) {
        return done;
    }
    if let Err(err) = viewer::run(args) {
        report_viewer_error(&err);
        std::process::exit(1);
    }
    Ok(())
}
