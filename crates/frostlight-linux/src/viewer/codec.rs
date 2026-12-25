use crate::protocol::{H264, HEVC, HEVC_444, Size, wire::VIDEO_LIMIT};
use anyhow::{Context, Result, ensure};
use sdl3_sys::everything::{SDL_COLORSPACE_YUV_DEFAULT, SDL_Colorspace, SDL_Renderer, SDL_Texture};
use std::{
    ffi::c_void,
    io,
    ptr::{NonNull, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};

type Ptr = *mut c_void;
unsafe extern "C" {
    #[cfg(test)]
    fn frostlight_same_picture(a: Ptr, b: Ptr) -> bool;
    fn frostlight_codec_abi() -> bool;
    fn frostlight_has_hevc() -> bool;
    fn frostlight_decoder(hevc: bool, vaapi: bool) -> Ptr;
    fn avcodec_free_context(ctx: *mut Ptr);
    fn av_packet_alloc() -> Ptr;
    fn av_packet_clone(packet: Ptr) -> Ptr;
    fn av_packet_free(pkt: *mut Ptr);
    fn av_frame_alloc() -> Ptr;
    fn av_frame_free(frame: *mut Ptr);
    fn frostlight_packet(pkt: Ptr, len: i32) -> *mut u8;
    fn avcodec_send_packet(ctx: Ptr, pkt: Ptr) -> i32;
    fn frostlight_receive(
        ctx: Ptr,
        frame: Ptr,
        shared: Ptr,
        w: *mut i32,
        h: *mut i32,
        color: *mut SDL_Colorspace,
    ) -> i32;
    fn frostlight_copied(frame: Ptr) -> bool;
    fn frostlight_upload(texture: *mut SDL_Texture, frame: Ptr) -> bool;
    fn frostlight_gpu(renderer: *mut SDL_Renderer) -> Ptr;
    fn frostlight_gpu_imports(gpu: Ptr) -> bool;
    fn frostlight_gpu_draw(gpu: Ptr, target: *mut SDL_Texture, frame: Ptr) -> bool;
    fn frostlight_gpu_free(gpu: Ptr);
}

/// What to ask the Mac for. HEVC takes it a fifth of the time, and knows no
/// limit that a window could reach.
pub fn wanted(sharp: bool) -> i32 {
    let avoid = std::env::var("FROSTLIGHT_CODEC").as_deref() == Ok("h264");
    match (!avoid && unsafe { frostlight_has_hevc() }, sharp) {
        (false, _) => H264,
        (true, false) => HEVC,
        (true, true) => HEVC_444,
    }
}

// Whether the window can show pictures from video memory. It opens before,
// during or after the first picture, and until then they are copied.
static SHARES: AtomicBool = AtomicBool::new(false);

/// Draws pictures with SDL's own OpenGL context.
pub struct Gpu(Ptr);
impl Gpu {
    pub unsafe fn new(renderer: *mut SDL_Renderer) -> Option<Self> {
        let gpu = unsafe { frostlight_gpu(renderer) };
        let shares = !gpu.is_null() && unsafe { frostlight_gpu_imports(gpu) };
        SHARES.store(shares, Ordering::Relaxed);
        (!gpu.is_null()).then(|| Self(gpu))
    }
    /// Into a texture of the same size. SDL has to do it if this fails.
    pub unsafe fn draw(&self, target: *mut SDL_Texture, frame: &Frame) -> bool {
        let draw = |raw| unsafe { frostlight_gpu_draw(self.0, target, raw) };
        if !frame.shared.is_null() {
            if draw(frame.shared) {
                return true;
            }
            eprintln!("The GPU can't use pictures in video memory. Copying them");
            SHARES.store(false, Ordering::Relaxed);
        }
        unsafe { frostlight_copied(frame.raw) && draw(frame.raw) }
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        SHARES.store(false, Ordering::Relaxed);
        unsafe { frostlight_gpu_free(self.0) }
    }
}

pub struct Frame {
    raw: Ptr,
    // The same picture for the GPU, if it is in video memory.
    shared: Ptr,
    pub size: Size,
    pub color: SDL_Colorspace,
}
// A published AVFrame owns its own buffer references. Only the receiving
// thread can use the frame, and FFmpeg's buffer refcounts are thread-safe.
unsafe impl Send for Frame {}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            av_frame_free(&mut self.shared);
            av_frame_free(&mut self.raw)
        }
    }
}
impl Frame {
    pub unsafe fn upload(&self, texture: *mut SDL_Texture) -> bool {
        unsafe { frostlight_upload(texture, self.raw) }
    }
}
// If the hardware gives up, software starts over at the last IDR, where the host
// repeats the parameter sets. Retain compressed references for that, never
// decoded pictures. With more than this, a new connection is faster.
const MAX_GOP: usize = 120;
const MAX_HISTORY: usize = 32 * 1024 * 1024;
static GAVE_UP: AtomicBool = AtomicBool::new(false);

