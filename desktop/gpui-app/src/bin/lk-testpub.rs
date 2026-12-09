//! Publicador de video sintético (barras de color que se desplazan) para probar el receptor GPUI.
//! Uso: LIVEKIT_URL=ws://127.0.0.1:7880 LIVEKIT_TOKEN=<jwt> lk-testpub
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_source::RtcAudioSource;
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_source::native::NativeVideoSource;
use std::time::{Duration, Instant};

const W: u32 = 1280;
const H: u32 = 720;

#[tokio::main]
async fn main() {
    let url = std::env::var("LIVEKIT_URL").expect("LIVEKIT_URL");
    let token = std::env::var("LIVEKIT_TOKEN").expect("LIVEKIT_TOKEN");
    let (room, _events) = Room::connect(&url, &token, RoomOptions::default()).await.expect("conectar");
    let source = NativeVideoSource::new(VideoResolution { width: W, height: H }, false);
    let track = LocalVideoTrack::create_video_track("testpub", RtcVideoSource::Native(source.clone()));
    room.local_participant()
        .publish_track(
            LocalTrack::Video(track),
            TrackPublishOptions { source: TrackSource::Camera, ..Default::default() },
        )
        .await
        .expect("publicar");
    // Audio: tono de 440 Hz mono a 48 kHz, en bloques de 10 ms.
    let asrc = livekit::webrtc::audio_source::native::NativeAudioSource::new(livekit::webrtc::audio_source::AudioSourceOptions::default(), 48_000, 1, 1000);
    let atrack = LocalAudioTrack::create_audio_track("tono", RtcAudioSource::Native(asrc.clone()));
    room.local_participant()
        .publish_track(LocalTrack::Audio(atrack), TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() })
        .await
        .expect("publicar audio");
    tokio::spawn(async move {
        let mut phase = 0.0f32;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        loop {
            tick.tick().await;
            let data: Vec<i16> = (0..480)
                .map(|_| {
                    phase = (phase + 440.0 / 48_000.0).fract();
                    ((phase * std::f32::consts::TAU).sin() * 8000.0) as i16
                })
                .collect();
            let _ = asrc.capture_frame(&livekit::webrtc::audio_frame::AudioFrame { samples_per_channel: 480, data: std::borrow::Cow::Owned(data), sample_rate: 48_000, num_channels: 1 }).await;
        }
    });
    eprintln!("lk-testpub: publicando {W}x{H}@30 en {}", room.name());
    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(33));
    loop {
        tick.tick().await;
        let mut buf = I420Buffer::new(W, H);
        let (sy, su, sv) = buf.strides();
        let (y, u, v) = buf.data_mut();
        let shift = (start.elapsed().as_millis() / 8) as usize;
        for row in 0..H as usize {
            for col in 0..W as usize {
                y[row * sy as usize + col] = (((col + shift) / 40) % 8 * 32) as u8;
            }
        }
        for row in 0..(H / 2) as usize {
            for col in 0..(W / 2) as usize {
                u[row * su as usize + col] = (((col * 2 + shift) / 40 % 8) * 32) as u8;
                v[row * sv as usize + col] = (255 - ((col * 2 + shift) / 40 % 8) * 32) as u8;
            }
        }
        source.capture_frame(&VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: start.elapsed().as_micros() as i64,
            frame_metadata: None,
            buffer: buf,
        });
    }
}
