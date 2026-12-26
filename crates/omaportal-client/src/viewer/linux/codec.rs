use crate::protocol::{H264, HEVC, HEVC_444, Size, wire::VIDEO_LIMIT};
use crate::viewer::video::{Codec, announced, units};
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
    fn omaportal_same_picture(a: Ptr, b: Ptr) -> bool;
    fn omaportal_codec_abi() -> bool;
    fn omaportal_has_hevc() -> bool;
    fn omaportal_decoder(hevc: bool, vaapi: bool) -> Ptr;
    fn avcodec_free_context(ctx: *mut Ptr);
    fn av_packet_alloc() -> Ptr;
    fn av_packet_clone(packet: Ptr) -> Ptr;
    fn av_packet_free(pkt: *mut Ptr);
    fn av_frame_alloc() -> Ptr;
    fn av_frame_free(frame: *mut Ptr);
    fn omaportal_packet(pkt: Ptr, len: i32) -> *mut u8;
    fn avcodec_send_packet(ctx: Ptr, pkt: Ptr) -> i32;
    fn omaportal_receive(
        ctx: Ptr,
        frame: Ptr,
        shared: Ptr,
        w: *mut i32,
        h: *mut i32,
        color: *mut SDL_Colorspace,
    ) -> i32;
    fn omaportal_copied(frame: Ptr) -> bool;
    fn omaportal_upload(texture: *mut SDL_Texture, frame: Ptr) -> bool;
    fn omaportal_gpu(renderer: *mut SDL_Renderer) -> Ptr;
    fn omaportal_gpu_imports(gpu: Ptr) -> bool;
    fn omaportal_gpu_draw(gpu: Ptr, target: *mut SDL_Texture, frame: Ptr) -> bool;
    fn omaportal_gpu_free(gpu: Ptr);
}

/// What to ask the Mac for. HEVC takes it a fifth of the time, and knows no
/// limit that a window could reach.
pub fn wanted(sharp: bool) -> i32 {
    let avoid = std::env::var("OMAPORTAL_CODEC").as_deref() == Ok("h264");
    match (!avoid && unsafe { omaportal_has_hevc() }, sharp) {
        (false, _) => H264,
        (true, false) => HEVC,
        (true, true) => HEVC_444,
    }
}
#[cfg(test)]
pub const KNOWS_HEVC: bool = true;

// Whether the window can show pictures from video memory. It opens before,
// during or after the first picture, and until then they are copied.
static SHARES: AtomicBool = AtomicBool::new(false);

/// Draws pictures with SDL's own OpenGL context.
pub struct Gpu(Ptr);
impl Gpu {
    pub unsafe fn new(renderer: *mut SDL_Renderer) -> Option<Self> {
        let gpu = unsafe { omaportal_gpu(renderer) };
        let shares = !gpu.is_null() && unsafe { omaportal_gpu_imports(gpu) };
        SHARES.store(shares, Ordering::Relaxed);
        (!gpu.is_null()).then(|| Self(gpu))
    }
    /// Into a texture of the same size. SDL has to do it if this fails.
    pub unsafe fn draw(&self, target: *mut SDL_Texture, frame: &Frame) -> bool {
        let draw = |raw| unsafe { omaportal_gpu_draw(self.0, target, raw) };
        if !frame.shared.is_null() {
            if draw(frame.shared) {
                return true;
            }
            eprintln!("The GPU can't use pictures in video memory. Copying them");
            SHARES.store(false, Ordering::Relaxed);
        }
        unsafe { omaportal_copied(frame.raw) && draw(frame.raw) }
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        SHARES.store(false, Ordering::Relaxed);
        unsafe { omaportal_gpu_free(self.0) }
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
        unsafe { omaportal_upload(texture, self.raw) }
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
        let vaapi = match std::env::var("OMAPORTAL_DECODER").as_deref() {
            Ok("software") => false,
            Ok("vaapi") => true,
            _ => avd_available(std::path::Path::new("/sys/class/video4linux")),
        };
        Self::open(Codec::H264, vaapi && !GAVE_UP.load(Ordering::Relaxed))
    }
    /// Without help from the hardware.
    pub fn software() -> Result<Self> {
        Self::open(Codec::H264, false)
    }
    fn open(codec: Codec, vaapi: bool) -> Result<Self> {
        ensure!(
            unsafe { omaportal_codec_abi() },
            "FFmpeg libraries do not match the headers used to build Omaportal"
        );
        let ctx = unsafe { omaportal_decoder(codec == Codec::Hevc, vaapi) };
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
        let ptr = NonNull::new(unsafe { omaportal_packet(self.packet.0, len as i32) })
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
            self.ctx = omaportal_decoder(self.codec == Codec::Hevc, false);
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
            omaportal_receive(self.ctx, f.raw, f.shared, w, h, &mut f.color)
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
    assert!(unsafe { omaportal_same_picture(first.raw, second.raw) });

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
fn the_mac_may_change_its_encoder() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let packets = crate::viewer::video::FROM_A_MAC.map(|text| STANDARD.decode(text).unwrap());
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
                    unsafe { omaportal_same_picture(a.raw, b.raw) },
                    "mismatch in {format} at {size} frame {i}"
                );
            }
        }
    }
    Ok(())
}
