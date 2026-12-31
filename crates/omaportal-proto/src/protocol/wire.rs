// The launch and reverse command lines stay text. Forward
// messages after the greeting consist of bounded, independently framed chunks.
use super::MAX_TRANSFER;
use anyhow::{Result, ensure};
use std::io::Read;

pub const CAPS: &str = "PORTAL2";
pub const CHUNK: usize = 16 * 1024;
pub const VIDEO_LIMIT: usize = 32_000_000;
pub const HEADER: usize = 44;
pub const VIDEO: [u8; 4] = *b"VID2";
pub const AUDIO: [u8; 4] = *b"AUD2";
pub const CLIP: [u8; 4] = *b"CLP2";
pub const DRAG: [u8; 4] = *b"DRG2";
pub const CURSOR: [u8; 4] = *b"CUR2";
pub const PONG: [u8; 4] = *b"PNG2";
pub const ERROR: [u8; 4] = *b"ERR2";
pub const END: [u8; 4] = *b"END2";
pub const NAK: [u8; 4] = *b"NAK2";
pub const BLOCKED: [u8; 4] = *b"blk2";
pub const CHILD_WINDOW: [u8; 4] = *b"win2";
/// The host's version and abilities, once, before the first frame.
pub const ABLE: [u8; 4] = *b"cap2";
/// The Mac's clipboard changed and its content isn't coming: one byte why, and
/// the number of that change, which a CLIP has as its time.
pub const KEPT: [u8; 4] = *b"kpt2";
pub const KEPT_HERE: u8 = 0;
pub const KEPT_TOO_LARGE: u8 = 1;
pub const KEPT_FOLDER: u8 = 2;
/// The Mac's clipboard is empty.
pub const KEPT_NOTHING: u8 = 3;
/// It was copied on another device of the same person, such as an iPhone nearby.
pub const KEPT_VISITOR: u8 = 4;
/// Something on the Mac pastes the clipboard Linux offered: the number of the
/// change on Linux.
pub const WANTED: [u8; 4] = *b"ask2";
/// Where the Mac types next: x, y, width and height as big-endian u16 in the
/// units of a pointer move. All zero if the app doesn't say.
pub const CARET: [u8; 4] = *b"car2";
/// Whether the app keeps the Mac's display on, as one byte. It starts out as no.
pub const AWAKE: [u8; 4] = *b"awk2";
/// What the mirrored window is called now, in UTF-8.
pub const TITLE: [u8; 4] = *b"ttl2";
/// Rows of the app's menus, depth first: a byte that says whether the list
/// begins or ends here, then a line for each row with its depth, state,
/// modifiers, key and title between tabs. A key is a character or # and a
/// virtual key code. Rows are numbered from 1 in the order they come.
pub const MENU: [u8; 4] = *b"mnu2";
pub const MENU_BEGIN: u8 = 1;
pub const MENU_END: u8 = 2;
pub const MENU_ENABLED: u8 = 1;
/// The row opens another menu.
pub const MENU_LEADS: u8 = 2;
pub const MENU_MARKED: u8 = 4;
/// A web address that the mirrored app opened.
pub const LINK: [u8; 4] = *b"lnk2";
/// A drag in the mirrored app holds files: how many in one byte, then the name
/// of the first. Or, after Command::DragOut, a zero and one byte why they
/// aren't coming, as in KEPT.
pub const FILES: [u8; 4] = *b"fil2";

