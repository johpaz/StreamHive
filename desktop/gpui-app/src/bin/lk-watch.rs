//! Observador de la sala: lista pistas recibidas y cuenta frames de video y muestras de audio por
//! participante durante N segundos (por defecto 8). Uso: LIVEKIT_URL=… LIVEKIT_TOKEN=… lk-watch [segundos]
use futures::StreamExt;
use livekit::prelude::*;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let url = std::env::var("LIVEKIT_URL").expect("LIVEKIT_URL");
    let token = std::env::var("LIVEKIT_TOKEN").expect("LIVEKIT_TOKEN");
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(8);
    let (_room, mut events) = Room::connect(&url, &token, RoomOptions::default()).await.expect("conectar");
    let counters: Arc<std::sync::Mutex<Vec<(String, Arc<AtomicU64>)>>> = Arc::default();
    let c2 = counters.clone();
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let RoomEvent::TrackSubscribed { track, participant, publication } = event {
                let name = format!("{} {:?}", participant.identity(), publication.source());
                let n = Arc::new(AtomicU64::new(0));
                c2.lock().unwrap().push((name, n.clone()));
                match track {
                    RemoteTrack::Video(v) => {
                        tokio::spawn(async move {
                            let mut s = NativeVideoStream::new(v.rtc_track());
                            while s.next().await.is_some() {
                                n.fetch_add(1, Ordering::Relaxed);
                            }
                        });
                    }
                    RemoteTrack::Audio(a) => {
                        tokio::spawn(async move {
                            let mut s = NativeAudioStream::new(a.rtc_track(), 48_000, 1);
                            while let Some(f) = s.next().await {
                                n.fetch_add(f.samples_per_channel as u64, Ordering::Relaxed);
                            }
                        });
                    }
                }
            }
        }
    });
    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
    for (name, n) in counters.lock().unwrap().iter() {
        println!("{name}: {} por segundo", n.load(Ordering::Relaxed) / secs);
    }
}
