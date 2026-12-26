//! Every Mac decodes H.264 and HEVC by itself.
use crate::protocol::{H264, HEVC, HEVC_444, Size, wire::VIDEO_LIMIT};
use crate::viewer::video::{Codec, announced, units};
use anyhow::{Context, Result, ensure};
use sdl3_sys::everything::SDL_Colorspace;
use std::{
    env,
    ffi::c_void,
    io,
    sync::atomic::{AtomicI32, Ordering},
};

type Ptr = *mut c_void;
unsafe extern "C" {
    fn omaportal_decoder(
        hevc: bool,
        hardware: bool,
        sets: *const u8,
        length: usize,
        color: *mut u32,
    ) -> Ptr;
    fn omaportal_decoder_free(decoder: Ptr);
    fn omaportal_decode(decoder: Ptr, units: *const u8, length: usize, why: *mut i32) -> Ptr;
    fn omaportal_picture_keep(picture: Ptr);
    fn omaportal_picture_free(picture: Ptr);
    fn omaportal_picture_size(picture: Ptr, width: *mut i32, height: *mut i32);
}

// The most that this Mac turned out to know. Not all of them decode 4:4:4.
static KNOWN: AtomicI32 = AtomicI32::new(HEVC_444);

/// What to ask the other computer for. HEVC takes a Mac a fifth of the time, and
/// knows no limit that a window could reach.
pub fn wanted(sharp: bool) -> i32 {
    let best = match env::var("OMAPORTAL_CODEC").as_deref() {
        Ok("h264") => H264,
        _ if sharp => HEVC_444,
        _ => HEVC,
    };
    best.min(KNOWN.load(Ordering::Relaxed))
}
#[cfg(test)]
pub const KNOWS_HEVC: bool = true;

/// In memory that the GPU can read, too.
pub struct Frame {
    pub(super) picture: Ptr,
    pub size: Size,
    /// What it was before it became red, green and blue.
    pub color: SDL_Colorspace,
}
// Nobody writes to a picture once it is there, and it can be let go anywhere.
unsafe impl Send for Frame {}
impl Clone for Frame {
    fn clone(&self) -> Self {
        unsafe { omaportal_picture_keep(self.picture) };
        Self { ..*self }
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { omaportal_picture_free(self.picture) }
    }
}

struct Session {
    decoder: Ptr,
    color: SDL_Colorspace,
}
impl Session {
    fn open(codec: Codec, hardware: bool, sets: &[u8]) -> Option<Self> {
        let mut color = 0;
        let (hevc, len) = (codec == Codec::Hevc, sets.len());
        let decoder = unsafe { omaportal_decoder(hevc, hardware, sets.as_ptr(), len, &mut color) };
        (!decoder.is_null()).then(|| Self {
            decoder,
            color: SDL_Colorspace(color),
        })
    }
    fn decode(&self, units: &[u8]) -> Result<Frame> {
        let mut why = 0;
        let picture =
            unsafe { omaportal_decode(self.decoder, units.as_ptr(), units.len(), &mut why) };
        ensure!(!picture.is_null(), "VideoToolbox error {why}");
        let mut size = Size(0, 0);
        unsafe { omaportal_picture_size(picture, &mut size.0, &mut size.1) };
        let color = self.color;
        Ok(Frame {
            picture,
            size,
            color,
        })
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { omaportal_decoder_free(self.decoder) }
    }
}

pub struct Decoder {
    codec: Codec,
    hardware: bool,
    // The parameter sets, and what they need.
    sets: Vec<u8>,
    session: Option<Session>,
    // Whether anything came out of it.
    works: bool,
}
// Only one thread has it at a time.
unsafe impl Send for Decoder {}
impl Decoder {
    pub fn new() -> Result<Self> {
        let hardware = env::var("OMAPORTAL_DECODER").as_deref() != Ok("software");
        Ok(Self::open(hardware))
    }
    /// Without help from the hardware.
    pub fn software() -> Result<Self> {
        Ok(Self::open(false))
    }
    fn open(hardware: bool) -> Self {
        Self {
            codec: Codec::H264,
            hardware,
            sets: vec![],
            session: None,
            works: false,
        }
    }
    pub fn decode(&mut self, data: &[u8]) -> Result<Frame> {
        let len = data.len();
        ensure!(
            (1..=VIDEO_LIMIT).contains(&len),
            "Invalid frame length {len}"
        );
        // Another encoder may take over, which starts from nothing.
        if let Some(codec) = announced(data) {
            self.codec = codec;
        }
        let (sets, units) = sort(self.codec, data);
        if !sets.is_empty() && sets != self.sets {
            self.session = Session::open(self.codec, self.hardware, &sets);
            self.works = false;
            self.sets = sets;
            if self.session.is_none() {
                return Err(self.failed("Unknown kind of picture"));
            }
        }
        let session = self.session.as_ref();
        let session = session.context("Video starts without its parameters")?;
        match session.decode(&units) {
            Ok(frame) => {
                self.works = true;
                Ok(frame)
            }
            Err(why) => Err(self.failed(&why.to_string())),
        }
    }
    // Pictures build on each other, so there has to be a new first one. If none
    // of this kind ever worked, that will be a simpler one.
    fn failed(&self, why: &str) -> anyhow::Error {
        let why = format!("{} decoder: {why}", self.codec);
        if !self.works {
            if self.codec == Codec::H264 {
                return anyhow::anyhow!(why);
            }
            KNOWN.fetch_sub(1, Ordering::Relaxed);
        }
        io::Error::new(io::ErrorKind::ConnectionReset, why).into()
    }
}