struct Packet(Ptr);
impl Drop for Packet {
    fn drop(&mut self) {
        unsafe { av_packet_free(&mut self.0) }
    }
}

fn avd_available(root: &std::path::Path) -> bool {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry.file_name().as_encoded_bytes().starts_with(b"video")
                && std::fs::read_to_string(entry.path().join("name"))
                    .is_ok_and(|s| s.trim() == "avd")
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Codec {
    H264,
    Hevc,
}

impl std::fmt::Display for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(["H.264", "HEVC"][*self as usize])
    }
}

// The kinds of units in a packet. Annex B escaping prevents a start code
// inside a payload.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts = data.windows(4).enumerate();
    starts.filter_map(|(i, n)| (n[..3] == [0, 0, 1]).then_some(&data[i + 3..]))
}

// Every encoder starts with parameter sets, and no H.264 unit looks like
// those of HEVC.
fn announced(data: &[u8]) -> Option<Codec> {
    match units(data).next()? {
        [0x40 | 0x42 | 0x46, 1, ..] => Some(Codec::Hevc),
        [kind, ..] if matches!(kind & 31, 7 | 9) => Some(Codec::H264),
        _ => None,
    }
}

// An IDR without parameter sets is not an independent replay point. Returns the
// set that says what kind of pictures follow.
fn restart_point(codec: Codec, data: &[u8]) -> Option<&[u8]> {
    let (mut sps, mut pps) = (None, false);
    let mut units = units(data).peekable();
    while let Some(unit) = units.next() {
        match (codec, unit[0] & 31, unit[0] >> 1 & 63) {
            (Codec::H264, 7, _) | (Codec::Hevc, _, 33) => {
                let rest = units.peek().map_or(0, |next| next.len() + 3);
                sps = Some(&unit[..unit.len() - rest]);
            }
            (Codec::H264, 8, _) | (Codec::Hevc, _, 34) => pps = true,
            (Codec::H264, 5, _) | (Codec::Hevc, _, 16..=21) => return sps.filter(|_| pps),
            (Codec::H264, 1..=4, _) | (Codec::Hevc, _, 0..=9) => return None,
            _ => {}
        }
    }
    None
}

