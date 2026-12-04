//! Receptor de video de LiveKit (SDK Rust) para el spike de la Fase 0.
//! Corre en su propio hilo con un runtime de Tokio y entrega frames BGRA por un canal.
use futures::StreamExt;
use livekit::prelude::*;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::VideoBuffer;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use std::sync::mpsc;

pub struct BgraFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Conecta a la sala y reenvía el último frame de cada pista de video suscrita.
pub fn spawn_receiver(url: String, token: String) -> mpsc::Receiver<BgraFrame> {
    let (tx, rx) = mpsc::sync_channel(2);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio");
        rt.block_on(async move {
            let (room, mut events) = match Room::connect(&url, &token, RoomOptions::default()).await {
                Ok(r) => r,
                Err(e) => return eprintln!("livekit: no se pudo conectar: {e}"),
            };
            eprintln!("livekit: conectado a la sala {}", room.name());
            while let Some(event) = events.recv().await {
                if let RoomEvent::TrackSubscribed { track: RemoteTrack::Video(video), participant, .. } = event {
                    eprintln!("livekit: video de {}", participant.identity());
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let mut stream = NativeVideoStream::new(video.rtc_track());
                        let (mut n, mut t0) = (0u32, std::time::Instant::now());
                        while let Some(frame) = stream.next().await {
                            n += 1;
                            if t0.elapsed().as_secs() >= 2 {
                                eprintln!("livekit: {:.1} fps recibidos", n as f32 / t0.elapsed().as_secs_f32());
                                (n, t0) = (0, std::time::Instant::now());
                            }
                            let Some(i420) = frame.buffer.as_i420() else {
                                eprintln!("livekit: buffer no I420 ({:?})", frame.buffer.buffer_type());
                                continue;
                            };
                            let (w, h) = (i420.width(), i420.height());
                            let (y, u, v) = i420.data();
                            let (sy, su, sv) = i420.strides();
                            let mut data = vec![0u8; (w * h * 4) as usize];
                            // libyuv "ARGB" = bytes B,G,R,A en memoria, el orden que espera GPUI.
                            yuv_helper::i420_to_argb(y, sy, u, su, v, sv, &mut data, w * 4, w as i32, h as i32);
                            // Si la UI va atrasada se descarta el frame: nunca se acumula latencia.
                            let _ = tx.try_send(BgraFrame { width: w, height: h, data });
                        }
                    });
                }
            }
        });
    });
    rx
}
