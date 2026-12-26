//! Every Windows decodes H.264 by itself. HEVC costs extra.
use crate::protocol::{H264, Size, wire::VIDEO_LIMIT};
use anyhow::{Context, Result, anyhow, ensure};
use sdl3_sys::everything::*;
use std::{
    io,
    mem::{ManuallyDrop, size_of},
    ptr::{null, null_mut},
    slice,
    sync::{Arc, OnceLock},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        },
    },
    core::Error,
};

/// What to ask the other computer for.
pub fn wanted(_: bool) -> i32 {
    H264
}
#[cfg(test)]
pub const KNOWS_HEVC: bool = false;

/// Room for a picture.
struct Room {
    sample: IMFSample,
    buffer: IMFMediaBuffer,
}
// SAFETY: Media Foundation uses both on several threads by itself.
unsafe impl Send for Room {}
unsafe impl Sync for Room {}

/// Where the picture is in there. The brightness of all pixels comes first, then the color
/// of every four.
#[derive(Clone, Copy)]
struct Shape {
    stride: usize,
    rows: usize,
    left: usize,
    top: usize,
    size: Size,
    color: SDL_Colorspace,
}

#[derive(Clone)]
pub struct Frame {
    room: Arc<Room>,
    shape: Shape,
    pub size: Size,
    pub color: SDL_Colorspace,
}
impl Frame {
    /// # Safety
    /// The texture needs the size of this picture.
    pub unsafe fn upload(&self, texture: *mut SDL_Texture) -> bool {
        let Shape {
            stride,
            rows,
            left,
            top,
            size: Size(_, h),
            ..
        } = self.shape;
        let color = stride * (rows + top / 2) + left;
        let end = color - left + stride * (h as usize).div_ceil(2);
        let (mut data, mut len) = (null_mut(), 0);
        unsafe {
            let buffer = &self.room.buffer;
            if buffer.Lock(&mut data, None, Some(&mut len)).is_err() {
                return false;
            }
            let pitch = stride as i32;
            let copied = len as usize >= end
                && SDL_UpdateNVTexture(
                    texture,
                    null(),
                    data.add(stride * top + left),
                    pitch,
                    data.add(color),
                    pitch,
                );
            buffer.Unlock().is_ok() && copied
        }
    }
}

pub struct Decoder {
    decoder: IMFTransform,
    shape: Option<Shape>,
    // Those that nobody looks at anymore get the next pictures.
    rooms: Vec<Arc<Room>>,
    count: i64,
    // Whether anything came out of it.
    works: bool,
}
// SAFETY: Only one thread has it at a time, and it doesn't care which one.
unsafe impl Send for Decoder {}
impl Decoder {
    pub fn new() -> Result<Self> {
        Self::open()
            .context("This Windows can't decode video. Does it have the Media Feature Pack?")
    }
    /// Without help from the hardware.
    pub fn software() -> Result<Self> {
        Self::new()
    }
    fn open() -> Result<Self> {
        static STARTED: OnceLock<windows::core::Result<()>> = OnceLock::new();
        // SAFETY: It gets what it wants to know about, in the right order.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            STARTED
                .get_or_init(|| MFStartup(MF_VERSION, MFSTARTUP_LITE))
                .clone()?;
            let decoder: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // Every picture comes out as soon as it is in.
            decoder.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let video = MFCreateMediaType()?;
            video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            decoder.SetInputType(0, &video, 0)?;
            let mut decoder = Self {
                decoder,
                shape: None,
                rooms: vec![],
                count: 0,
                works: false,
            };
            decoder.agree()?;
            decoder
                .decoder
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(decoder)
        }
    }
    /// Takes the kind of picture that comes next.
    fn agree(&mut self) -> Result<()> {
        for number in 0.. {
            // SAFETY: It says how much of the area it has.
            unsafe {
                let kind = self.decoder.GetOutputAvailableType(0, number)?;
                if kind.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.decoder.SetOutputType(0, &kind, 0)?;
                let whole = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (width, rows) = ((whole >> 32) as usize, whole as u32 as usize);
                let mut shape = Shape {
                    stride: kind
                        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                        .map_or(width, |n| n as usize),
                    rows,
                    left: 0,
                    top: 0,
                    size: Size(width as i32, rows as i32),
                    color: color(&kind),
                };
                // Pictures are cut out of whole blocks.
                let mut area = MFVideoArea::default();
                let bytes = slice::from_raw_parts_mut(
                    (&raw mut area).cast::<u8>(),
                    size_of::<MFVideoArea>(),
                );
                if kind
                    .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
                    .is_ok()
                {
                    shape.left = usize::try_from(area.OffsetX.value)?;
                    shape.top = usize::try_from(area.OffsetY.value)?;
                    shape.size = Size(area.Area.cx, area.Area.cy);
                }
                let Size(w, h) = shape.size;
                ensure!(
                    w > 0
                        && h > 0
                        && shape.left + w as usize <= shape.stride
                        && shape.top + h as usize <= rows,
                    "It has an unknown shape"
                );
                self.shape = Some(shape);
                self.rooms.clear();
                return Ok(());
            }
        }
        unreachable!("There are always more numbers")
    }
    fn room(&mut self) -> Result<Arc<Room>> {
        if let Some(room) = self.rooms.iter().find(|room| Arc::strong_count(room) == 1) {
            // The decoder only takes what is empty.
            unsafe { room.buffer.SetCurrentLength(0)? };
            return Ok(room.clone());
        }
        // SAFETY: They only make things.
        let room = unsafe {
            let bytes = self.decoder.GetOutputStreamInfo(0)?.cbSize;
            let (sample, buffer) = (MFCreateSample()?, MFCreateMemoryBuffer(bytes)?);
            sample.AddBuffer(&buffer)?;
            Arc::new(Room { sample, buffer })
        };
        self.rooms.push(room.clone());
        Ok(room)
    }

    pub fn decode(&mut self, data: &[u8]) -> Result<Frame> {
        let len = data.len();
        ensure!(
            (1..=VIDEO_LIMIT).contains(&len),
            "Invalid frame length {len}"
        );
        match self.feed(data).and_then(|()| self.newest()) {
            Ok(frame) => {
                self.works = true;
                Ok(frame)
            }
            Err(why) => {
                let why = format!("H.264 decoder: {why:#}");
                // Pictures build on each other, so there has to be a new first one.
                Err(match self.works {
                    true => io::Error::new(io::ErrorKind::ConnectionReset, why).into(),
                    false => anyhow!(why),
                })
            }
        }
    }
    fn feed(&mut self, data: &[u8]) -> Result<()> {
        // SAFETY: The buffer has room for that much.
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut start = null_mut();
            buffer.Lock(&mut start, None, None)?;
            start.copy_from_nonoverlapping(data.as_ptr(), data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            // Only their order counts.
            sample.SetSampleTime(self.count)?;
            self.count += 1;
            Ok(self.decoder.ProcessInput(0, &sample, 0)?)
        }
    }
    /// The last of all pictures that are done. The one that just went in can take some
    /// milliseconds longer if the computer is busy.
    fn newest(&mut self) -> Result<Frame> {
        let patience = Instant::now() + Duration::from_millis(200);
        loop {
            let mut newest = None;
            while let Some(frame) = self.next()? {
                newest = Some(frame);
            }
            if let Some(frame) = newest {
                return Ok(frame);
            }
            ensure!(Instant::now() < patience, "It made no picture of this");
            thread::sleep(Duration::from_micros(500));
        }
    }
    fn next(&mut self) -> Result<Option<Frame>> {
        loop {
            let room = self.room()?;
            let mut output = [MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(Some(room.sample.clone())),
                ..Default::default()
            }];
            let mut status = 0;
            // SAFETY: Whatever is in there belongs to us again after that.
            let done = unsafe {
                let done = self.decoder.ProcessOutput(0, &mut output, &mut status);
                ManuallyDrop::drop(&mut output[0].pSample);
                ManuallyDrop::drop(&mut output[0].pEvents);
                done
            };
            match done.map_err(|error: Error| (error.code(), error)) {
                Ok(()) => {
                    let shape = self.shape.context("It didn't say what it makes")?;
                    let Shape { size, color, .. } = shape;
                    return Ok(Some(Frame {
                        room,
                        shape,
                        size,
                        color,
                    }));
                }
                Err((MF_E_TRANSFORM_NEED_MORE_INPUT, _)) => return Ok(None),
                Err((MF_E_TRANSFORM_STREAM_CHANGE, _)) => self.agree()?,
                Err((_, error)) => return Err(error.into()),
            }
        }
    }
}