pub struct Decoder {
    ctx: Ptr,
    codec: Codec,
    packet: Packet,
    vaapi: bool,
    // What to try again with the next stream, even if this one failed.
    hardware: bool,
    stream: Vec<u8>,
    reported: Option<Size>,
    // None if there was too much of it.
    history: Option<Vec<Packet>>,
    bytes: usize,
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { avcodec_free_context(&mut self.ctx) }
    }
}
impl Decoder {
    pub fn new() -> Result<Self> {
        let vaapi = match std::env::var("FROSTLIGHT_DECODER").as_deref() {
            Ok("software") => false,
            Ok("vaapi") => true,
            _ => avd_available(std::path::Path::new("/sys/class/video4linux")),
        };
        Self::open(Codec::H264, vaapi && !GAVE_UP.load(Ordering::Relaxed))
    }
    fn open(codec: Codec, vaapi: bool) -> Result<Self> {
        ensure!(
            unsafe { frostlight_codec_abi() },
            "FFmpeg libraries do not match the headers used to build Frostlight"
        );
        let ctx = unsafe { frostlight_decoder(codec == Codec::Hevc, vaapi) };
        if ctx.is_null() && vaapi {
            eprintln!("VAAPI unavailable, using software {codec}");
            return Self::open(codec, false);
        }
        ensure!(
            !ctx.is_null(),
            "FFmpeg native {codec} decoder unavailable. Install matching libavcodec and libavutil with the native h264 decoder enabled. OpenH264 alone cannot provide low-delay playback."
        );
        if vaapi {
            // FFmpeg and its driver would leave their devices open in every
            // program that gets started from here, however long it runs.
            let flags = libc::CLOSE_RANGE_CLOEXEC as i32;
            unsafe { libc::close_range(3, u32::MAX, flags) };
        }
        let decoder = Self {
            ctx,
            codec,
            packet: Packet(unsafe { av_packet_alloc() }),
            vaapi,
            hardware: vaapi,
            stream: Vec::new(),
            reported: None,
            history: None,
            bytes: 0,
        };
        ensure!(!decoder.packet.0.is_null(), "allocating video packet");
        Ok(decoder)
    }
    pub fn decode(&mut self, data: &[u8]) -> Result<Frame> {
        let len = data.len();
        ensure!(
            (1..=VIDEO_LIMIT).contains(&len),
            "Invalid frame length {len}"
        );
        // Another encoder took over, which starts from nothing.
        if let Some(codec) = announced(data).filter(|codec| *codec != self.codec) {
            *self = Self::open(codec, self.hardware)?;
        }
        if let Some(stream) = restart_point(self.codec, data) {
            if self.deserves_another_chance(stream) {
                *self = Self::open(self.codec, true)?;
            }
            self.stream = stream.to_vec();
            self.history = Some(Vec::new());
            self.bytes = 0;
        }
        let ptr = NonNull::new(unsafe { frostlight_packet(self.packet.0, len as i32) })
            .context("allocating video packet")?;
        // av_new_packet owns the payload and initializes the required padding.
        unsafe { ptr.as_ptr().copy_from_nonoverlapping(data.as_ptr(), len) };
        if self.vaapi {
            match self.accelerated(len) {
                Ok(frame) => return Ok(frame),
                Err(err) => self.recover(err)?,
            }
        }
        self.picture(self.packet.0)
    }
    // Few decoders know 4:4:4, but it may be over.
    fn deserves_another_chance(&self, stream: &[u8]) -> bool {
        !self.vaapi && self.hardware && stream != self.stream
    }
    fn picture(&self, packet: Ptr) -> Result<Frame> {
        ensure!(
            unsafe { avcodec_send_packet(self.ctx, packet) } >= 0,
            "Video packet rejected"
        );
        let frame = self
            .receive()?
            .context("No picture in low-delay video packet")?;
        ensure!(
            self.receive()?.is_none(),
            "Multiple pictures in one video packet"
        );
        Ok(frame)
    }
    fn accelerated(&mut self, len: usize) -> Result<Frame> {
        let frame = self.picture(self.packet.0)?;
        if self.reported != Some(frame.size) {
            self.reported = Some(frame.size);
            let (Size(w, h), codec) = (frame.size, self.codec);
            eprintln!("{codec} VAAPI decoded {w}x{h}");
        }
        self.bytes += len;
        let room = |history: &Vec<_>| history.len() < MAX_GOP && self.bytes <= MAX_HISTORY;
        self.history = self.history.take().filter(room);
        if let Some(history) = &mut self.history {
            let packet = Packet(unsafe { av_packet_clone(self.packet.0) });
            ensure!(!packet.0.is_null(), "retaining compressed reference");
            history.push(packet);
        }
        Ok(frame)
    }
    fn recover(&mut self, err: anyhow::Error) -> Result<()> {
        let Some(history) = self.history.take() else {
            // Reconnects, and then it is software from the start.
            GAVE_UP.store(true, Ordering::Relaxed);
            let err = format!("VAAPI: {err}");
            return Err(io::Error::new(io::ErrorKind::ConnectionReset, err).into());
        };
        let count = history.len();
        eprintln!("VAAPI: {err}. Restoring {count} packets in software");
        self.vaapi = false;
        unsafe {
            avcodec_free_context(&mut self.ctx);
            self.ctx = frostlight_decoder(self.codec == Codec::Hevc, false);
        }
        ensure!(!self.ctx.is_null(), "Software decoder unavailable");
        for packet in history {
            self.picture(packet.0)
                .context("Restoring reference picture")?;
        }
        Ok(())
    }
    fn receive(&self) -> Result<Option<Frame>> {
        let share = self.vaapi && SHARES.load(Ordering::Relaxed);
        let mut f = Frame {
            raw: unsafe { av_frame_alloc() },
            shared: if share {
                unsafe { av_frame_alloc() }
            } else {
                null_mut()
            },
            size: Size(0, 0),
            color: SDL_COLORSPACE_YUV_DEFAULT,
        };
        ensure!(!f.raw.is_null(), "allocating video frame");
        let result = unsafe {
            let Size(w, h) = &mut f.size;
            frostlight_receive(self.ctx, f.raw, f.shared, w, h, &mut f.color)
        };
        ensure!(result >= 0, "{} decode error {result}", self.codec);
        if result == 1 {
            unsafe { av_frame_free(&mut f.shared) };
        }
        Ok((result > 0).then_some(f))
    }
}