/// Each unit alone. None ends in a zero, so those belong to the next start code.
fn split(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut units = units(data).peekable();
    std::iter::from_fn(move || {
        let unit = units.next()?;
        let rest = units.peek().map_or(0, |next| next.len() + 3);
        let unit = &unit[..unit.len() - rest];
        let end = unit.iter().rposition(|byte| *byte != 0);
        Some(&unit[..end.map_or(0, |last| last + 1)])
    })
    .filter(|unit| !unit.is_empty())
}

/// The parameter sets of a packet, and its picture. VideoToolbox wants lengths
/// instead of start codes, and nothing else.
fn sort(codec: Codec, data: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut sets, mut picture) = (vec![], Vec::with_capacity(data.len()));
    for unit in split(data) {
        let part = match (codec, unit[0] & 31, unit[0] >> 1 & 63) {
            (Codec::H264, 7 | 8, _) | (Codec::Hevc, _, 32..=34) => &mut sets,
            (Codec::H264, 1..=5, _) | (Codec::Hevc, _, 0..=31) => &mut picture,
            _ => continue,
        };
        part.extend((unit.len() as u32).to_be_bytes());
        part.extend(unit);
    }
    (sets, picture)
}

#[test]
fn units_have_exact_ends() {
    let units = |data| split(data).collect::<Vec<_>>();
    let data = [
        0, 0, 0, 1, 7, 2, 0, 0, 0, 0, 1, 8, 0, 0, 3, 0, 0, 1, 0, 0, 1, 5, 6, 0,
    ];
    assert_eq!(units(&data), [&[7, 2][..], &[8, 0, 0, 3], &[5, 6]]);
    assert!(units(&[0, 0, 1]).is_empty() && units(&[0, 0, 1, 0, 0]).is_empty());
    assert_eq!(units(&[0, 0, 1, 9]), [&[9]]);
}

#[test]
fn units_come_with_their_lengths() {
    let data = [
        0, 0, 0, 1, 9, 16, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 1, 6, 5, 0, 0, 1, 0x65, 0,
        0, 3, 1, 0x80, 0, 0, 1, 0x65, 7,
    ];
    let (sets, picture) = sort(Codec::H264, &data);
    assert_eq!(sets, [0, 0, 0, 2, 0x67, 1, 0, 0, 0, 2, 0x68, 2]);
    assert_eq!(
        picture,
        [0, 0, 0, 6, 0x65, 0, 0, 3, 1, 0x80, 0, 0, 0, 2, 0x65, 7]
    );
    let (sets, picture) = sort(Codec::Hevc, &[0, 0, 1, 0x40, 1, 0, 0, 1, 0x26, 1, 9]);
    assert_eq!((sets.len(), picture.len()), (6, 7));
}

#[test]
fn the_other_computer_may_change_its_encoder() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sdl3_sys::everything::*;
    let packets = crate::viewer::video::FROM_A_MAC.map(|text| STANDARD.decode(text).unwrap());
    for hardware in [true, false] {
        let mut decoder = Decoder::open(hardware);
        for i in [1, 0, 2, 1, 1, 3] {
            let frame = decoder.decode(&packets[i])?;
            let (shown, _kept) = (frame.clone(), frame);
            assert_eq!(shown.size, Size(64, 64));
            let full = [SDL_COLORSPACE_BT709_LIMITED, SDL_COLORSPACE_BT709_FULL];
            assert_eq!(shown.color.0, full[usize::from(i == 3)].0);
        }
    }
    Ok(())
}

#[test]
fn asks_for_less_if_nothing_works() -> Result<()> {
    let kind = |e: anyhow::Error| e.downcast_ref::<io::Error>().map(io::Error::kind);
    let mut decoder = Decoder::open(true);
    // Neither has a beginning.
    assert_eq!(
        kind(decoder.decode(&[0, 0, 1, 0x41, 1]).err().unwrap()),
        None
    );
    let nonsense = [0, 0, 1, 0x40, 1, 9, 0, 0, 1, 0x26, 1, 9];
    assert_eq!((wanted(true), wanted(false)), (HEVC_444, HEVC));
    for less in [HEVC, H264] {
        let error = Decoder::open(true).decode(&nonsense).err().unwrap();
        assert_eq!(kind(error), Some(io::ErrorKind::ConnectionReset));
        assert_eq!(wanted(true), less);
    }
    KNOWN.store(HEVC_444, Ordering::Relaxed);
    Ok(())
}
