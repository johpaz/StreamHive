//! Audio del programa: una cola mono a 48 kHz por persona. El compositor toma de aquí 10 ms cada
//! vez y los mezcla a estéreo; lo que no está en pantalla (o con micrófonos apagados) no suena.
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

pub const RATE: usize = 48_000;
/// Muestras por bloque que se entregan al codificador (10 ms).
pub const BLOCK: usize = RATE / 100;
/// Una cola que supera esto (~100 ms) se recorta a ~60 ms: nunca se acumula latencia.
const MAX: usize = RATE / 10;
const KEEP: usize = RATE * 6 / 100;

#[derive(Default)]
pub struct Bus {
    queues: Mutex<HashMap<String, VecDeque<f32>>>,
}

impl Bus {
    pub fn push(&self, who: &str, mono: impl Iterator<Item = f32>) {
        let mut all = self.queues.lock().unwrap();
        let q = all.entry(who.to_string()).or_default();
        q.extend(mono);
        if q.len() > MAX {
            let drop = q.len() - KEEP;
            q.drain(..drop);
        }
    }

    pub fn remove(&self, who: &str) {
        self.queues.lock().unwrap().remove(who);
    }

    /// Mezcla un bloque de las personas `audible` y lo devuelve como estéreo entrelazado (s16le).
    /// Las demás colas también avanzan, para que al volver a oírse no suenen retrasadas.
    pub fn next_block(&self, audible: &[&str]) -> Vec<i16> {
        let mut all = self.queues.lock().unwrap();
        let mut mix = [0f32; BLOCK];
        for (who, q) in all.iter_mut() {
            let on = audible.contains(&who.as_str());
            for slot in mix.iter_mut() {
                let s = q.pop_front().unwrap_or(0.0);
                if on {
                    *slot += s;
                }
            }
        }
        mix.iter().flat_map(|s| {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            [v, v]
        }).collect()
    }
}

/// Entrelazado de `channels` canales a `rate` Hz → mono a 48 kHz (promedio de canales y
/// remuestreo lineal). Si ya está a 48 kHz solo mezcla canales.
pub fn to_mono_48k(chunk: &[i16], channels: usize, rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = chunk.chunks_exact(channels.max(1)).map(|f| f.iter().map(|s| *s as f32 / 32768.0).sum::<f32>() / channels.max(1) as f32).collect();
    if rate as usize == RATE || mono.is_empty() {
        return mono;
    }
    let ratio = rate as f64 / RATE as f64;
    let out_len = (mono.len() as f64 / ratio).floor() as usize;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let (a, frac) = (pos.floor() as usize, pos.fract() as f32);
            let b = (a + 1).min(mono.len() - 1);
            mono[a] * (1.0 - frac) + mono[b] * frac
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_audible_people_are_mixed_and_all_queues_advance() {
        let bus = Bus::default();
        bus.push("a", std::iter::repeat_n(0.25, BLOCK * 2));
        bus.push("b", std::iter::repeat_n(0.5, BLOCK * 2));
        let v = bus.next_block(&["a"]);
        assert_eq!(v.len(), BLOCK * 2);
        assert_eq!(v[0], (0.25 * i16::MAX as f32) as i16);
        assert_eq!(v[0], v[1], "estéreo: ambos canales iguales");
        // b avanzó aunque no sonó: ahora oírlo da su siguiente bloque, no el primero.
        bus.push("b", std::iter::repeat_n(0.1, BLOCK));
        let v = bus.next_block(&["b"]);
        assert_eq!(v[0], (0.5 * i16::MAX as f32) as i16);
    }

    #[test]
    fn missing_samples_are_silence_not_a_stall() {
        let bus = Bus::default();
        bus.push("a", std::iter::repeat_n(0.5, 10));
        let v = bus.next_block(&["a"]);
        assert_eq!(v.len(), BLOCK * 2);
        assert!(v[0] != 0 && v[2 * 10] == 0);
    }

    #[test]
    fn the_sum_is_clipped_to_full_scale() {
        let bus = Bus::default();
        bus.push("a", std::iter::repeat_n(0.9, BLOCK));
        bus.push("b", std::iter::repeat_n(0.9, BLOCK));
        assert_eq!(bus.next_block(&["a", "b"])[0], i16::MAX);
    }

    #[test]
    fn a_backlog_is_trimmed_to_sixty_milliseconds() {
        let bus = Bus::default();
        bus.push("a", std::iter::repeat_n(0.1, RATE));
        let q = bus.queues.lock().unwrap();
        assert_eq!(q["a"].len(), KEEP);
    }

    #[test]
    fn stereo_is_averaged_and_resampled_to_48k() {
        // Estéreo (L=1.0 aprox, R=0) → 0.5 de promedio.
        let m = to_mono_48k(&[i16::MAX, 0, i16::MAX, 0], 2, 48_000);
        assert_eq!(m.len(), 2);
        assert!((m[0] - 0.5).abs() < 0.01);
        // 24 kHz → el doble de muestras a 48 kHz.
        let up = to_mono_48k(&[0, 16384, 0, 16384, 0, 16384], 1, 24_000);
        assert!((up.len() as i32 - 12).abs() <= 1, "{}", up.len());
        // Una constante sigue siendo constante tras remuestrear.
        let flat = to_mono_48k(&[10000; 100], 1, 44_100);
        assert!(flat.iter().all(|s| (s - 10000.0 / 32768.0).abs() < 1e-4));
    }
}
