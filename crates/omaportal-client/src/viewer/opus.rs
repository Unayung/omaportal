//! Sound as it travels between computers: Opus, in stereo.
use anyhow::{Result, ensure};
use opusic_sys::*;
use std::ptr::NonNull;

pub struct Decoder(NonNull<OpusDecoder>);
// It has no ties to a thread, and only one at a time can use it.
unsafe impl Send for Decoder {}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { opus_decoder_destroy(self.0.as_ptr()) }
    }
}
impl Decoder {
    pub fn new(rate: i32) -> Result<Self> {
        let mut error = OPUS_OK;
        let decoder = unsafe { opus_decoder_create(rate, 2, &mut error) };
        let decoder = NonNull::new(decoder).filter(|_| error == OPUS_OK);
        ensure!(decoder.is_some(), "Opus decoder unavailable ({error})");
        Ok(Self(decoder.unwrap()))
    }
    /// The number of samples on each side, which alternate.
    pub fn decode(&mut self, packet: &[u8], pcm: &mut [f32]) -> Option<usize> {
        // Opus would take an empty packet for a lost one and make something up.
        let length = i32::try_from(packet.len()).ok().filter(|n| *n > 0)?;
        let room = i32::try_from(pcm.len() / 2).ok()?;
        let count = unsafe {
            opus_decode_float(
                self.0.as_ptr(),
                packet.as_ptr(),
                length,
                pcm.as_mut_ptr(),
                room,
                0,
            )
        };
        usize::try_from(count).ok()
    }
    /// What comes next doesn't follow what was before.
    pub fn reset(&mut self) {
        unsafe { opus_decoder_ctl(self.0.as_ptr(), OPUS_RESET_STATE) };
    }
}

#[test]
fn decodes_silence_and_refuses_the_rest() -> Result<()> {
    let mut decoder = Decoder::new(48000)?;
    let mut pcm = [1f32; 960 * 2];
    // The configuration for 20 ms of wideband sound in stereo, and nothing else.
    assert_eq!(decoder.decode(&[0xfc], &mut pcm), Some(960));
    assert!(pcm.iter().all(|sample| sample.abs() < 1e-3));
    assert_eq!(decoder.decode(&[], &mut pcm), None);
    // More than there is room for.
    assert_eq!(decoder.decode(&[0xfc], &mut pcm[..100]), None);
    assert_eq!(decoder.decode(&[0xff], &mut pcm), None);
    decoder.reset();
    assert_eq!(decoder.decode(&[0xfc], &mut pcm), Some(960));
    assert!(Decoder::new(1).is_err());
    Ok(())
}
