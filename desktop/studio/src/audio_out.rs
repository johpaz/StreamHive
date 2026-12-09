//! Reproducción del audio de los participantes: una cola por persona, mezcladas en la salida.
//! Si una cola se acumula (más de ~100 ms) se recorta a ~60 ms para no crecer en latencia.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

type Queues = Arc<Mutex<HashMap<String, VecDeque<f32>>>>;

pub struct Player {
    queues: Queues,
    /// Muestras recibidas y muestras entregadas a la salida (diagnóstico).
    pub pushed: Arc<std::sync::atomic::AtomicU64>,
    pub played: Arc<std::sync::atomic::AtomicU64>,
    pub rate: u32,
    stop: Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Suma las colas en `out` (mono replicado a `ch` canales) con recorte suave.
pub fn mix(queues: &mut HashMap<String, VecDeque<f32>>, out: &mut [f32], ch: usize) {
    for frame in out.chunks_mut(ch) {
        let mut sum = 0.0f32;
        for q in queues.values_mut() {
            sum += q.pop_front().unwrap_or(0.0);
        }
        frame.fill(sum.clamp(-1.0, 1.0));
    }
}

impl Player {
    /// Abre la salida predeterminada. `Err` si no hay dispositivo o no admite f32.
    pub fn start() -> Result<Self, String> {
        let queues: Queues = Arc::default();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let (pushed, played) = (Arc::new(std::sync::atomic::AtomicU64::new(0)), Arc::new(std::sync::atomic::AtomicU64::new(0)));
        let (q, flag, pl) = (queues.clone(), stop.clone(), played.clone());
        // El `Stream` de cpal no es `Send`: vive y muere en este hilo.
        std::thread::spawn(move || {
            let Some(dev) = cpal::default_host().default_output_device() else { return drop(tx.send(Err("No hay salida de audio".into()))) };
            let cfg = match dev.default_output_config() {
                Ok(c) => c,
                Err(e) => return drop(tx.send(Err(format!("Salida de audio sin configuración: {e}")))),
            };
            if cfg.sample_format() != cpal::SampleFormat::F32 {
                return drop(tx.send(Err(format!("Formato de salida no admitido: {:?}", cfg.sample_format()))));
            }
            let (rate, ch) = (cfg.sample_rate(), cfg.channels() as usize);
            let stream = dev.build_output_stream(cfg.config(), move |out: &mut [f32], _| {
                mix(&mut q.lock().unwrap(), out, ch);
                pl.fetch_add((out.len() / ch) as u64, std::sync::atomic::Ordering::Relaxed);
            }, |e| eprintln!("audio: {e}"), None);
            let stream = match stream {
                Ok(s) => s,
                Err(e) => return drop(tx.send(Err(format!("No se pudo abrir la salida de audio: {e}")))),
            };
            if let Err(e) = stream.play() {
                return drop(tx.send(Err(format!("No se pudo iniciar la salida de audio: {e}"))));
            }
            let _ = tx.send(Ok(rate));
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let rate = rx.recv().map_err(|_| "La salida de audio no respondió".to_string())??;
        Ok(Self { queues, rate, stop, pushed, played })
    }

    pub fn push(&self, who: &str, mono: impl Iterator<Item = f32>) {
        let mut all = self.queues.lock().unwrap();
        let q = all.entry(who.to_string()).or_default();
        let before = q.len();
        q.extend(mono);
        self.pushed.fetch_add((q.len() - before) as u64, std::sync::atomic::Ordering::Relaxed);
        let max = self.rate as usize / 10;
        if q.len() > max {
            let keep = self.rate as usize * 6 / 100;
            let drop = q.len() - keep;
            q.drain(..drop);
        }
    }

    pub fn remove(&self, who: &str) {
        self.queues.lock().unwrap().remove(who);
    }
}

/// Campanilla de llegada: dos notas (660 y 880 Hz) de 0,16 s con ataque y caída rápidos, como la web.
pub fn chime_samples(rate: u32) -> Vec<f32> {
    let note = (rate as f32 * 0.16) as usize;
    let mut out = Vec::new();
    for freq in [660.0f32, 880.0] {
        for i in 0..note {
            let t = i as f32 / rate as f32;
            let env = if t < 0.02 { t / 0.02 } else { (1.0 - (t - 0.02) / 0.14).max(0.0) };
            out.push((t * freq * std::f32::consts::TAU).sin() * 0.12 * env);
        }
    }
    out
}

/// Suena la campanilla por la salida predeterminada y termina sola. Sin salida de audio no hace nada.
pub fn play_chime() {
    std::thread::spawn(|| {
        let Some(dev) = cpal::default_host().default_output_device() else { return };
        let Ok(cfg) = dev.default_output_config() else { return };
        if cfg.sample_format() != cpal::SampleFormat::F32 {
            return;
        }
        let (rate, ch) = (cfg.sample_rate(), cfg.channels() as usize);
        let mut samples: VecDeque<f32> = chime_samples(rate).into();
        let total = samples.len();
        let Ok(stream) = dev.build_output_stream(cfg.config(), move |out: &mut [f32], _| {
            for frame in out.chunks_mut(ch) {
                frame.fill(samples.pop_front().unwrap_or(0.0));
            }
        }, |e| eprintln!("audio: {e}"), None) else { return };
        if stream.play().is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(total as u64 * 1000 / rate as u64 + 200));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chime_has_two_notes_that_start_and_end_quietly() {
        let s = chime_samples(48_000);
        assert_eq!(s.len(), 2 * 7680);
        assert!(s[0].abs() < 0.01 && s.last().unwrap().abs() < 0.01);
        assert!(s.iter().all(|v| v.abs() <= 0.12 + 1e-6), "volumen bajo");
        // Cada nota tiene energía; la segunda nota es más aguda: más cruces por cero.
        let zc = |x: &[f32]| x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!(zc(&s[..7680]) > 0 && zc(&s[7680..]) > zc(&s[..7680]));
    }

    #[test]
    fn mixes_people_and_fills_every_channel() {
        let mut q: HashMap<String, VecDeque<f32>> = HashMap::new();
        q.insert("a".into(), VecDeque::from([0.25, 0.25]));
        q.insert("b".into(), VecDeque::from([0.5]));
        let mut out = [9.0f32; 6]; // 3 tramas estéreo
        mix(&mut q, &mut out, 2);
        assert_eq!(out, [0.75, 0.75, 0.25, 0.25, 0.0, 0.0]);
    }

    #[test]
    fn the_mix_never_exceeds_full_scale() {
        let mut q: HashMap<String, VecDeque<f32>> = HashMap::new();
        q.insert("a".into(), VecDeque::from([0.9, -0.9]));
        q.insert("b".into(), VecDeque::from([0.9, -0.9]));
        let mut out = [0.0f32; 2];
        mix(&mut q, &mut out, 1);
        assert_eq!(out, [1.0, -1.0]);
    }

    #[test]
    fn a_backlog_is_trimmed_to_about_sixty_milliseconds() {
        let (queues, stop) = (Queues::default(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let p = Player { queues, rate: 48_000, stop, pushed: Default::default(), played: Default::default() };
        p.push("a", std::iter::repeat_n(0.1, 10_000));
        assert_eq!(p.queues.lock().unwrap()["a"].len(), 2_880);
    }
}