#[test]
fn missing_or_unrelated_video_devices_use_software() -> Result<()> {
    let root = tempfile::tempdir()?;
    let devices = root.path().join("video4linux");
    assert!(!avd_available(&devices));
    let video = devices.join("video0");
    std::fs::create_dir_all(&video)?;
    assert!(!avd_available(&devices));
    std::fs::write(video.join("name"), "USB Camera\n")?;
    assert!(!avd_available(&devices));
    std::fs::write(video.join("name"), "avd\n")?;
    assert!(avd_available(&devices));
    Ok(())
}

#[test]
fn software_replays_references_without_a_gpu() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Two blue 16x16 frames (libx264, zerolatency), with a software context
    // standing in for the first decoder.
    let idr = STANDARD.decode(
        "AAAAAQkQAAAAAWdkAAqssj2AiAAAAwAIAAADAYR4kTJAAAAAAWjrw8siwAAAAWWIhAS//ujJ/MsteeZ1GomWWg+d",
    )?;
    let predicted = STANDARD.decode("AAAAAQkwAAABQZo7EEv//uA=")?;
    let start = || -> Result<_> {
        let mut decoder = Decoder::open(Codec::H264, false)?;
        decoder.vaapi = true;
        decoder.reported = Some(Size(16, 16)); // Suppress hardware diagnostics for this stand-in.
        let first = decoder.decode(&idr)?;
        assert_eq!(decoder.kept(), Some(1));
        Ok((decoder, first))
    };
    let (mut decoder, first) = start()?;
    decoder.give_up();
    let second = decoder.decode(&predicted)?;
    assert!(!decoder.vaapi && decoder.history.is_none());
    assert!(unsafe { frostlight_same_picture(first.raw, second.raw) });

    // A long video keeps its decoder. There is only nothing to replay then,
    // until the next keyframe.
    for full in [
        |d: &mut Decoder| d.bytes = MAX_HISTORY,
        |d: &mut Decoder| {
            let packet = || Packet(unsafe { av_packet_alloc() });
            d.history = Some(std::iter::repeat_with(packet).take(MAX_GOP).collect());
        },
    ] {
        let (mut decoder, _) = start()?;
        full(&mut decoder);
        decoder.decode(&predicted)?;
        assert!(decoder.vaapi && decoder.kept().is_none());
        decoder.decode(&predicted)?;
        decoder.decode(&idr)?;
        assert!(decoder.vaapi && decoder.kept() == Some(1));
        full(&mut decoder);
        decoder.decode(&predicted)?;
        decoder.give_up();
        let error = decoder.decode(&predicted).err().unwrap();
        let cause = error.downcast_ref::<io::Error>().map(io::Error::kind);
        assert_eq!(cause, Some(io::ErrorKind::ConnectionReset));
        assert!(GAVE_UP.swap(false, Ordering::Relaxed));
    }
    Ok(())
}

