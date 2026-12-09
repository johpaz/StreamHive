//! Medios en vivo (Fase 3): conexión a la sala de LiveKit con el SDK de Rust y recepción del video
//! de cada participante. Los frames más recientes quedan en un mapa compartido; la UI los toma a
//! su ritmo y descarta los que no alcanza a pintar, de modo que nunca se acumula latencia.
use crate::audio_bus::Bus;
use crate::audio_out::Player;
use futures::StreamExt;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::prelude::*;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::VideoBuffer;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Un frame ya convertido al orden de bytes que espera GPUI (B, G, R, A).
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Último frame por identidad (compartido con el compositor). `fresh` marca los que la UI aún no ha pintado.
#[derive(Default)]
pub struct Frames {
    pub latest: HashMap<String, Arc<Frame>>,
    pub fresh: Vec<String>,
    /// Identidades cuyo video terminó: la UI debe dejar de mostrar su último frame.
    pub gone: Vec<String>,
}
pub type Shared = Arc<Mutex<Frames>>;

/// Sala conectada. Al soltarla se aborta la tarea y se cierra la conexión.
pub struct Live {
    pub frames: Shared,
    pub bus: Arc<Bus>,
    pub room: Arc<Room>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Live {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Clave de la pantalla compartida de una persona en `Frames` (distinta de la de su cámara).
pub fn screen_key(identity: &str) -> String {
    format!("{identity}#screen")
}

/// Convierte un frame I420 de libwebrtc a BGRA. `None` si el buffer no es I420.
fn to_bgra(frame: &livekit::webrtc::video_frame::BoxVideoFrame) -> Option<Frame> {
    let i420 = frame.buffer.as_i420()?;
    let (w, h) = (i420.width(), i420.height());
    let (y, u, v) = i420.data();
    let (sy, su, sv) = i420.strides();
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    // libyuv "ARGB" = bytes B,G,R,A en memoria.
    yuv_helper::i420_to_argb(y, sy, u, su, v, sv, &mut bgra, w * 4, w as i32, h as i32);
    Some(Frame { width: w, height: h, bgra })
}

/// Conecta y empieza a recibir. Debe llamarse dentro del runtime de red (tokio).
pub async fn connect(url: &str, token: &str, player: Option<Arc<Player>>, bus: Arc<Bus>) -> Result<Live, String> {
    let (room, mut events) = Room::connect(url, token, RoomOptions::default()).await.map_err(|e| format!("No se pudo entrar a la sala de medios: {e}"))?;
    let room = Arc::new(room);
    let frames: Shared = Arc::default();
    let shared = frames.clone();
    let keep = room.clone();
    let program_bus = bus.clone();
    let task = tokio::spawn(async move {
        let _room = keep; // la sala vive mientras viva esta tarea
        let mut streams: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        let mut voices: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        while let Some(event) = events.recv().await {
            match event {
                RoomEvent::TrackSubscribed { track: RemoteTrack::Video(video), publication, participant } if matches!(publication.source(), TrackSource::Camera | TrackSource::Screenshare) => {
                    // La pantalla compartida va con la clave `identidad#screen` (ver `screen_key`).
                    let identity = if publication.source() == TrackSource::Screenshare { screen_key(participant.identity().as_str()) } else { participant.identity().to_string() };
                    if let Some(old) = streams.remove(&identity) {
                        old.abort();
                    }
                    let (shared, id) = (shared.clone(), identity.clone());
                    streams.insert(
                        identity,
                        tokio::spawn(async move {
                            let mut stream = NativeVideoStream::new(video.rtc_track());
                            while let Some(frame) = stream.next().await {
                                let Some(f) = to_bgra(&frame) else { continue };
                                let mut s = shared.lock().unwrap();
                                s.latest.insert(id.clone(), Arc::new(f));
                                if !s.fresh.contains(&id) {
                                    s.fresh.push(id.clone());
                                }
                            }
                        }),
                    );
                }
                RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(audio), publication, participant } => {
                    let player = player.clone();
                    let bus = program_bus.clone();
                    // El audio de la pantalla compartida es otra fuente que el micrófono de la misma persona.
                    let id = if publication.source() == TrackSource::ScreenshareAudio { screen_key(participant.identity().as_str()) } else { participant.identity().to_string() };
                    if let Some(old) = voices.remove(&id) {
                        old.abort();
                    }
                    let who = id.clone();
                    voices.insert(
                        id,
                        tokio::spawn(async move {
                            // LiveKit remuestrea y mezcla a mono a la frecuencia de la salida.
                            // Un flujo a 48 kHz para el programa y, si hay salida de audio, otro a su frecuencia.
                            let track = audio.rtc_track();
                            let mut monitor = tokio::task::JoinSet::new(); // se cancela con esta tarea
                            if let Some(player) = player {
                                let (track, who) = (track.clone(), who.clone());
                                monitor.spawn(async move {
                                    let mut stream = NativeAudioStream::new(track, player.rate as i32, 1);
                                    while let Some(frame) = stream.next().await {
                                        player.push(&who, frame.data.iter().map(|s| *s as f32 / 32768.0));
                                    }
                                });
                            }
                            let mut stream = NativeAudioStream::new(track, 48_000, 1);
                            while let Some(frame) = stream.next().await {
                                bus.push(&who, frame.data.iter().map(|s| *s as f32 / 32768.0));
                            }
                            drop(monitor);
                        }),
                    );
                }
                RoomEvent::TrackUnsubscribed { track: RemoteTrack::Audio(_), publication, participant } => {
                    let id = if publication.source() == TrackSource::ScreenshareAudio { screen_key(participant.identity().as_str()) } else { participant.identity().to_string() };
                    if let Some(t) = voices.remove(&id) {
                        t.abort();
                    }
                    if let Some(p) = &player {
                        p.remove(&id);
                    }
                    program_bus.remove(&id);
                }
                RoomEvent::TrackUnsubscribed { track: RemoteTrack::Video(_), publication, participant } => {
                    // Solo se va esa pista: la pantalla compartida no debe llevarse la cámara ni al revés.
                    let id = participant.identity().to_string();
                    let key = if publication.source() == TrackSource::Screenshare { screen_key(&id) } else { id };
                    if let Some(t) = streams.remove(&key) {
                        t.abort();
                    }
                    let mut s = shared.lock().unwrap();
                    s.latest.remove(&key);
                    s.fresh.retain(|x| *x != key);
                    s.gone.push(key);
                }
                RoomEvent::ParticipantDisconnected(participant) => {
                    let id = participant.identity().to_string();
                    if let Some(t) = voices.remove(&id) {
                        t.abort();
                    }
                    if let Some(p) = &player {
                        p.remove(&id);
                    }
                    program_bus.remove(&id);
                    let mut s = shared.lock().unwrap();
                    for key in [id.clone(), screen_key(&id)] {
                        if let Some(t) = voices.remove(&key) {
                            t.abort();
                        }
                        if let Some(p) = &player {
                            p.remove(&key);
                        }
                        program_bus.remove(&key);
                        if let Some(t) = streams.remove(&key) {
                            t.abort();
                        }
                        s.latest.remove(&key);
                        s.fresh.retain(|x| *x != key);
                        s.gone.push(key);
                    }
                }
                RoomEvent::Disconnected { .. } => break,
                _ => {}
            }
        }
    });
    Ok(Live { frames, bus, room, task })
}
