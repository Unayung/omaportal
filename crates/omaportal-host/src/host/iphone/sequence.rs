//! What the phone says about its pictures, made right. They are a little larger than its
//! screen, and it leaves open how their colors are meant.

/// Pictures that are even larger than this are in another scale.
const MARGIN: u32 = 64;
/// Nobody knows, and as for most video.
const COLORS: [u32; 2] = [0x02_02_02, 0x01_01_01];

/// The same sequence parameter set for pictures that end where the screen does. None if
/// it is of a kind that phones didn't send yet.
pub fn corrected(unit: &[u8], (width, height): (u32, u32)) -> Option<Vec<u8>> {
    let mut all = open(unit);
    let mut bits = Bits { all: &all, at: 0 };
    let (at, w, h) = size(&mut bits)?;
    let whole = !all[at];
    if let Some(at) = colors(&mut bits)
        && bits.number(24)? == COLORS[0]
    {
        all.splice(at..at + 24, number(COLORS[1], 24));
    }
    if let (Some(right), Some(below)) = (w.checked_sub(width), h.checked_sub(height))
        && whole
        && right.max(below) < MARGIN
    {
        // Colors have half the size, so that it takes two lines at once.
        let edges = [0, right.div_ceil(2), 0, below.div_ceil(2)];
        all.splice(
            at..=at,
            [true].into_iter().chain(edges.into_iter().flat_map(code)),
        );
    }
    Some(close(all))
}

/// How large a picture is, and where it says what of that is to be seen.
fn size(bits: &mut Bits) -> Option<(usize, u32, u32)> {
    // What kind of unit this is, and which set it belongs to.
    bits.number(16 + 4)?;
    if bits.number(3)? > 0 {
        return None;
    }
    // The profile.
    bits.number(1 + 96)?;
    bits.code()?;
    // Only then, colors have half the size.
    if bits.code()? != 1 {
        return None;
    }
    let (w, h) = (bits.code()?, bits.code()?);
    Some((bits.at, w, h))
}

/// Where the numbers for the colors are, after everything that is about the encoder.
fn colors(bits: &mut Bits) -> Option<usize> {
    if bits.flag()? {
        bits.codes(4)?;
    }
    bits.codes(3)?;
    bits.flag()?;
    bits.codes(3 + 6)?;
    // A table that nobody needs here.
    if bits.flag()? {
        return None;
    }
    bits.number(2)?;
    if bits.flag()? {
        bits.number(8)?;
        bits.codes(2)?;
        bits.flag()?;
    }
    for set in 0..bits.code()? {
        // One that is like another, except for something.
        if set > 0 && bits.flag()? {
            return None;
        }
        for _ in 0..bits.code()?.checked_add(bits.code()?)? {
            bits.code()?;
            bits.flag()?;
        }
    }
    if bits.flag()? {
        return None;
    }
    bits.number(2)?;
    if !bits.flag()? {
        return None;
    }
    // The shape of a pixel, and whether a screen may cut something off.
    if bits.flag()? && bits.number(8)? == 255 {
        bits.number(32)?;
    }
    if bits.flag()? {
        bits.flag()?;
    }
    let told = bits.flag()? && bits.number(4).is_some() && bits.flag()?;
    told.then_some(bits.at)
}

struct Bits<'a> {
    all: &'a [bool],
    at: usize,
}
impl Bits<'_> {
    fn number(&mut self, len: usize) -> Option<u32> {
        let bits = self.all.get(self.at..self.at + len)?;
        self.at += len;
        Some(
            bits.iter()
                .fold(0, |number, bit| number << 1 | u32::from(*bit)),
        )
    }
    fn flag(&mut self) -> Option<bool> {
        Some(self.number(1)? == 1)
    }
    /// A number that is longer the larger it is.
    fn code(&mut self) -> Option<u32> {
        let zeros = self.all[self.at..].iter().position(|bit| *bit)?;
        self.at += zeros;
        let number = if zeros < 32 {
            self.number(zeros + 1)
        } else {
            None
        };
        number.map(|number| number - 1)
    }
    fn codes(&mut self, count: u32) -> Option<()> {
        (0..count).try_for_each(|_| self.code().map(drop))
    }
}
fn number(number: u32, len: u32) -> impl Iterator<Item = bool> {
    (0..len).rev().map(move |bit| number >> bit & 1 == 1)
}
fn code(value: u32) -> impl Iterator<Item = bool> {
    let len = (value + 1).ilog2();
    std::iter::repeat_n(false, len as usize).chain(number(value + 1, len + 1))
}

