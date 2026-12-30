//! Puts the phone's pictures together. They are HEVC, and come in the pieces of RFC 7798.
use super::sequence::corrected;
use idevice::core_device::RtpPacket;

/// One picture as the viewer takes it.
pub struct Picture {
    pub data: Vec<u8>,
    /// It doesn't need any other.
    pub key: bool,
}

#[derive(Default)]
pub struct Frames {
    /// How much of a picture is to be seen.
    screen: (u32, u32),
    next: Option<u16>,
    time: u32,
    piece: Vec<u8>,
    data: Vec<u8>,
    key: bool,
    /// Video, sequence and picture parameter sets. The phone only sends them once.
    sets: [Vec<u8>; 3],
    /// Something is missing that later pictures build upon.
    pub broken: bool,
}
impl Frames {
    pub fn of(screen: (u32, u32)) -> Self {
        Self {
            screen,
            ..Self::default()
        }
    }

    /// The picture that this packet completes. After a loss, the next one is a key frame.
    pub fn push(&mut self, packet: &RtpPacket) -> Option<Picture> {
        let number = packet.sequence_number;
        if self.next.is_some_and(|next| next != number) || self.time != packet.timestamp {
            // Nothing is left of a picture that arrived as a whole.
            self.broken |= self.next.is_some_and(|next| next != number) || !self.data.is_empty();
            self.piece.clear();
            self.data.clear();
            self.key = false;
        }
        self.next = Some(number.wrapping_add(1));
        self.time = packet.timestamp;
        self.unpack(packet.payload);
        if !packet.marker {
            return None;
        }
        let (data, key) = (
            std::mem::take(&mut self.data),
            std::mem::take(&mut self.key),
        );
        self.broken &= !key;
        (!data.is_empty() && !self.broken).then_some(Picture { data, key })
    }

    fn unpack(&mut self, payload: &[u8]) {
        match payload {
            // Several units, each after its length.
            [first, _, rest @ ..] if kind(*first) == 48 => {
                let mut rest = rest;
                while let Some((len, more)) = rest.split_first_chunk()
                    && let Some((unit, more)) =
                        more.split_at_checked(u16::from_be_bytes(*len).into())
                {
                    self.unit(unit);
                    rest = more;
                }
            }
            // A part of one.
            [first, second, part, rest @ ..] if kind(*first) == 49 => {
                if part & 0x80 != 0 {
                    self.piece = vec![first & 0x81 | (part & 0x3f) << 1, *second];
                }
                self.piece.extend_from_slice(rest);
                if part & 0x40 != 0 {
                    let unit = std::mem::take(&mut self.piece);
                    self.unit(&unit);
                }
            }
            unit => self.unit(unit),
        }
    }

    fn unit(&mut self, unit: &[u8]) {
        let Some(kind) = unit.first().map(|first| kind(*first)) else {
            return;
        };
        if let 32..=34 = kind {
            let better = (kind == 33).then(|| corrected(unit, self.screen)).flatten();
            self.sets[usize::from(kind) - 32] = better.unwrap_or_else(|| unit.to_vec());
            return;
        }
        if (16..=21).contains(&kind) && !self.key {
            self.key = true;
            for set in &self.sets {
                append(&mut self.data, set);
            }
        }
        append(&mut self.data, unit);
    }
}

fn kind(first: u8) -> u8 {
    first >> 1 & 0x3f
}
fn append(data: &mut Vec<u8>, unit: &[u8]) {
    data.extend_from_slice(&[0, 0, 0, 1]);
    data.extend_from_slice(unit);
}

#[cfg(test)]
mod tests {
    use super::{super::sequence::FROM_A_PHONE, *};

    const SIZE: (u32, u32) = (1179, 2556);

    /// A packet as it comes from the phone.
    fn packet(number: u16, time: u8, last: bool, payload: &[u8]) -> Vec<u8> {
        let [high, low] = number.to_be_bytes();
        let start = [
            0x80,
            u8::from(last) << 7 | 100,
            high,
            low,
            0,
            0,
            0,
            time,
            0,
            0,
            0,
            9,
        ];
        [&start, payload].concat()
    }
    fn push(frames: &mut Frames, packet: Vec<u8>) -> Option<(bool, Vec<u8>)> {
        let picture = frames.push(&RtpPacket::parse(&packet).unwrap())?;
        Some((picture.key, picture.data))
    }
    /// With the sets in front, like the first picture of a phone.
    fn begin(frames: &mut Frames) -> Vec<u8> {
        let units = [&[64, 1, 7][..], FROM_A_PHONE, &[68, 1, 8]];
        let units = units.map(|unit| [&(unit.len() as u16).to_be_bytes(), unit].concat());
        let sets = [&[96, 1][..], &units.concat()].concat();
        assert!(push(frames, packet(65535, 5, false, &sets)).is_none());
        // A key frame in two parts.
        assert!(push(frames, packet(0, 5, false, &[98, 1, 0x80 | 20, 1, 2])).is_none());
        let (key, data) = push(frames, packet(1, 5, true, &[98, 1, 0x40 | 20, 3])).unwrap();
        assert!(key);
        data
    }

    #[test]
    fn a_key_frame_brings_everything_it_needs() {
        let mut frames = Frames::of(SIZE);
        let first = begin(&mut frames);
        let mut expected = vec![];
        let sequence = corrected(FROM_A_PHONE, SIZE).unwrap();
        for unit in [&[64, 1, 7][..], &sequence, &[68, 1, 8], &[40, 1, 1, 2, 3]] {
            append(&mut expected, unit);
        }
        assert_eq!(first, expected);
        let next = push(&mut frames, packet(2, 6, true, &[2, 1, 4])).unwrap();
        assert_eq!(next, (false, vec![0, 0, 0, 1, 2, 1, 4]));
        // The phone doesn't repeat them.
        let (key, again) = push(&mut frames, packet(3, 7, true, &[40, 1, 5])).unwrap();
        assert!(key && again.starts_with(&expected[..expected.len() - 9]));
    }

    #[test]
    fn nothing_builds_upon_a_gap() {
        let mut frames = Frames::of(SIZE);
        begin(&mut frames);
        // One packet is missing, and with it a part of this picture or all of another.
        assert!(push(&mut frames, packet(3, 6, true, &[2, 1, 4])).is_none());
        assert!(frames.broken);
        assert!(push(&mut frames, packet(4, 7, true, &[2, 1, 4])).is_none());
        assert!(
            push(&mut frames, packet(5, 8, true, &[40, 1, 5]))
                .unwrap()
                .0
        );
        assert!(!frames.broken);
        // The end of a picture may be missing, too.
        assert!(push(&mut frames, packet(6, 9, false, &[2, 1, 4])).is_none());
        assert!(push(&mut frames, packet(7, 10, true, &[2, 1, 4])).is_none());
        assert!(frames.broken);
    }

    #[test]
    fn nonsense_does_no_harm() {
        let mut frames = Frames::of(SIZE);
        let payloads: [&[u8]; 6] = [&[], &[96], &[96, 1, 0, 9, 1], &[98, 1], &[98, 1, 64], &[66]];
        for (number, payload) in (0..).zip(payloads) {
            push(&mut frames, packet(number, 5, number % 2 == 1, payload));
        }
    }
}
