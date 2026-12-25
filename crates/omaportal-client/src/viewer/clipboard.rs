//! What is copied on one computer and pasted on the other.
use super::system::{self, selection::Selection};
use crate::trouble;
use anyhow::{Context, Result, bail};
use omaportal_session::settings::runtime;
pub use omaportal_session::transfer::{Content, extract, files, unpack};

/// Which computer has the newest copy, as far as this viewer can tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Newest {
    /// Nothing is copied on this one.
    #[default]
    Nowhere,
    /// The kind of packet it would become, if any.
    Here { kind: Option<u8>, concealed: bool },
    /// The Mac still has the original.
    There,
}

/// Takes over what was copied on the Mac, unless something was copied here
/// after the given change.
pub fn publish(packet: Vec<u8>, selection: Option<(&Selection, u64)>) -> Result<()> {
    let (&kind, data) = packet.split_first().context("Missing clipboard type")?;
    let mut staged = None;
    let content = match kind {
        b'T' => Content::Text(std::str::from_utf8(data)?),
        b'I' if data.starts_with(b"\x89PNG\r\n\x1a\n") => Content::Image(data),
        b'F' => {
            let root = runtime().context("No runtime directory")?;
            Content::Files(&staged.insert(extract(data, &root)?).files)
        }
        _ => bail!("Invalid clipboard data"),
    };
    match selection {
        Some((selection, since)) => selection.publish(&content, since)?,
        None => system::clipboard::copy(&content)?,
    }
    if let Some(batch) = staged {
        batch.keep();
    }
    Ok(())
}
pub fn notify(error: &str) {
    // Tests don't bother whoever runs them.
    if cfg!(test) || !trouble::tell("Omaportal", error) {
        eprintln!("Omaportal transfer failed: {error}");
    }
}