#[cfg(test)]
impl Decoder {
    /// It takes nothing more from now on.
    fn give_up(&self) {
        unsafe { avcodec_send_packet(self.ctx, null_mut()) };
    }
    fn kept(&self) -> Option<usize> {
        self.history.as_ref().map(Vec::len)
    }
}

// Synthetic 16x16 Annex B IDR with a BT.709 matrix in its SPS.
pub fn tiny() -> Result<Frame> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let packet = STANDARD.decode(
        "AAAAAWdkAAqssj2AtQICAUAAAAMAQAAADKPEiZIAAAABaOvAQyyLAAABZYiEOv7mwPmWV/gbf5L/PRgSoQ==",
    )?;
    Decoder::open(Codec::H264, false)?.decode(&packet)
}

// Exercise real first-frame decode without SDL initialization or a remote session.
pub fn verify() -> Result<()> {
    let frame = tiny()?;
    ensure!(
        frame.size == Size(16, 16)
            && frame.color.0 == sdl3_sys::everything::SDL_COLORSPACE_BT709_LIMITED.0,
        "FFmpeg native h264 decoder failed the BT.709 first-frame check"
    );
    Ok(())
}

#[test]
fn video_matrix() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    verify()?;
    // Same swatch without color metadata, as on older hosts.
    let packet = STANDARD.decode(
        "AAAAAWdkAAqssj2AiAAAAwAIAAADAZR4kTJAAAAAAWjrwEMsiwAAAWWIhDr+5sD5lldV43+oFD0r+OE=",
    )?;
    let frame = Decoder::open(Codec::H264, false)?.decode(&packet)?;
    assert_eq!(frame.size, Size(16, 16));
    assert_eq!(
        frame.color.0,
        sdl3_sys::everything::SDL_COLORSPACE_BT601_LIMITED.0
    );
    Ok(())
}