/// How brightness and color become red, green and blue. Older hosts don't say it.
fn color(kind: &IMFMediaType) -> SDL_Colorspace {
    let number = |name| unsafe { kind.GetUINT32(name) }.unwrap_or_default() as i32;
    let full = number(&MF_MT_VIDEO_NOMINAL_RANGE) == MFNominalRange_0_255.0;
    let modern = number(&MF_MT_YUV_MATRIX) == MFVideoTransferMatrix_BT709.0;
    match (modern, full) {
        (true, true) => SDL_COLORSPACE_BT709_FULL,
        (true, false) => SDL_COLORSPACE_BT709_LIMITED,
        (false, true) => SDL_COLORSPACE_BT601_FULL,
        (false, false) => SDL_COLORSPACE_BT601_LIMITED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn pictures_come_at_once_and_build_on_each_other() -> Result<()> {
        // Two blue 64x64 frames (libx264, zerolatency).
        let first = STANDARD.decode(
            "AAAAAQkQAAAAAWdkAAqsTCIhNCAAAAMAIAAADxHiRMIwAAAAAWjoQwbLIsAAAAFliIICX/7sz34FNyA8i/WUCHS1bnXjmNOmhXTodIYSFbFALeqSTMM=",
        )?;
        let second = STANDARD.decode("AAAAAQkwAAABQZodiCn//tqmo0A=")?;
        let mut decoder = Decoder::new()?;
        for packet in [&first, &second, &first, &second] {
            assert_eq!(decoder.decode(packet)?.size, Size(64, 64));
        }
        Ok(())
    }

    #[test]
    fn the_other_computer_may_change_its_encoder() -> Result<()> {
        let packets = [0, 3].map(|i| {
            STANDARD
                .decode(crate::viewer::video::FROM_A_MAC[i])
                .unwrap()
        });
        let mut decoder = Decoder::new()?;
        for full in [0, 1, 1, 0] {
            let frame = decoder.decode(&packets[full])?;
            assert_eq!(frame.size, Size(64, 64));
            let known = [SDL_COLORSPACE_BT709_LIMITED, SDL_COLORSPACE_BT709_FULL];
            assert_eq!(frame.color.0, known[full].0);
        }
        Ok(())
    }

    #[test]
    fn a_picture_needs_a_beginning() -> Result<()> {
        let kind = |e: anyhow::Error| e.downcast_ref::<io::Error>().map(io::Error::kind);
        let mut decoder = Decoder::new()?;
        assert_eq!(
            kind(decoder.decode(&[0, 0, 1, 0x41, 1]).err().unwrap()),
            None
        );
        Ok(())
    }
}
