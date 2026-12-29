//! Compressed pictures the way VideoToolbox wants them: each unit after its length,
//! and the parameter sets apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    H264 = 0,
    Hevc = 1,
}

/// The units between start codes.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= data.len() {
        match data[i..i + 3] {
            [0, 0, 1] => {
                starts.push(i + 3);
                i += 3;
            }
            [_, _, last] if last > 1 => i += 3,
            _ => i += 1,
        }
    }
    let ends = starts
        .iter()
        .skip(1)
        .map(|next| next - 3)
        .chain([data.len()]);
    let unit = |(start, end): (&usize, usize)| {
        let unit = &data[*start..end];
        // A longer start code begins with another zero, and no unit ends with one.
        &unit[..unit
            .iter()
            .rposition(|b| *b != 0)
            .map_or(0, |last| last + 1)]
    };
    starts
        .iter()
        .zip(ends)
        .map(unit)
        .filter(|unit| !unit.is_empty())
        .collect()
}

#[derive(Default)]
pub struct Packer {
    codec: Option<Codec>,
    sets: Vec<Vec<u8>>,
}
impl Packer {
    /// The picture, and the parameter sets in front if there are new ones: the codec,
    /// then each set after its length.
    pub fn pack(&mut self, data: &[u8]) -> (Option<Vec<u8>>, Vec<u8>) {
        let units = units(data);
        // Every encoder starts with parameter sets, and no H.264 unit looks like those
        // of HEVC.
        match units.first() {
            Some([0x40 | 0x42 | 0x46, 1, ..]) => self.codec = Some(Codec::Hevc),
            Some([kind, ..]) if matches!(kind & 31, 7 | 9) => self.codec = Some(Codec::H264),
            _ => {}
        }
        let codec = self.codec.unwrap_or(Codec::H264);
        let (mut sets, mut picture) = (vec![], Vec::with_capacity(data.len() + 16));
        for unit in units {
            let (set, delimiter) = match codec {
                Codec::H264 => (matches!(unit[0] & 31, 7 | 8), unit[0] & 31 == 9),
                Codec::Hevc => {
                    let kind = unit[0] >> 1 & 63;
                    (matches!(kind, 32..=34), kind == 35)
                }
            };
            if set {
                sets.push(unit.to_vec());
            } else if !delimiter {
                append(&mut picture, unit);
            }
        }
        let new = !sets.is_empty() && sets != self.sets;
        let format = new.then(|| {
            let mut format = vec![codec as u8];
            sets.iter().for_each(|set| append(&mut format, set));
            self.sets = sets;
            format
        });
        (format, picture)
    }
}

fn append(to: &mut Vec<u8>, unit: &[u8]) {
    to.extend_from_slice(&(unit.len() as u32).to_be_bytes());
    to.extend_from_slice(unit);
}

#[test]
fn units_and_parameter_sets() {
    let mut packer = Packer::default();
    let first = [
        0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x68, 8, 0, 0, 1, 0x65, 0, 0, 3, 1, 7,
    ];
    let (format, picture) = packer.pack(&first);
    assert_eq!(
        format.unwrap(),
        [0, 0, 0, 0, 2, 0x67, 9, 0, 0, 0, 2, 0x68, 8]
    );
    assert_eq!(picture, [0, 0, 0, 6, 0x65, 0, 0, 3, 1, 7]);
    // The same sets again are no news.
    assert_eq!(packer.pack(&first).0, None);
    assert_eq!(
        packer.pack(&[0, 0, 1, 0x41, 5]),
        (None, vec![0, 0, 0, 2, 0x41, 5])
    );
    let hevc = [
        0, 0, 1, 0x40, 1, 1, 0, 0, 1, 0x42, 1, 2, 0, 0, 1, 0x44, 1, 3, 0, 0, 1, 0x26, 1, 4,
    ];
    let (format, picture) = packer.pack(&hevc);
    assert_eq!(format.unwrap()[..8], [1, 0, 0, 0, 3, 0x40, 1, 1]);
    assert_eq!(picture, [0, 0, 0, 3, 0x26, 1, 4]);
}