// The same picture from a Mac's encoder in every way we can ask for, and as
// older hosts send small windows. Colors rise and fall like in tests/video.m.
#[cfg(test)]
const FROM_A_MAC: [&str; 4] = [
    "AAAAASdkADKsExQRDDeBBhGagQEAg8IBCEYAAAABKO48sAAAAAEluABAAIV/qhyEg/h+wuOCVoFC71/1ZsYjzm1d\
     +rbqLs++fB6ps9km5vQL0v/CHHdfmkRgA+8jMaY7RswV3y3XZId/z5/wwiGzzYgJqDQbRZh77GHg4PXVnbHevCts\
     uOYCkODEXDZGkaRof9qjopqMgML5iIseZBD9iGC1qwCAHokSbTW8d/dPrenuYn84MUZ+WHyoIQE/R9V1/OOAWuhB\
     4yMFSusxw8bg7NCV3Xoc+llBZi2kZK5aaYjgxY8c0Vielbd7M3sLjLLNaoFw5waYhGcQ5fOC6exFDMR1GoLqEZNf\
     X2moVxQeADVibKpyyICPhRUcO/BzO8lwU0Qyd5qGbNa4v0ImmMDtqmeAAAgf8ONXke/JbhGamJDwTfDkZqWSgA==",
    "AAAAAUABDAH//wFgAAADALAAAAMAAAMAtxcCQAAAAAFCAQEBYAAAAwCwAAADAAADALegFCBBwY+IF7kWRS/8ufxP\
     6moEBAIBAAAAAUQBwHLwUyQAAAABTgEFMkdWStxcTEM/lO/FETzRQ6gBAAADAAEDAAADAAECBfXhAAsAAAMAAAMA\
     ABcgDAORPwEN/////4AAAAABKAGvBqhHjJW9vSLLPZ3ZnxrIb+R+alBi2ETr/cKgi4Tky85tVE2kCvCHZdJ7363G\
     nEibXHN5xi/BPzv2l8i39IMH9bsbAXZ+yMxqjvlTLHCEeklsQIf5a6PlMlF0kn9E7ymQX04/L7HXBO9UeYfP2J7d\
     Cx6TpxQPz/Nv/sP8D/cjT9oGf0brs2gSpGZua30FiR4GEg66AqeUq4KxcDtoGssEkirWTGzEZVZlwFIbZWs5ta/a\
     nt9T2L399HTMISsI1+HvxzNs3Fkl3bqZUs52bRykTOC68pXPVlHSBQ1fm/+w//LI79DIv7WAv+rnC46En/u36he9\
     x4fQWtAcZYiHRJsAj3O6FuuusYOzNC54e36Z/HUMfDEG4g2ZGYNTCnbpODDWdXZPiIoeiN/9HVye0fc9LdRVWqUg\
     HHVIroYYN/yGAz4SFbl1CLx2bAQxhQ3oXlhPEljgaykRRptvq1ecX/+DHRBp/zP/Yf/lcR2bPQ/PVXatn72ljL2o\
     5av4n6qrDwyQ67oSqodXee/60f3fayOLjYLTkURR3PrtnB3WT9dWSw7nqAAq3A5t7oHnktsLMFsuo656BXOb9j/c\
     73x2PWGoLjMYQRFkPfMbRdtbv3kkjs1typxGgVKZvCY3KEFzVvN5lAw8HUd7UMgvMie6FgBQjSecRjcfSnsZCO4c\
     xi+wzv/+l9wuyFkbFH+A",
    "AAAAAUABDAH//wQIAAADAL4IAAADAAC3FwJAAAAAAUIBAQQIAAADAL4IAAADAAC3kAKECDgYfEC9yLIpf+XP4n9T\
     UCAgEAgAAAABRAHAcvBTJAAAAAFOAQUyR1ZK3FxMQz+U78URPNFDqAEAAAMAAQMAAAMAAQIF9eEACwAAAwAAAwAA\
     FyoMA5E/AQ3/////gAAAAAEoAa8GqE2Olb29Iss9ndmfGshv5H5qUGLYROv9wqCLhOTLzm1UTaQK8Idl0nvfrcac\
     SJtcc3nGL8E/O/aXyLf0gwf1uprM5LDdUAaMy3vFqktp+TMQaSE/42GcSrYTJGdyBnmgzFHMf5pGaWQjAe5y4pUU\
     Wef0YjryFqe0wAdw9xE2oqXliU0h6ZoWooXVwryFqyhguIvg5ypRWFqxs/HcL+Qi9igeil57jW5ch8Wk4zmfZ+FA\
     KX33XZtAlSMzc1voLEjwMJB10BU8pVwVi4HbQNZYJJFWsmNmIyqzLgKQ2ytZza1+1Pb6nsVZBWoVLBypRqpIJo/R\
     Y9Q4KDYgyneaZZV7wnTIenhFKNmpO3dniq1/EP/TP+WATSz5IVVtIxAQVFMjk2d/JIqO/du2WC6IRflP9oarsBfS\
     BSGs2OkEvKZKjhF0T0blpAwCQaJXWzveIB6ztF45lfwl7f/zw+icZFr/6D9/2EL2/0Ba0BxliIdEmwCPc7oW666x\
     g7M0Lnh7fpn8dQx8MQbiDZkZg1MKduk4MNZ1dk+Iih6I3/0dXJ7R9z0t1FVapSAcdUiuhhg3/IYDPhIVuXUIvHZs\
     BDGFDeheWE8SWOBqOLY/tYqHO9iyKNJM1NL3AAsvY97qrNVTQ6rPkxQ98JUBW+h0LAxiP2dRabxNPIw13f81nRm4\
     uB2K9wo4kslHJzwJWdnW37P3tvEzxTyBPWt9Fv1VghJ4NUSogdmKBuH1hXLeDJDruhKqh1d57/rR/d9rI4uNgtOR\
     RFHc+u2cHdZP11ZLDueoACrcDm3ugeeS2wswWy6jrnoGSVINfVCldwKYSE4Cvmg/tHglMH3Z/jyZhdRu/SUhqXhh\
     T5LDUFQUbJcGfM+fIEpF6pCF7fX7GyIHizQ4xjpl27PZh7GVZIa8ptiIgD3piL8FRFAACt3Iuu1k0/fvmWU7EJSK\
     a4UDCwWzAJgimlvrED7DYEYdcHA9aO5jjsaLfY/WpYqlMTF9UGp67cc87AKCHDn+uNhg7+xFc7wJa62B1SdwFENV\
     o+NjEhGfoDyIoOGaSoaz7/+RtHY0s3kDIo2J50LkV6WdpBN9+uovlFi/l+cWHJ/gUIUXi09fEcwuW4VFT//kfcLs\
     hZGxR/g=",
    "AAAAASdkADKsExQRDDeBBhGbgQEAg8IBCEYAAAABKO48sAAAAAEluABAAIV/qk2DiuaeaAljlQuewWb1PJFPyVub\
     raE0rdMl/C+fB6kuXRBMe0XWcsLKPR+R+1Lbn8Nb/SbkEQ5UNBcWIg4hYLhu4mvw2Yt3kh87PSxytgrIBN1b6hcL\
     +nawinXifcaYkZbnue8ztMmff6OUHNDLJphooSFIIxriWAAe4cT+YPTPtlXWzDthz+nHWFLI7h0bN6XSyuPL2cUC\
     Vl5I6l8Vvl3n2kUU3PfrfSv4EtLSJeRjSZaXSm9ERqo4G6GfpsLhB82kiApJdIoJYuwnWXSnxDarRmQ59/nou+Gs\
     D252gQH8g8MJfhfmwFN8yFL87PglwTC4XNJ/8xdZZmJFPjY5SHk2DEPV/5ZubqRK83ggvENu01W6tAAMtIWvkKh+\
     v9kABSDiuk4=",
];
#[cfg(test)]
pub(super) fn from_a_mac() -> Result<Vec<Frame>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut decoder = Decoder::open(Codec::H264, false)?;
    let mut decode = |text| decoder.decode(&STANDARD.decode(text)?);
    FROM_A_MAC.into_iter().map(&mut decode).collect()
}

