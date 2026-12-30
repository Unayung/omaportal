//! The same as `omaportal-host`, but for an iPhone on a cable of this computer. Another
//! program can't run on the phone itself, so this one runs beside the viewer.
// Some of it is only for computers.
#[allow(dead_code)]
mod host;

use omaportal_proto::{local, protocol, quic};
use std::process::ExitCode;

fn main() -> ExitCode {
    match host::run() {
        Ok(()) => ExitCode::SUCCESS,
        // One line, which says what is wrong with the phone. The rest is for nobody.
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
