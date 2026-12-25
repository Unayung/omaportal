mod clock;
mod doctor;
mod helper;
mod manager;
mod setup;
mod viewer;

use omaportal_proto::{protocol, quic};
use omaportal_session::{connection, settings, trouble, versions};

const USAGE: &str = "\
Usage: omaportal [--machine HOST] [COMMAND] [OPTIONS]

Opens the apps and the desktop of another computer in windows of this one.

Open something:
  launcher       find an app, a window or a desktop on any of your computers
  app NAME       open an app, such as omaportal app mail
  desktop        show the whole desktop, which is also what happens without a command
  pick           choose one of the windows that are open over there
  list           print these windows and their numbers
  window NUMBER  open one of them

Take care of your computers:
  setup          connect another computer, step by step
  update         bring all of them to the same version
  share          let others open the windows of this computer
  doctor HOST    find out why a connection doesn't work
  unlock ensure  unlock a Mac. unlock stop locks it again
  manager        keep the connections ready in the background

Options for everything that opens:
  --view-only          only watch
  --mute               start without sound
  --no-clipboard       keep both clipboards apart
  --no-resize          leave the size of the window over there as it is
  --sharp              show colored text as crisp as over there
  --keyboard           show a keyboard to click on
  --mbps N             use up to N megabits per second, 20 unless you say otherwise
  --cursor-percent N   change the size of the pointer
  --virtual            for a desktop: add a screen in the size of the window
  --size WxH           for a desktop: use this size
  --window             for a desktop: don't start in fullscreen

HOST is a computer that you have saved, or anything that ssh takes. Most commands say
more with --help after them.";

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
        _ if args.iter().any(|a| a == "-h" || a == "--help") => {
            println!("{USAGE}");
            return Ok(());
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
