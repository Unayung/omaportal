//! There is none for Windows yet, so every connection starts from nothing.
use anyhow::{Result, bail};

pub fn run() -> Result<()> {
    bail!("There is no manager on Windows yet")
}