#[test]
fn the_mac_may_change_its_encoder() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let packets = FROM_A_MAC.map(|text| STANDARD.decode(text).unwrap());
    let mut decoder = Decoder::open(Codec::H264, false)?;
    use Codec::*;
    for (i, codec) in [(1, Hevc), (0, H264), (2, Hevc), (1, Hevc), (3, H264)] {
        assert_eq!(announced(&packets[i]), Some(codec));
        assert!(restart_point(codec, &packets[i]).is_some());
        let frame = decoder.decode(&packets[i])?;
        assert_eq!((decoder.codec, frame.size), (codec, Size(64, 64)));
        use sdl3_sys::everything::*;
        let full = [SDL_COLORSPACE_BT709_LIMITED, SDL_COLORSPACE_BT709_FULL];
        assert_eq!(frame.color.0, full[usize::from(i == 3)].0);
    }
    // Hardware that gave up gets another chance with another kind of picture.
    let [hevc, sharp] = [1, 2].map(|i| restart_point(Hevc, &packets[i]).unwrap());
    decoder.decode(&packets[1])?;
    assert!(!decoder.deserves_another_chance(sharp));
    decoder.hardware = true;
    assert!(decoder.deserves_another_chance(sharp) && !decoder.deserves_another_chance(hevc));
    // Pictures that build on others don't say what they are.
    assert_eq!(announced(&[0, 0, 0, 1, 0x02, 0x01, 0xd0]), None);
    assert_eq!(announced(&[0, 0, 0, 1, 0x21, 0xe0, 0x04]), None);
    Ok(())
}

