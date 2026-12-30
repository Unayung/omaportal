//! The screen of the phone, as it encodes it for Xcode. The phone only takes input while
//! somebody looks at it like this.
use super::{
    frames::{Frames, Picture},
    phone::Phone,
};
use anyhow::{Context, Result};
use idevice::{
    ReadWrite,
    core_device::{
        CallInfoBlob, DisplayServiceClient, RtpPacket, build_frame_ack, build_keyframe_request,
        build_liveness, build_rctl, build_screen_audio_offer, build_screen_video_offer,
        build_start_audio_parameters, build_start_video_parameters, is_rtcp,
    },
    tcp::handle::UdpSocketHandle,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// What Xcode says that it can do.
const FEATURES: u64 = 140;
const NAME: &str = "omaportal";

pub struct Screen {
    service: DisplayServiceClient<Box<dyn ReadWrite>>,
    /// Has to be there as long as the picture, which only comes along with it.
    _sound: UdpSocketHandle,
    video: UdpSocketHandle,
    size: (i32, i32),
    ours: u32,
}
impl Screen {
    /// Starts the sound, too. Without it, there is no session that a picture could join.
    pub async fn open(phone: &mut Phone, size: (i32, i32)) -> Result<Self> {
        let mut service: DisplayServiceClient<_> = phone.service().await?;
        let sound = phone.tunnel.bind_udp(0).await?;
        let video = phone.tunnel.bind_udp(0).await?;
        let here = phone.tunnel.host_ip().to_string();
        let there = phone.tunnel.peer_ip().to_string();
        // It wants to hear from a Mac.
        let caller = CallInfoBlob {
            call_id: 0,
            client_version: 1,
            device_type: "Mac17,7".into(),
            framework_version: "2205.3.1".into(),
            os_version: "25F71".into(),
            device_name: None,
            audio_device_uid: None,
        };
        let session = Uuid::new_v4();
        let ours = Uuid::new_v4().as_u128() as u32;
        let call = || Uuid::new_v4().to_string().to_uppercase();
        let offer = build_screen_audio_offer(&call(), &caller)?;
        let port = sound.local_port();
        let wish =
            build_start_audio_parameters(&here, port, &there, 50000, offer, FEATURES, session);
        service
            .start_media_stream(wish)
            .await
            .context("The iPhone shares no sound")?;
        let offer = build_screen_video_offer(&call(), &caller, ours)?;
        let port = video.local_port();
        let wish =
            build_start_video_parameters(&here, port, &there, 50001, offer, FEATURES, 1, session);
        if let Err(e) = service.start_media_stream(wish).await {
            let _ = service.stop_media_stream().await;
            return Err(e).context("The iPhone does not show its screen");
        }
        Ok(Self {
            service,
            _sound: sound,
            video,
            size,
            ours,
        })
    }

    /// Otherwise the phone stays on, and says that somebody looks at it.
    pub async fn close(&mut self) {
        let end = self.service.stop_media_stream();
        let _ = tokio::time::timeout(Duration::from_secs(3), end).await;
    }

    /// Takes pictures until one of the ends is gone. The phone wants to know which ones
    /// have arrived, and how it goes, or its pictures no longer fit together.
    pub async fn watch(
        &self,
        mut wanted: tokio::sync::mpsc::UnboundedReceiver<()>,
        mut seen: impl FnMut(Picture),
    ) {
        let mut frames = Frames::of((self.size.0 as u32, self.size.1 as u32));
        let mut port = 0;
        let mut theirs = 0;
        let (mut first, mut last, mut count) = (None, 0, 0u16);
        let (mut asked, mut asks) = (None::<Instant>, 0u8);
        let mut key = false;
        let start = Instant::now();
        let mut state = tokio::time::interval(Duration::from_millis(50));
        let mut sign = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                packet = self.video.recv() => {
                    let Ok(packet) = packet else { return };
                    if is_rtcp(&packet.data) {
                        continue;
                    }
                    let Some(rtp) = RtpPacket::parse(&packet.data) else { continue };
                    (port, theirs, last) = (packet.source_port, rtp.ssrc, rtp.sequence_number);
                    first.get_or_insert(last);
                    let picture = frames.push(&rtp);
                    if rtp.marker {
                        count = count.wrapping_add(1);
                        let ack = build_frame_ack(self.ours, rtp.timestamp);
                        let _ = self.video.send_to(port, ack).await;
                    }
                    if let Some(picture) = picture {
                        seen(picture);
                    }
                    key |= frames.broken;
                }
                wish = wanted.recv() => match wish {
                    Some(()) => key = true,
                    None => return,
                },
                _ = state.tick(), if port != 0 => {
                    let clock = start.elapsed().as_millis() as u16;
                    let ahead = last.wrapping_sub(first.unwrap_or(last));
                    let _ = self.video.send_to(port, build_rctl(self.ours, clock, count, ahead)).await;
                }
                _ = sign.tick(), if port != 0 => {
                    let _ = self.video.send_to(port, build_liveness(self.ours, NAME, &[])).await;
                }
            }
            // Each one is large.
            let again = asked.is_none_or(|at| at.elapsed() > Duration::from_millis(300));
            if key && port != 0 && again {
                (key, asked, asks) = (false, Some(Instant::now()), asks.wrapping_add(1));
                let ask = build_keyframe_request(self.ours, NAME, theirs, &[], asks);
                let _ = self.video.send_to(port, ask).await;
            }
        }
    }
}
