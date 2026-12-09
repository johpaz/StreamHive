//! Captura del anfitrión: cámara (v4l2 vía nokhwa) y micrófono (cpal), publicadas a la sala.
//! La cámara además deja un frame de vista previa en el mapa compartido con la identidad `host`,
//! porque el anfitrión no se recibe a sí mismo.
use crate::live::{Frame, Shared};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_source::native::NativeVideoSource;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

pub const HOST: &str = "host";
const W: u32 = 1280;
const H: u32 = 720;

/// Cámaras disponibles: (índice, nombre). v4l2 expone varios nodos por cámara; se dejan los que
/// nokhwa lista tal cual.
pub fn cameras() -> Vec<(u32, String)> {
    let all: Vec<(u32, String)> = nokhwa::query(ApiBackend::Auto)
        .map(|v| {
            v.into_iter()
                .filter_map(|i| match i.index() {
                    CameraIndex::Index(n) => Some((*n, i.human_name())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    one_per_name(all)
}

/// v4l2 expone varios nodos por cámara (imagen, metadatos…): se deja el de menor índice de cada nombre.
pub fn one_per_name(mut all: Vec<(u32, String)>) -> Vec<(u32, String)> {
    all.sort();
    let mut seen = std::collections::HashSet::new();
    all.retain(|(_, n)| seen.insert(n.clone()));
    all
}

/// Quita de la lista de entradas los dispositivos virtuales de ALSA y los repetidos, conservando el orden.
pub fn real_inputs(names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names.into_iter().filter(|n| !n.starts_with("Discard all samples") && !n.starts_with("Default ALSA Output") && seen.insert(n.clone())).collect()
}

/// Nombres de los micrófonos disponibles.
pub fn microphones() -> Vec<String> {
    real_inputs(cpal::default_host().input_devices().map(|d| d.filter_map(|d| d.description().ok().map(|x| x.name().to_string())).collect()).unwrap_or_default())
}

/// RGB24 → I420 (BT.601 limitado).
pub fn rgb_to_i420(rgb: &[u8], w: usize, h: usize, buf: &mut I420Buffer) {
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data_mut();
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * 3;
            let (r, g, b) = (rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32);
            y[row * sy as usize + col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if row % 2 == 0 && col % 2 == 0 {
                u[(row / 2) * su as usize + col / 2] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                v[(row / 2) * sv as usize + col / 2] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    }
}

/// RGB24 → BGRA (el orden que pinta GPUI), opaco.
pub fn rgb_to_bgra(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() / 3 * 4);
    for p in rgb.chunks_exact(3) {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    out
}

/// Cámara publicada. `stop` detiene el hilo de captura; `unpublish` retira la pista de la sala.
pub struct CameraPub {
    stop: Arc<AtomicBool>,
    sid: TrackSid,
    lp: LocalParticipant,
    pub width: u32,
    pub height: u32,
}
impl CameraPub {
    pub async fn start(lp: LocalParticipant, index: u32, frames: Shared, effect: Arc<std::sync::Mutex<crate::effects::Effect>>) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let source = NativeVideoSource::new(VideoResolution { width: W, height: H }, false);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, u32), String>>();
        let (src, flag) = (source.clone(), stop.clone());
        std::thread::spawn(move || {
            let fmt = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(CameraFormat::new(Resolution::new(W, H), FrameFormat::MJPEG, 30)));
            let opened = Camera::new(CameraIndex::Index(index), fmt).and_then(|mut c| c.open_stream().map(|_| c));
            let mut cam = match opened {
                Ok(c) => c,
                Err(e) => return drop(ready_tx.send(Err(format!("No se pudo abrir la cámara {index}: {e}")))),
            };
            let f = cam.camera_format();
            let (w, h) = (f.width(), f.height());
            let _ = ready_tx.send(Ok((w, h)));
            let (start, mut n) = (Instant::now(), 0u64);
            let mut processor = crate::effects::Processor::default();
            while !flag.load(Ordering::Relaxed) {
                let Ok(frame) = cam.frame() else { continue };
                let Ok(mut rgb) = frame.decode_image::<RgbFormat>() else { continue };
                // Efecto de fondo (si hay): lo ven por igual la vista previa, el programa y los invitados.
                let current = effect.lock().unwrap().clone();
                processor.apply(&current, &mut rgb, w as usize, h as usize);
                let mut buf = I420Buffer::new(w, h);
                rgb_to_i420(rgb.as_raw(), w as usize, h as usize, &mut buf);
                src.capture_frame(&VideoFrame { rotation: VideoRotation::VideoRotation0, timestamp_us: start.elapsed().as_micros() as i64, frame_metadata: None, buffer: buf });
                n += 1;
                if n % 2 == 0 {
                    // Vista previa local a la mitad de cuadros: basta para verse y ahorra CPU.
                    let mut s = frames.lock().unwrap();
                    s.latest.insert(HOST.into(), Arc::new(Frame { width: w, height: h, bgra: rgb_to_bgra(rgb.as_raw()) }));
                    if !s.fresh.iter().any(|x| x == HOST) {
                        s.fresh.push(HOST.into());
                    }
                }
            }
            let _ = cam.stop_stream();
        });
        let ready = tokio::task::spawn_blocking(move || ready_rx.recv()).await.map_err(|e| e.to_string())?.map_err(|_| "La cámara no respondió".to_string())?;
        let (width, height) = match ready {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        let track = LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(source));
        let publication = lp
            .publish_track(LocalTrack::Video(track), TrackPublishOptions { source: TrackSource::Camera, ..Default::default() })
            .await
            .map_err(|e| {
                stop.store(true, Ordering::Relaxed);
                format!("No se pudo publicar la cámara: {e}")
            })?;
        Ok(Self { stop, sid: publication.sid(), lp, width, height })
    }

    pub async fn stop(self, frames: &Shared) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.lp.unpublish_track(&self.sid).await;
        let mut s = frames.lock().unwrap();
        s.latest.remove(HOST);
        s.fresh.retain(|x| x != HOST);
        s.gone.push(HOST.into());
    }
}
use nokhwa::Camera;

/// Micrófono publicado. `level` es el pico reciente (0–1000) para el medidor.
pub struct MicPub {
    stop: Arc<AtomicBool>,
    sid: TrackSid,
    lp: LocalParticipant,
    pub level: Arc<AtomicU32>,
    pub name: String,
}
impl MicPub {
    /// `device`: nombre del micrófono; `None` usa el predeterminado.
    pub async fn start(lp: LocalParticipant, device: Option<String>, bus: Arc<crate::audio_bus::Bus>) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, u16, String), String>>();
        let (flag, lv) = (stop.clone(), level.clone());
        // El `Stream` de cpal no es `Send`: vive y muere en este hilo.
        std::thread::spawn(move || {
            let host = cpal::default_host();
            let by_name = device.and_then(|n| host.input_devices().ok()?.find(|d| d.description().map(|x| x.name() == n).unwrap_or(false)));
            let Some(dev) = by_name.or_else(|| host.default_input_device()) else { return drop(ready_tx.send(Err("No hay micrófono".into()))) };
            let cfg = match dev.default_input_config() {
                Ok(c) => c,
                Err(e) => return drop(ready_tx.send(Err(format!("Micrófono sin configuración: {e}")))),
            };
            let (rate, ch, fmt) = (cfg.sample_rate(), cfg.channels(), cfg.sample_format());
            let name = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Micrófono".into());
            let report = move |chunk: &[i16]| {
                bus.push(HOST, crate::audio_bus::to_mono_48k(chunk, ch as usize, rate).into_iter());
                let peak = chunk.iter().map(|s| s.unsigned_abs() as u32).max().unwrap_or(0);
                lv.store(peak * 1000 / i16::MAX as u32, Ordering::Relaxed);
            };
            let err = |e| eprintln!("micrófono: {e}");
            let stream = match fmt {
                cpal::SampleFormat::F32 => {
                    let tx = tx.clone();
                    dev.build_input_stream(cfg.config(), move |d: &[f32], _| {
                        let v: Vec<i16> = d.iter().map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).collect();
                        report(&v);
                        let _ = tx.send(v);
                    }, err, None)
                }
                cpal::SampleFormat::I16 => {
                    let tx = tx.clone();
                    dev.build_input_stream(cfg.config(), move |d: &[i16], _| {
                        report(d);
                        let _ = tx.send(d.to_vec());
                    }, err, None)
                }
                other => return drop(ready_tx.send(Err(format!("Formato de micrófono no admitido: {other:?}")))),
            };
            let stream = match stream {
                Ok(s) => s,
                Err(e) => return drop(ready_tx.send(Err(format!("No se pudo abrir el micrófono: {e}")))),
            };
            if let Err(e) = stream.play() {
                return drop(ready_tx.send(Err(format!("No se pudo iniciar el micrófono: {e}"))));
            }
            let _ = ready_tx.send(Ok((rate, ch, name)));
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        let (rate, ch, name) = tokio::task::spawn_blocking(move || ready_rx.recv()).await.map_err(|e| e.to_string())?.map_err(|_| "El micrófono no respondió".to_string())??;
        let source = NativeAudioSource::new(AudioSourceOptions::default(), rate, ch as u32, 1000);
        let track = LocalAudioTrack::create_audio_track("mic", RtcAudioSource::Native(source.clone()));
        let publication = lp
            .publish_track(LocalTrack::Audio(track), TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() })
            .await
            .map_err(|e| {
                stop.store(true, Ordering::Relaxed);
                format!("No se pudo publicar el micrófono: {e}")
            })?;
        tokio::spawn(async move {
            while let Some(d) = rx.recv().await {
                let frame = AudioFrame { samples_per_channel: (d.len() / ch as usize) as u32, data: Cow::Owned(d), sample_rate: rate, num_channels: ch as u32 };
                if source.capture_frame(&frame).await.is_err() {
                    break;
                }
            }
        });
        Ok(Self { stop, sid: publication.sid(), lp, level, name })
    }

    pub async fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.lp.unpublish_track(&self.sid).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_camera_per_name_keeps_the_lowest_node() {
        let l = one_per_name(vec![(1, "Web Camera".into()), (0, "Web Camera".into()), (2, "Otra".into())]);
        assert_eq!(l, vec![(0, "Web Camera".to_string()), (2, "Otra".to_string())]);
    }

    #[test]
    fn virtual_and_repeated_inputs_are_dropped() {
        let l = real_inputs(vec!["Discard all samples (playback)".into(), "Default Audio Device".into(), "Mic".into(), "Mic".into(), "Default ALSA Output (x)".into()]);
        assert_eq!(l, vec!["Default Audio Device".to_string(), "Mic".to_string()]);
    }

    #[test]
    fn bgra_swaps_red_and_blue_and_is_opaque() {
        assert_eq!(rgb_to_bgra(&[10, 20, 30, 200, 100, 50]), vec![30, 20, 10, 255, 50, 100, 200, 255]);
    }

    #[test]
    fn i420_conversion_matches_known_reference_colours() {
        // Blanco, negro y rojo puros en BT.601 limitado (valores de referencia estándar).
        for (rgb, y, u, v) in [([255u8, 255, 255], 235i32, 128i32, 128i32), ([0, 0, 0], 16, 128, 128), ([255, 0, 0], 82, 90, 240)] {
            let (w, h) = (2usize, 2usize);
            let data: Vec<u8> = (0..w * h).flat_map(|_| rgb).collect();
            let mut buf = I420Buffer::new(w as u32, h as u32);
            rgb_to_i420(&data, w, h, &mut buf);
            let (py, pu, pv) = buf.data();
            assert!((py[0] as i32 - y).abs() <= 1, "Y de {rgb:?}: {}", py[0]);
            assert!((pu[0] as i32 - u).abs() <= 1, "U de {rgb:?}: {}", pu[0]);
            assert!((pv[0] as i32 - v).abs() <= 1, "V de {rgb:?}: {}", pv[0]);
        }
    }
}