/// Without the bytes that only keep it from looking like the start of a unit.
fn open(unit: &[u8]) -> Vec<bool> {
    let mut zeros = 0;
    let mut bits = vec![];
    for byte in unit {
        if zeros >= 2 && *byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if *byte == 0 { zeros + 1 } else { 0 };
        bits.extend(number((*byte).into(), 8));
    }
    bits
}
fn close(mut bits: Vec<bool>) -> Vec<u8> {
    // It ends with a one, and zeros up to the next byte.
    let end = bits.iter().rposition(|bit| *bit).map_or(0, |last| last + 1);
    bits.resize(end.next_multiple_of(8), false);
    bits[end..].fill(false);
    let mut zeros = 0;
    let mut unit = vec![];
    for bits in bits.chunks(8) {
        let byte = bits.iter().fold(0, |byte, bit| byte << 1 | u8::from(*bit));
        if zeros >= 2 && byte <= 3 {
            unit.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        unit.push(byte);
    }
    unit
}

/// What an iPhone 16 says about its pictures, which have 1184 by 2576 pixels.
#[cfg(test)]
pub const FROM_A_PHONE: &[u8] = b"\
    \x42\x01\x11\x01\x60\x00\x00\x03\x00\xb0\x00\x00\x03\x00\x00\x03\
    \x00\x96\x48\x00\x94\x20\x02\x84\x58\x80\xce\xe4\x52\x18\xb9\xfc\
    \x4f\xc2\xfe\x86\xfd\x43\xfe\xa8\x23\xf5\x50\x4f\xea\xa8\x2b\xf5\
    \x55\x05\xfe\xaa\xa8\x33\xf5\x55\x52\x9b\x81\x01\x01\x00\x40";

#[cfg(test)]
mod tests {
    use super::*;

    /// The size, what is cut off at each edge, and the colors.
    fn read(unit: &[u8]) -> (u32, u32, Vec<u32>, u32) {
        let all = open(unit);
        let mut bits = Bits { all: &all, at: 0 };
        let (at, w, h) = size(&mut bits).unwrap();
        let mut window = Bits { all: &all, at };
        let cut = match window.flag().unwrap() {
            true => (0..4).map(|_| 2 * window.code().unwrap()).collect(),
            false => vec![],
        };
        colors(&mut bits).unwrap();
        (w, h, cut, bits.number(24).unwrap())
    }

    #[test]
    fn pictures_end_with_the_screen() {
        assert_eq!(read(FROM_A_PHONE), (1184, 2576, vec![], 0x020202));
        let unit = corrected(FROM_A_PHONE, (1179, 2556)).unwrap();
        assert_eq!(read(&unit), (1184, 2576, vec![0, 6, 0, 20], 0x010101));
        // Once is enough.
        assert_eq!(corrected(&unit, (1179, 2556)), Some(unit.clone()));
        // A screen that isn't the one of these pictures.
        for screen in [(590, 1278), (1320, 2868)] {
            let unit = corrected(FROM_A_PHONE, screen).unwrap();
            assert_eq!(read(&unit), (1184, 2576, vec![], 0x010101));
        }
        for end in 0..FROM_A_PHONE.len() {
            corrected(&FROM_A_PHONE[..end], (1179, 2556));
        }
    }

    #[test]
    fn nothing_looks_like_the_start_of_a_unit() {
        let bits = |bytes: &[u8]| bytes.iter().flat_map(|b| number((*b).into(), 8)).collect();
        for (bytes, unit) in [
            (&[0, 0, 1, 0x80][..], &[0, 0, 3, 1, 0x80][..]),
            (&[0, 0, 0, 0, 0x80], &[0, 0, 3, 0, 0, 0x80]),
            (&[0, 0, 4, 0x80], &[0, 0, 4, 0x80]),
        ] {
            assert_eq!(close(bits(bytes)), unit);
            assert_eq!(open(unit), bits(bytes));
        }
        // Whatever the length, it ends with a one and zeros.
        assert_eq!(close(vec![true, false, true]), [0b1010_0000]);
    }

    #[test]
    fn numbers_of_any_length() {
        for value in [0, 1, 2, 3, 10, 1184, 2576, u32::MAX - 1] {
            let all: Vec<_> = code(value).collect();
            let mut bits = Bits { all: &all, at: 0 };
            assert_eq!(bits.code(), Some(value));
            assert_eq!((bits.at, bits.code()), (all.len(), None));
        }
    }
}
