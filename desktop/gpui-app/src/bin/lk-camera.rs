//! Publica la cámara (v4l2 vía nokhwa) y el micrófono (cpal) reales a LiveKit.
//! Uso: LIVEKIT_URL=ws://127.0.0.1:7880 LIVEKIT_TOKEN=<jwt> lk-camera
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_source::native::NativeVideoSource;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType, Resolution};
use nokhwa::Camera;
use std::borrow::Cow;
use std::time::Instant;

const W: u32 = 1280;
const H: u32 = 720;

/// RGB24 -> I420 (BT.601 limitado). Suficiente para el spike; luego se sustituye por libyuv.
fn rgb_to_i420(rgb: &[u8], w: usize, h: usize, buf: &mut I420Buffer) {
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data_mut();
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * 3;
            let (r, g, b) = (rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32);
            y[row * sy as usize + col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if row % 2 == 0 && col % 2 == 0 {
                let o = (row / 2) * su as usize + col / 2;
                u[o] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                v[(row / 2) * sv as usize + col / 2] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    }
}

#[tokio::main]
async fn main() {
    let url = std::env::var("LIVEKIT_URL").expect("LIVEKIT_URL");
    let token = std::env::var("LIVEKIT_TOKEN").expect("LIVEKIT_TOKEN");
    let (room, _events) = Room::connect(&url, &token, RoomOptions::default()).await.expect("conectar");
    let lp = room.local_participant();

    // --- Audio: cpal -> NativeAudioSource ---
    let host = cpal::default_host();
    let mic = host.default_input_device().expect("sin micrófono");
    let cfg = mic.default_input_config().expect("config de micrófono");
    let (rate, ch) = (cfg.sample_rate(), cfg.channels());
    eprintln!("mic: {:?} {rate} Hz {ch} canales ({:?})", mic.description().map(|d| d.name().to_string()), cfg.sample_format());
    let asrc = NativeAudioSource::new(AudioSourceOptions::default(), rate, ch as u32, 1000);
    let atrack = LocalAudioTrack::create_audio_track("mic", RtcAudioSource::Native(asrc.clone()));
    lp.publish_track(LocalTrack::Audio(atrack), TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() })
        .await
        .expect("publicar audio");
    let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
    let stream = mic
        .build_input_stream(
            cfg.config(),
            move |data: &[f32], _| {
                let _ = atx.send(data.iter().map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).collect());
            },
            |e| eprintln!("mic error: {e}"),
            None,
        )
        .expect("abrir micrófono (se asume f32)");
    stream.play().expect("iniciar micrófono");
    tokio::spawn(async move {
        let (mut n, mut peak) = (0usize, 0i16);
        let mut t0 = Instant::now();
        while let Some(d) = arx.recv().await {
            n += d.len() / ch as usize;
            peak = peak.max(d.iter().map(|s| s.saturating_abs()).max().unwrap_or(0));
            let frame = AudioFrame { samples_per_channel: (d.len() / ch as usize) as u32, data: Cow::Owned(d), sample_rate: rate, num_channels: ch as u32 };
            let _ = asrc.capture_frame(&frame).await;
            if t0.elapsed().as_secs() >= 2 {
                eprintln!("audio: {:.0} muestras/s, pico {peak}", n as f32 / t0.elapsed().as_secs_f32());
                (n, peak, t0) = (0, 0, Instant::now());
            }
        }
    });

    // --- Video: nokhwa (hilo propio, bloqueante) -> NativeVideoSource ---
    let vsrc = NativeVideoSource::new(VideoResolution { width: W, height: H }, false);
    let vtrack = LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(vsrc.clone()));
    lp.publish_track(LocalTrack::Video(vtrack), TrackPublishOptions { source: TrackSource::Camera, ..Default::default() })
        .await
        .expect("publicar video");
    let index: u32 = std::env::var("CAMERA_INDEX").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    std::thread::spawn(move || {
        let fmt = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(
            nokhwa::utils::CameraFormat::new(Resolution::new(W, H), nokhwa::utils::FrameFormat::MJPEG, 30),
        ));
        let mut cam = Camera::new(CameraIndex::Index(index), fmt).expect("abrir cámara");
        cam.open_stream().expect("iniciar cámara");
        let f = cam.camera_format();
        eprintln!("cámara {index}: {}x{}@{} {:?}", f.width(), f.height(), f.frame_rate(), f.format());
        let (w, h) = (f.width(), f.height());
        let (mut n, mut t0, start) = (0u32, Instant::now(), Instant::now());
        loop {
            let Ok(frame) = cam.frame() else { continue };
            let Ok(rgb) = frame.decode_image::<RgbFormat>() else { continue };
            let mut buf = I420Buffer::new(w, h);
            rgb_to_i420(rgb.as_raw(), w as usize, h as usize, &mut buf);
            vsrc.capture_frame(&VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: start.elapsed().as_micros() as i64, frame_metadata: None, buffer: buf });
            n += 1;
            if t0.elapsed().as_secs() >= 2 {
                eprintln!("cámara: {:.1} fps publicados", n as f32 / t0.elapsed().as_secs_f32());
                (n, t0) = (0, Instant::now());
            }
        }
    });
    eprintln!("publicando en la sala {}; Ctrl+C para salir", room.name());
    tokio::signal::ctrl_c().await.ok();
}
