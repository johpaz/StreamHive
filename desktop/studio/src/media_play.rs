//! Reproducción de archivos de la biblioteca (vídeo, audio y música de las pantallas) para el compositor.
//! Un ffmpeg decodifica el vídeo a cuadros BGRA de tamaño fijo (con bandas ya aplicadas) y otro el audio a
//! 48 kHz estéreo; los cuadros van a una ranura y el audio a la mezcla. La posición sale del reloj del
//! servidor, igual que en la web, así que todos los compositores ven lo mismo.
use crate::audio_bus::{to_mono_48k, Bus};
use crate::live::Frame;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;
use tokio::task::JoinHandle;

/// Tamaño de los cuadros decodificados; ffmpeg añade las bandas del color del área de contenido.
pub const W: u32 = 1280;
pub const H: u32 = 720;
/// Clave del vídeo de la biblioteca en el mapa de cuadros del compositor.
pub const VIDEO_KEY: &str = "media#video";
/// Claves de audio en la mezcla.
pub const AUDIO_KEY: &str = "media";
pub const MUSIC_KEY: &str = "music";

/// Qué reproducir. Dos especificaciones iguales no reinician la reproducción.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub asset: String,
    pub playing: bool,
    pub looped: bool,
    /// Posición (s) en el instante en que cambió el estado, y marca de inicio del servidor.
    pub position_bits: u64,
    pub started_at_ms: Option<u64>,
    pub video: bool,
}

pub struct Player {
    key: &'static str,
    spec: Option<Spec>,
    task: Option<JoinHandle<()>>,
    pub frame: Arc<Mutex<Option<Arc<Frame>>>>,
    volume: Arc<AtomicU32>,
    bus: Arc<Bus>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Player {
    pub fn new(key: &'static str, bus: Arc<Bus>) -> Self {
        Self { key, spec: None, task: None, frame: Arc::default(), volume: Arc::new(AtomicU32::new(1f32.to_bits())), bus }
    }

    fn stop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort(); // al soltar el futuro mueren sus ffmpeg (`kill_on_drop`)
        }
        self.bus.remove(self.key);
        *self.frame.lock().unwrap() = None;
        self.spec = None;
    }

    /// Ajusta la reproducción a lo que pide el programa. `start` es la posición actual en segundos.
    pub fn sync(&mut self, want: Option<(Spec, f64, f32)>, path: impl Fn(&str) -> Option<PathBuf>) {
        let Some((spec, start, volume)) = want else {
            if self.spec.is_some() {
                self.stop();
            }
            return;
        };
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
        if self.spec.as_ref() == Some(&spec) && self.task.as_ref().is_some_and(|t| !t.is_finished() || !spec.playing) {
            return;
        }
        let Some(file) = path(&spec.asset) else { return }; // aún no descargado
        if self.spec.is_some() {
            self.stop();
        }
        let (frame, bus, vol, key) = (self.frame.clone(), self.bus.clone(), self.volume.clone(), self.key);
        self.task = Some(tokio::spawn(run(file, spec.clone(), start.max(0.0), frame, bus, vol, key)));
        self.spec = Some(spec);
    }
}

