//! H.264 from OpenH264. It needs no particular hardware, and every viewer can show
//! what comes out.
use super::picture::Picture;
use anyhow::{Result, ensure};
use openh264_sys2::{self as openh264, source::APILoader};
use std::{ptr, slice, thread};

pub struct Encoder {
    encoder: *mut openh264::ISVCEncoder,
    pub width: usize,
    pub height: usize,
    mbps: i32,
}
// SAFETY: It belongs to one thread at a time, and has nothing of the one that it
// was made in.
unsafe impl Send for Encoder {}

/// What changes most: with every other setting, moving pictures take too long.
const THREADS: usize = 4;

impl Encoder {
    pub fn new(width: usize, height: usize, mbps: i32) -> Result<Self> {
        let mut encoder = ptr::null_mut();
        // SAFETY: It writes the address of the new encoder.
        let made = unsafe { APILoader::WelsCreateSVCEncoder(&mut encoder) };
        ensure!(made == 0 && !encoder.is_null(), "No video encoder");
        let this = Self {
            encoder,
            width,
            height,
            mbps,
        };
        // SAFETY: These are the encoder's own functions, and everything that they
        // get lives longer than the call.
        unsafe {
            let calls = &**encoder;
            let mut quiet = openh264::WELS_LOG_ERROR;
            let option = openh264::ENCODER_OPTION_TRACE_LEVEL;
            calls.SetOption.unwrap()(encoder, option, ptr::from_mut(&mut quiet).cast());
            let mut settings: openh264::SEncParamExt = std::mem::zeroed();
            calls.GetDefaultParams.unwrap()(encoder, &mut settings);
            configure(&mut settings, width as i32, height as i32, mbps);
            let started = calls.InitializeExt.unwrap()(encoder, &settings);
            ensure!(started == 0, "The video encoder refuses {width}×{height}");
        }
        Ok(this)
    }

    pub fn aim(&mut self, mbps: i32) {
        if mbps == self.mbps {
            return;
        }
        let limit = openh264::ENCODER_OPTION_MAX_BITRATE;
        let average = openh264::ENCODER_OPTION_BITRATE;
        // The average never exceeds the limit in between.
        let order = if mbps > self.mbps {
            [limit, average]
        } else {
            [average, limit]
        };
        for option in order {
            let mut rate = openh264::SBitrateInfo {
                iLayer: openh264::SPATIAL_LAYER_ALL,
                iBitrate: mbps * 1_000_000,
            };
            // SAFETY: As above.
            unsafe {
                let set = (**self.encoder).SetOption.unwrap();
                set(self.encoder, option, ptr::from_mut(&mut rate).cast());
            }
        }
        self.mbps = mbps;
    }

    /// Everything a decoder needs for this picture. The first one stands alone, and
    /// all others follow it.
    pub fn encode(&mut self, picture: &Picture, time_us: u64) -> Result<Vec<u8>> {
        ensure!(
            (picture.width, picture.height) == (self.width, self.height),
            "The picture has another size than its encoder"
        );
        let (w, h) = (self.width as i32, self.height as i32);
        let [y, u, v] = picture.planes().map(|plane| plane.as_ptr().cast_mut());
        // SAFETY: As above. The encoder only reads the picture.
        unsafe {
            let mut source: openh264::SSourcePicture = std::mem::zeroed();
            source.iColorFormat = openh264::videoFormatI420;
            (source.iPicWidth, source.iPicHeight) = (w, h);
            source.iStride = [w, w / 2, w / 2, 0];
            source.pData = [y, u, v, ptr::null_mut()];
            source.uiTimeStamp = (time_us / 1000) as i64;
            let mut coded: openh264::SFrameBSInfo = std::mem::zeroed();
            let encode = (**self.encoder).EncodeFrame.unwrap();
            let error = encode(self.encoder, &source, &mut coded);
            ensure!(error == 0, "The video encoder stopped with error {error}");
            let mut bytes = Vec::with_capacity(coded.iFrameSizeInBytes.max(0) as usize);
            for layer in &coded.sLayerInfo[..coded.iLayerNum.max(0) as usize] {
                let sizes = slice::from_raw_parts(layer.pNalLengthInByte, layer.iNalCount as usize);
                let size = sizes.iter().sum::<i32>() as usize;
                bytes.extend_from_slice(slice::from_raw_parts(layer.pBsBuf, size));
            }
            Ok(bytes)
        }
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: Nobody can use it afterwards.
        unsafe {
            (**self.encoder).Uninitialize.unwrap()(self.encoder);
            APILoader::WelsDestroySVCEncoder(self.encoder);
        }
    }
}

