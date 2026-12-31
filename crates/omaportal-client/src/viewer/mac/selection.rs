//! Follows a clipboard that counts its changes, without reading it.
//!
//! Pasting has to give whatever was copied last, on either computer. What was
//! copied on the other one gets an extra format naming that computer. Every
//! mirror of it then knows that its clipboard still has the original, along with
//! the formatting that a transfer would lose.
use super::clipboard::{self, Board, CONCEALED};
use crate::viewer::clipboard::{Content, Newest};
use anyhow::Result;
use std::{
    fmt::Write,
    sync::{Arc, Mutex, MutexGuard},
};

fn on_this_computer(formats: &[String]) -> Newest {
    let has = |name: &str| formats.iter().any(|format| format == name);
    if formats.is_empty() {
        return Newest::Nowhere;
    }
    Newest::Here {
        kind: clipboard::best(has),
        concealed: CONCEALED.iter().any(|name| has(name)),
    }
}
/// Names of formats have letters, digits, dots and hyphens.
fn mark(machine: &str) -> String {
    let mut mark = String::from("io.github.unayung.omaportal.machine.");
    for byte in machine.bytes() {
        if byte.is_ascii_alphanumeric() {
            mark.push(byte.into());
        } else {
            let _ = write!(mark, "-{byte:02x}");
        }
    }
    mark
}

#[derive(Default)]
struct Shared {
    // What the system counts, and what we saw of it.
    seen: i64,
    changes: u64,
    newest: Newest,
    // What there is without the other computer.
    copy: Newest,
}

/// The clipboard of the computer that this viewer runs on.
pub struct Selection {
    shared: Mutex<Shared>,
    mark: String,
    // Some tests have none.
    board: Option<Board>,
}
impl Selection {
    pub fn open(machine: &str) -> Option<Arc<Self>> {
        let everybodys = crate::viewer::display::on_desktop().then(Board::everybodys)?;
        Some(Arc::new(Self::on(everybodys, machine)))
    }
    fn on(board: Board, machine: &str) -> Self {
        Self {
            shared: Mutex::default(),
            mark: mark(machine),
            board: Some(board),
        }
    }
    // Nothing tells about changes, but to ask costs next to nothing.
    fn shared(&self) -> MutexGuard<'_, Shared> {
        let mut shared = self.shared.lock().unwrap();
        if let Some(board) = &self.board {
            let now = board.changes();
            if now != shared.seen {
                let formats = board.formats();
                shared.seen = now;
                shared.changes += 1;
                shared.copy = on_this_computer(&formats);
                shared.newest = if formats.contains(&self.mark) {
                    Newest::There
                } else {
                    shared.copy
                };
            }
        }
        shared
    }
    /// The newest copy, and a number that grows with every change on this computer.
    pub fn newest(&self) -> (u64, Newest) {
        let shared = self.shared();
        (shared.changes, shared.newest)
    }
    /// Something was copied on the other computer. This one may get it later, or
    /// never. Returns the last change here before that.
    pub fn kept(&self) -> u64 {
        let mut shared = self.shared();
        shared.newest = Newest::There;
        shared.changes
    }
    /// The other computer has nothing at all, perhaps since it was restarted.
    pub fn lost(&self) {
        let mut shared = self.shared();
        if shared.newest == Newest::There {
            shared.newest = shared.copy;
        }
    }
    /// Whether the newest copy came from a third computer a moment ago. Nothing here
    /// tells when it came.
    pub fn has_just_come(&self) -> bool {
        false
    }
    /// Offer what was copied there to apps here, unless something else was copied
    /// here since.
    pub fn publish(&self, content: &Content, since: u64) -> Result<()> {
        let mut shared = self.shared();
        if since != shared.changes && matches!(shared.newest, Newest::Here { .. }) {
            return Ok(());
        }
        shared.newest = Newest::There;
        if let Some(board) = &self.board {
            board.write(content, &self.mark)?;
        }
        Ok(())
    }
    /// The system keeps what was copied, whoever ends.
    pub fn hand_over(&self) {}
}

#[cfg(test)]
impl Selection {
    pub fn without_desktop() -> Arc<Self> {
        Arc::new(Self {
            shared: Mutex::default(),
            mark: String::new(),
            board: None,
        })
    }
    pub fn changed(&self, newest: Newest) {
        let mut shared = self.shared();
        shared.changes += 1;
        shared.newest = newest;
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "takes the clipboard away from whoever uses this computer"
)]
fn a_late_copy_of_the_other_computer_never_replaces_a_newer_one() -> Result<()> {
    let text = Newest::Here {
        kind: Some(b'T'),
        concealed: false,
    };
    let selection = Selection::on(Board::private(), "studio");
    let somebody = |text| {
        let board = selection.board.as_ref().unwrap();
        board.write(&Content::Text(text), "")
    };
    let pasted = || selection.board.as_ref().unwrap().read().unwrap();
    assert_eq!(selection.newest().1, Newest::Nowhere);
    let since = selection.kept();
    assert_eq!(selection.newest().1, Newest::There);
    somebody("mine")?;
    selection.publish(&Content::Text("late"), since)?;
    assert_eq!((selection.newest().1, pasted()), (text, b"Tmine".to_vec()));
    // The next one is on its way before anybody saw the first.
    let since = selection.kept();
    selection.publish(&Content::Text("new"), since)?;
    selection.publish(&Content::Text("newer"), since)?;
    assert_eq!(
        (selection.newest().1, pasted()),
        (Newest::There, b"Tnewer".to_vec())
    );
    // Nothing is left there but this copy.
    selection.lost();
    assert_eq!(selection.newest().1, text);
    let (before, _) = selection.newest();
    somebody("again")?;
    assert_eq!(selection.newest(), (before + 1, text));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn knows_the_newest_copy_by_its_formats() {
    let formats = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    let here = |kind, concealed| Newest::Here { kind, concealed };
    for (list, expected) in [
        (&[][..], Newest::Nowhere),
        (
            &["public.utf8-plain-text", "NSStringPboardType"],
            here(Some(b'T'), false),
        ),
        (
            &["public.html", "public.utf8-plain-text", "public.tiff"],
            here(Some(b'I'), false),
        ),
        (
            &["public.utf8-plain-text", "public.file-url"],
            here(Some(b'F'), false),
        ),
        (
            &["public.utf8-plain-text", CONCEALED[0]],
            here(Some(b'T'), true),
        ),
        (&["com.adobe.pdf"], here(None, false)),
    ] {
        assert_eq!(on_this_computer(&formats(list)), expected, "{list:?}");
    }
    assert_ne!(mark("me@mini"), mark("me-mini"));
    assert_eq!(mark("a.b"), "io.github.unayung.omaportal.machine.a-2eb");
}