fn ffmpeg() -> tokio::process::Command {
    let mut c = tokio::process::Command::new(std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".into()));
    c.args(["-hide_banner", "-loglevel", "error"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
    crate::launcher::die_with_parent(&mut c, 9);
    c
}

fn input_args(c: &mut tokio::process::Command, file: &PathBuf, start: f64, spec: &Spec, realtime: bool) {
    if realtime {
        c.arg("-re");
    }
    c.args(["-ss", &format!("{start:.3}")]);
    if spec.looped {
        c.args(["-stream_loop", "-1"]);
    }
    c.arg("-i").arg(file);
}

/// Argumentos del filtro de vídeo: cabe en W×H conservando la proporción, con bandas del color del área.
pub fn video_filter() -> String {
    format!("scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2:color=0x080e16,fps=30,format=bgra")
}

async fn run(file: PathBuf, spec: Spec, start: f64, frame: Arc<Mutex<Option<Arc<Frame>>>>, bus: Arc<Bus>, volume: Arc<AtomicU32>, key: &'static str) {
    let mut children = Vec::new(); // se matan al terminar esta tarea
    let video = if spec.video {
        let mut c = ffmpeg();
        input_args(&mut c, &file, start, &spec, spec.playing);
        c.args(["-an", "-vf", &video_filter(), "-f", "rawvideo"]);
        if !spec.playing {
            c.args(["-frames:v", "1"]); // pausado: solo el cuadro de esa posición
        }
        c.arg("pipe:1");
        c.spawn().ok().map(|mut ch| {
            let out = ch.stdout.take();
            children.push(ch);
            out
        })
    } else {
        None
    };
    let audio = if spec.playing {
        let mut c = ffmpeg();
        input_args(&mut c, &file, start, &spec, true);
        c.args(["-vn", "-f", "s16le", "-ar", "48000", "-ac", "2", "pipe:1"]);
        c.spawn().ok().map(|mut ch| {
            let out = ch.stdout.take();
            children.push(ch);
            out
        })
    } else {
        None
    };
    let video_task = async {
        let Some(Some(mut out)) = video else { return };
        let mut buf = vec![0u8; (W * H * 4) as usize];
        while out.read_exact(&mut buf).await.is_ok() {
            *frame.lock().unwrap() = Some(Arc::new(Frame { width: W, height: H, bgra: buf.clone() }));
        }
    };
    let audio_task = async {
        let Some(Some(mut out)) = audio else { return };
        let mut buf = vec![0u8; 3840];
        let mut carry: Vec<u8> = Vec::new();
        loop {
            let Ok(n) = out.read(&mut buf).await else { break };
            if n == 0 {
                break;
            }
            carry.extend_from_slice(&buf[..n]);
            let whole = carry.len() / 4 * 4; // pares de muestras estéreo de 16 bits
            let samples: Vec<i16> = carry[..whole].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            carry.drain(..whole);
            let gain = f32::from_bits(volume.load(Ordering::Relaxed));
            bus.push(key, to_mono_48k(&samples, 2, 48_000).into_iter().map(|s| s * gain));
        }
    };
    tokio::join!(video_task, audio_task);
    drop(children);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(playing: bool) -> Spec {
        Spec { asset: "a".into(), playing, looped: false, position_bits: 0f64.to_bits(), started_at_ms: Some(1), video: true }
    }

    #[test]
    fn the_filter_letterboxes_to_a_fixed_size_in_bgra() {
        let f = video_filter();
        assert!(f.contains("scale=1280:720:force_original_aspect_ratio=decrease") && f.contains("pad=1280:720") && f.ends_with("format=bgra"));
    }

    #[test]
    fn a_changed_playback_state_is_a_different_spec() {
        assert_ne!(spec(true), spec(false));
        assert_eq!(spec(true), spec(true));
    }

    /// Reproduce un vídeo de verdad (ffmpeg genera una pista de prueba): llegan cuadros del tamaño fijo con
    /// bandas laterales del color del área, y audio a la mezcla. Necesita ffmpeg instalado.
    #[tokio::test]
    async fn plays_a_real_clip_into_frames_and_audio() {
        let dir = std::env::temp_dir().join(format!("sh-media-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("clip.mp4");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=red:s=320x320:r=30:d=2", "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-pix_fmt", "yuv420p", "-shortest"])
            .arg(&file)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("sin ffmpeg: se omite");
            return;
        }
        let bus = Arc::new(Bus::default());
        let mut p = Player::new(AUDIO_KEY, bus.clone());
        let f2 = file.clone();
        p.sync(Some((spec(true), 0.0, 1.0)), move |_| Some(f2.clone()));
        let mut got = None;
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            got = p.frame.lock().unwrap().clone();
            if got.is_some() {
                break;
            }
        }
        let f = got.expect("llegó un cuadro");
        assert_eq!((f.width, f.height), (W, H));
        let at = |x: u32, y: u32| { let i = ((y * W + x) * 4) as usize; [f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]] };
        let centre = at(W / 2, H / 2);
        assert!(centre[2] > 200 && centre[0] < 60, "centro rojo (BGR {centre:?})");
        assert_eq!(at(10, H / 2), [0x16, 0x0e, 0x08], "banda lateral con el color del área");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let block = bus.next_block(&[AUDIO_KEY]);
        assert!(block.iter().any(|s| s.abs() > 500), "hay audio en la mezcla");
        p.sync(None, |_| None);
        assert!(p.frame.lock().unwrap().is_none(), "al parar se limpia el cuadro");
        let _ = std::fs::remove_dir_all(dir);
    }
}