fn configure(p: &mut openh264::SEncParamExt, w: i32, h: i32, mbps: i32) {
    let threads = thread::available_parallelism().map_or(1, |n| n.get().min(THREADS));
    let bits = mbps * 1_000_000;
    // The usage for screens takes twice as long, and looks no better.
    p.iUsageType = openh264::CAMERA_VIDEO_REAL_TIME;
    (p.iPicWidth, p.iPicHeight) = (w, h);
    p.fMaxFrameRate = 60.;
    p.iRCMode = openh264::RC_BITRATE_MODE;
    (p.iTargetBitrate, p.iMaxBitrate) = (bits, bits);
    // The one that is missing could be the last one for a long time.
    p.bEnableFrameSkip = false;
    p.iComplexityMode = openh264::LOW_COMPLEXITY;
    p.iMultipleThreadIdc = threads as u16;
    // Nothing gets lost on the way, so there is no need to start over.
    p.uiIntraPeriod = 0;
    p.iEntropyCodingModeFlag = 0;
    p.bEnableAdaptiveQuant = false;
    (p.iMinQp, p.iMaxQp) = (0, 51);
    let layer = &mut p.sSpatialLayers[0];
    (layer.iVideoWidth, layer.iVideoHeight) = (w, h);
    layer.fFrameRate = 60.;
    (layer.iSpatialBitrate, layer.iMaxSpatialBitrate) = (bits, bits);
    layer.sSliceArgument.uiSliceMode = if threads > 1 {
        openh264::SM_FIXEDSLCNUM_SLICE
    } else {
        openh264::SM_SINGLE_SLICE
    };
    layer.sSliceArgument.uiSliceNum = threads as u32;
    // What picture.rs makes.
    layer.bVideoSignalTypePresent = true;
    layer.uiVideoFormat = openh264::VF_UNDEF as u8;
    layer.bFullRange = false;
    layer.bColorDescriptionPresent = true;
    layer.uiColorPrimaries = openh264::CP_BT709 as u8;
    layer.uiTransferCharacteristics = openh264::TRC_BT709 as u8;
    layer.uiColorMatrix = openh264::CM_BT709 as u8;
}

#[cfg(test)]
mod tests {
    use super::{super::picture::Screen, *};

    /// The kinds of all parts.
    fn parts(bytes: &[u8]) -> Vec<u8> {
        let starts = bytes.windows(4).filter(|w| w[..3] == [0, 0, 1]);
        starts.map(|w| w[3] & 31).collect()
    }

    #[test]
    fn pictures_follow_each_other() {
        let (w, h) = (640, 400);
        let mut encoder = Encoder::new(w, h, 8).unwrap();
        let mut picture = Picture::default();
        let mut sizes = vec![];
        for i in 0..8usize {
            let shift = 3 * i.min(4);
            let gray = |i: usize| ((i % w + shift) * (i / w)) as u8;
            let pixels: Vec<u8> = (0..w * h).flat_map(|i| [gray(i); 4]).collect();
            let screen = Screen {
                pixels: &pixels,
                stride: 4 * w,
                width: w,
                height: h,
            };
            picture.take(screen, 0);
            encoder.aim(if i < 3 { 8 } else { 2 });
            let bytes = encoder.encode(&picture, 16_667 * i as u64).unwrap();
            assert!(bytes.starts_with(&[0, 0, 0, 1]));
            let kinds = parts(&bytes);
            // Only the first one brings the settings and stands alone.
            assert_eq!(kinds.contains(&7) && kinds.contains(&8), i == 0);
            assert_eq!(kinds.contains(&5), i == 0, "{kinds:?}");
            assert_eq!(kinds.contains(&1), i > 0, "{kinds:?}");
            sizes.push(bytes.len());
        }
        // What stays the same soon has nothing more to add.
        assert!(sizes[7] < sizes[2], "{sizes:?}");
        let other = Picture::default();
        assert!(encoder.encode(&other, 0).is_err());
    }

    #[test]
    fn sizes_it_cannot_take() {
        assert!(Encoder::new(0, 0, 8).is_err());
        assert!(Encoder::new(4096, 2304, 100).is_ok());
    }
}