#[test]
fn replay_boundaries() {
    let h264 = |data| restart_point(Codec::H264, data);
    let whole = [0, 0, 0, 1, 0x67, 2, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65];
    assert_eq!(h264(&whole), Some(&whole[4..6]));
    assert_eq!(h264(&[0, 0, 1, 0x65]), None);
    assert_eq!(h264(&[0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x41]), None);
    assert_eq!(
        h264(&[0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 3, 1, 0x65]),
        None
    );
    let hevc = |kinds: &[u8]| {
        let unit = |kind| [0, 0, 1, kind << 1, 1];
        let data = kinds.iter().copied().flat_map(unit).collect::<Vec<_>>();
        restart_point(Codec::Hevc, &data).is_some_and(|sps| *sps == [33 << 1, 1])
    };
    assert!(hevc(&[32, 33, 34, 39, 19]) && hevc(&[32, 33, 34, 20]));
    assert!(!hevc(&[19]) && !hevc(&[32, 33, 34, 1]));
}

#[test]
#[ignore = "requires an AVD device and ffmpeg with libx264 and libx265"]
fn avd_equivalence() -> Result<()> {
    let mut software = Decoder::open(Codec::H264, false)?;
    let mut auto = Decoder::new()?;
    assert!(auto.vaapi, "expected auto to open VAAPI on AVD");
    let mut child = std::process::Command::new("ls");
    let child = child.args(["-l", "/proc/self/fd"]).output()?;
    let open = String::from_utf8(child.stdout)?;
    let device = |line: &str| line.contains("/dev/video") || line.contains("/dev/dri");
    assert!(!open.is_empty() && !open.lines().any(device), "{open}");
    let own = "aud=1:repeat-headers=1:bframes=0:open-gop=0:log-level=none";
    let encoders = [
        ("h264", "libx264", "sliced-threads=0:aud=1", 9),
        ("hevc", "libx265", own, 0x46),
    ];
    for (format, encoder, own, delimiter) in encoders {
        for (clip, size) in ["1280x800", "2850x1778", "1280x800"]
            .into_iter()
            .enumerate()
        {
            let gop = if clip == 0 { 60 } else { 600 };
            let output = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i"])
                .arg(format!("testsrc2=size={size}:rate=60"))
                .args(["-frames:v", "120", "-pix_fmt", "yuv420p"])
                .args(["-colorspace", "bt709", "-c:v", encoder, "-threads", "3"])
                .args(["-preset", "veryfast", "-b:v", "8M", "-tune", "zerolatency"])
                .arg(format!("-{}-params", encoder.strip_prefix("lib").unwrap()))
                .arg(format!("{own}:keyint={gop}:scenecut=0"))
                .args(["-f", format, "-"])
                .output()?;
            ensure!(output.status.success(), "synthetic FFmpeg encode failed");
            let data = output.stdout;
            let mut offsets: Vec<_> = data
                .windows(5)
                .enumerate()
                .filter_map(|(i, w)| (w == [0, 0, 0, 1, delimiter]).then_some(i))
                .collect();
            assert_eq!(offsets.len(), 120);
            offsets.push(data.len());
            for (i, pair) in offsets.windows(2).enumerate() {
                let input = &data[pair[0]..pair[1]];
                if clip == 2 && i == 77 {
                    assert_eq!(auto.kept(), Some(77));
                    auto.give_up(); // fall back partway through a reference chain
                }
                let a = software.decode(input)?;
                let b = auto.decode(input)?;
                assert_eq!(auto.vaapi, clip < 2 || i < 77);
                if clip == 0 && i == 60 {
                    assert_eq!(auto.kept(), Some(1));
                }
                assert_eq!(a.color.0, b.color.0);
                assert!(
                    unsafe { frostlight_same_picture(a.raw, b.raw) },
                    "mismatch in {format} at {size} frame {i}"
                );
            }
        }
    }
    Ok(())
}