/// Whether a record waits for the transfers before it instead of overtaking
/// them. Every Command::DragOut gets one that does, so the answers keep their
/// order.
pub fn takes_turns(kind: [u8; 4], data: &[u8]) -> bool {
    matches!(kind, CLIP | DRAG) || kind == FILES && data.first() == Some(&0)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Header {
    pub kind: [u8; 4],
    pub id: u64,
    pub time_us: u64,
    pub geometry: u64,
    pub total: usize,
    pub offset: usize,
    pub len: usize,
    pub wait_us: u32,
}
impl Header {
    pub fn bytes(self) -> [u8; HEADER] {
        let mut b = [0; HEADER];
        b[..4].copy_from_slice(&self.kind);
        b[4..8].copy_from_slice(&(self.len as u32).to_be_bytes());
        b[8..16].copy_from_slice(&self.id.to_be_bytes());
        b[16..24].copy_from_slice(&self.time_us.to_be_bytes());
        b[24..32].copy_from_slice(&self.geometry.to_be_bytes());
        b[32..36].copy_from_slice(&(self.total as u32).to_be_bytes());
        b[36..40].copy_from_slice(&(self.offset as u32).to_be_bytes());
        b[40..44].copy_from_slice(&self.wait_us.to_be_bytes());
        b
    }
    pub fn from_bytes(b: &[u8; HEADER]) -> Self {
        let small = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
        let big = |i: usize| u64::from_be_bytes(b[i..i + 8].try_into().unwrap());
        Self {
            kind: b[..4].try_into().unwrap(),
            len: small(4) as usize,
            id: big(8),
            time_us: big(16),
            geometry: big(24),
            total: small(32) as usize,
            offset: small(36) as usize,
            wait_us: small(40),
        }
    }
    pub fn read(r: &mut impl Read) -> Result<Self> {
        let mut b = [0; HEADER];
        r.read_exact(&mut b)?;
        let h = Self::from_bytes(&b);
        let max = match h.kind {
            VIDEO => VIDEO_LIMIT,
            CLIP | DRAG => MAX_TRANSFER,
            AUDIO => 1275,
            CURSOR => 16 * 128 * 128 + 12,
            ERROR => 512,
            END | NAK | PONG => 0,
            // Lowercase extensions are optional, single-chunk and skippable.
            x if x[0].is_ascii_lowercase() => CHUNK,
            _ => anyhow::bail!("Unknown mandatory record"),
        };
        ensure!(
            h.total <= max
                && (h.total > 0 || max == 0)
                && h.offset <= h.total
                && h.len == (h.total - h.offset).min(CHUNK)
                && (h.len > 0 || max == 0),
            "Invalid record size"
        );
        Ok(h)
    }
}

#[derive(Default)]
pub struct Assembly {
    first: Option<Header>,
    bytes: Vec<u8>,
}
impl Assembly {
    pub fn push(&mut self, h: Header, r: &mut impl Read) -> Result<bool> {
        ensure!(
            h.total > 0
                && h.total <= MAX_TRANSFER
                && h.len > 0
                && h.len <= CHUNK
                && h.offset == self.bytes.len()
                && h.offset + h.len <= h.total
                && h.id != 0,
            "Invalid fragment"
        );
        let first = *self.first.get_or_insert(h);
        ensure!(
            first.id == h.id
                && first.kind == h.kind
                && first.total == h.total
                && first.geometry == h.geometry
                && first.time_us == h.time_us,
            "Changed fragment metadata"
        );
        if h.offset == 0 {
            self.bytes.try_reserve_exact(h.total)?;
        }
        self.bytes.resize(h.offset + h.len, 0);
        r.read_exact(&mut self.bytes[h.offset..])?;
        Ok(self.bytes.len() == h.total)
    }
    pub fn finish(&mut self, id: u64) -> Result<Vec<u8>> {
        ensure!(
            self.first
                .is_some_and(|h| h.id == id && h.total == self.bytes.len()),
            "Incomplete transfer"
        );
        Ok(std::mem::take(self).bytes)
    }
    pub fn cancel(&mut self, id: u64) -> Result<()> {
        ensure!(self.first.is_some_and(|h| h.id == id), "Unknown transfer");
        *self = Self::default();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks() {
        let mut h = Header {
            kind: VIDEO,
            id: 5,
            time_us: 123,
            geometry: 2,
            total: CHUNK + 1,
            len: CHUNK,
            ..Default::default()
        };
        let b = h.bytes();
        assert_eq!(&b[..8], b"VID2\0\0\x40\0");
        for n in 0..HEADER {
            assert!(Header::read(&mut &b[..n]).is_err())
        }
        assert_eq!(Header::read(&mut b.as_slice()).unwrap(), h);
        let mut a = Assembly::default();
        assert!(!a.push(h, &mut vec![4; CHUNK].as_slice()).unwrap());
        assert!(a.finish(5).is_err());
        h.offset = CHUNK;
        h.len = 1;
        assert!(a.push(Header { id: 6, ..h }, &mut &[3][..]).is_err());
        assert!(a.push(h, &mut &[3][..]).unwrap());
        assert_eq!(a.finish(5).unwrap()[CHUNK], 3);
        assert!(a.cancel(5).is_err());
        for kind in [*b"BAD!", AUDIO] {
            assert!(Header::read(&mut Header { kind, ..h }.bytes().as_slice()).is_err());
        }
    }
}
