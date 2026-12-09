//! Efectos de cámara (Fase 5): segmentación de la persona y fondo desenfocado o virtual.
//! Modelo: MediaPipe Selfie Segmentation exportado a ONNX (Apache-2.0, 462 kB, incluido en el binario).
//! Se ejecuta con `tract` (Rust puro, sin librerías nativas).
use crate::compositor::Canvas;
use crate::live::Frame;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tract_onnx::prelude::*;

const MODEL: &[u8] = include_bytes!("../assets/models/selfie_segmentation.onnx");
/// Lado de la entrada del modelo.
pub const SIDE: usize = 256;

type Plan = std::sync::Arc<TypedRunnableModel>;

pub struct Segmenter {
    plan: Plan,
}

impl Segmenter {
    pub fn new() -> Result<Self, String> {
        let plan = tract_onnx::onnx().with_ignore_value_info(true)
            .model_for_read(&mut std::io::Cursor::new(MODEL))
            .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into()))
            .and_then(|m| m.with_output_fact(0, Default::default()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("No se pudo cargar el modelo de segmentación: {e:#}"))?;
        Ok(Self { plan })
    }

    /// `rgb`: SIDE×SIDE×3 (0–255). Devuelve SIDE×SIDE valores 0–1 (1 = persona).
    pub fn mask(&self, rgb: &[u8]) -> Result<Vec<f32>, String> {
        assert_eq!(rgb.len(), SIDE * SIDE * 3);
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, c, y, x)| rgb[(y * SIDE + x) * 3 + c] as f32 / 255.0);
        let out = self.plan.run(tvec!(Tensor::from(input).into())).map_err(|e| format!("Segmentación: {e}"))?;
        let t = out[0].to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
        Ok(t.iter().copied().collect())
    }
}

/// Fondos incluidos (los mismos de la web): id, nombre y la imagen.
pub const BACKGROUNDS: [(&str, &str, &[u8]); 4] = [
    ("office-daylight", "Oficina luminosa", include_bytes!("../assets/backgrounds/office-daylight.webp")),
    ("office-warm", "Oficina cálida", include_bytes!("../assets/backgrounds/office-warm.webp")),
    ("streamer-neon", "Streamer neón", include_bytes!("../assets/backgrounds/streamer-neon.webp")),
    ("podcast-studio", "Estudio de podcast", include_bytes!("../assets/backgrounds/podcast-studio.webp")),
];

/// Efecto a partir de la elección de la interfaz: `off`, `blur` o el id de un fondo incluido.
pub fn effect_for(choice: &str) -> Effect {
    match choice {
        "blur" => Effect::Blur(14),
        id => BACKGROUNDS.iter().find(|b| b.0 == id).and_then(|b| crate::compositor::decode_image(b.2)).map(|f| Effect::Image(Arc::new(f))).unwrap_or(Effect::Off),
    }
}

/// Qué hacer con el fondo.
#[derive(Clone)]
pub enum Effect {
    Off,
    /// Desenfoque con radio 4–30 (como la web).
    Blur(u32),
    /// Imagen de fondo (BGRA opaco), recortada para cubrir el cuadro.
    Image(Arc<Frame>),
}

impl Effect {
    fn same(&self, other: &Effect) -> bool {
        match (self, other) {
            (Effect::Off, Effect::Off) => true,
            (Effect::Blur(a), Effect::Blur(b)) => a == b,
            (Effect::Image(a), Effect::Image(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Resultado de una segmentación: opacidad y, si hace falta, el fondo desenfocado, al tamaño del cuadro.
struct Output {
    w: usize,
    h: usize,
    alpha: Vec<u8>,
    blur_bg: Vec<u8>,
}
#[derive(Default)]
struct Slot {
    /// Cuadro pendiente de segmentar (reducido a la entrada del modelo, más el original para el desenfoque).
    input: Option<(Vec<u8>, usize, usize, Option<u32>)>,
    output: Option<Output>,
    error: Option<String>,
}

/// Aplica un efecto cuadro a cuadro. La segmentación y el desenfoque (lo caro: 20–40 ms) corren en un hilo
/// aparte a ~15 veces por segundo; cada cuadro solo mezcla (<1 ms) con el último resultado, así que la
/// captura nunca se detiene. La máscara se suaviza en el tiempo.
pub struct Processor {
    slot: Arc<std::sync::Mutex<Slot>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    alpha: Vec<u8>,
    blur_bg: Vec<u8>,
    dims: (usize, usize),
    bg: Option<(Effect, u32, u32, Vec<u8>)>,
    /// Último fallo al cargar el modelo.
    pub error: Option<String>,
}

impl Drop for Processor {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Default for Processor {
    fn default() -> Self {
        let slot: Arc<std::sync::Mutex<Slot>> = Arc::default();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sl, flag) = (slot.clone(), stop.clone());
        std::thread::spawn(move || {
            let seg = match Segmenter::new() {
                Ok(s) => s,
                Err(e) => {
                    sl.lock().unwrap().error = Some(e);
                    return;
                }
            };
            let mut mask = vec![0.0f32; SIDE * SIDE];
            let mut last_dims = (0, 0);
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                let Some((rgb, w, h, blur)) = sl.lock().unwrap().input.take() else {
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                };
                let started = Instant::now();
                if let Ok(m) = seg.mask(&to_model_input(&rgb, w, h)) {
                    // Suavizado temporal: evita el parpadeo del borde (si cambia el tamaño, se parte de cero).
                    let keep = if last_dims == (w, h) { 0.4 } else { 0.0 };
                    for (old, new) in mask.iter_mut().zip(m) {
                        *old = *old * keep + new * (1.0 - keep);
                    }
                    last_dims = (w, h);
                    let blur_bg = blur.map(|r| blurred(&rgb, w, h, r)).unwrap_or_default();
                    sl.lock().unwrap().output = Some(Output { w, h, alpha: alpha_from_mask(&mask, w, h), blur_bg });
                }
                // Como mucho ~15 por segundo.
                if let Some(rest) = Duration::from_millis(66).checked_sub(started.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
        });
        Self { slot, stop, alpha: Vec::new(), blur_bg: Vec::new(), dims: (0, 0), bg: None, error: None }
    }
}

/// Reduce `rgb` (w×h) a SIDE×SIDE promediando bloques.
fn to_model_input(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; SIDE * SIDE * 3];
    for y in 0..SIDE {
        let (y0, y1) = (y * h / SIDE, ((y + 1) * h / SIDE).max(y * h / SIDE + 1).min(h));
        for x in 0..SIDE {
            let (x0, x1) = (x * w / SIDE, ((x + 1) * w / SIDE).max(x * w / SIDE + 1).min(w));
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            for yy in (y0..y1).step_by(2) {
                for xx in (x0..x1).step_by(2) {
                    let i = (yy * w + xx) * 3;
                    acc[0] += rgb[i] as u32;
                    acc[1] += rgb[i + 1] as u32;
                    acc[2] += rgb[i + 2] as u32;
                    n += 1;
                }
            }
            let o = (y * SIDE + x) * 3;
            for k in 0..3 {
                out[o + k] = (acc[k] / n.max(1)) as u8;
            }
        }
    }
    out
}

/// Desenfoque de caja separable (dos pasadas) sobre una imagen RGB pequeña.
fn box_blur(img: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; img.len()];
    for pass in 0..2 {
        // Horizontal: img → tmp; vertical: tmp → img.
        let (src, dst, along, across, stride_a, stride_c): (&[u8], &mut [u8], usize, usize, usize, usize) =
            if pass == 0 { (&*img, &mut tmp[..], w, h, 3, w * 3) } else { (&tmp[..], &mut *img, h, w, w * 3, 3) };
        for c in 0..across {
            for ch in 0..3 {
                let base = c * stride_c + ch;
                let mut sum = 0u32;
                let mut count = 0u32;
                // Ventana deslizante con bordes replicados por recorte.
                for i in 0..=r.min(along - 1) {
                    sum += src[base + i * stride_a] as u32;
                    count += 1;
                }
                for i in 0..along {
                    dst[base + i * stride_a] = (sum / count) as u8;
                    let add = i + r + 1;
                    if add < along {
                        sum += src[base + add * stride_a] as u32;
                        count += 1;
                    }
                    if i >= r {
                        sum -= src[base + (i - r) * stride_a] as u32;
                        count -= 1;
                    }
                }
            }
        }
    }
}

/// Fondo desenfocado a tamaño completo: se reduce 4×, se difumina y se amplía con interpolación.
fn blurred(rgb: &[u8], w: usize, h: usize, radius: u32) -> Vec<u8> {
    let f = 4usize;
    let (sw, sh) = ((w / f).max(1), (h / f).max(1));
    let mut small = vec![0u8; sw * sh * 3];
    for y in 0..sh {
        for x in 0..sw {
            let mut acc = [0u32; 3];
            for dy in 0..f {
                for dx in 0..f {
                    let (xx, yy) = ((x * f + dx).min(w - 1), (y * f + dy).min(h - 1));
                    let i = (yy * w + xx) * 3;
                    for k in 0..3 {
                        acc[k] += rgb[i + k] as u32;
                    }
                }
            }
            for k in 0..3 {
                small[(y * sw + x) * 3 + k] = (acc[k] / (f * f) as u32) as u8;
            }
        }
    }
    let r = ((radius.clamp(4, 30) as f32 / f as f32) * 1.5).ceil() as usize;
    box_blur(&mut small, sw, sh, r);
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            for k in 0..3 {
                let p = |xx: usize, yy: usize| small[(yy * sw + xx) * 3 + k] as f32;
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out[(y * w + x) * 3 + k] = (top * (1.0 - ty) + bot * ty).round() as u8;
            }
        }
    }
    out
}

/// Máscara SIDE×SIDE → opacidad (0–255) del primer plano a tamaño completo, con interpolación y borde algo
/// más nítido que el crudo del modelo.
pub fn alpha_from_mask(mask: &[f32], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * SIDE as f32 / h as f32 - 0.5).clamp(0.0, (SIDE - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(SIDE - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * SIDE as f32 / w as f32 - 0.5).clamp(0.0, (SIDE - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(SIDE - 1);
            let m = (mask[y0 * SIDE + x0] * (1.0 - tx) + mask[y0 * SIDE + x1] * tx) * (1.0 - ty) + (mask[y1 * SIDE + x0] * (1.0 - tx) + mask[y1 * SIDE + x1] * tx) * ty;
            out[y * w + x] = (((m - 0.3) / 0.4).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    out
}

/// Mezcla `rgb` (primer plano) con `bg` según `alpha` (255 = persona). Solo enteros: va en cada cuadro.
pub fn blend(rgb: &mut [u8], bg: &[u8], alpha: &[u8]) {
    for ((px, b), a) in rgb.chunks_exact_mut(3).zip(bg.chunks_exact(3)).zip(alpha) {
        match *a {
            255 => {}
            0 => px.copy_from_slice(b),
            a => {
                let (a, inv) = (*&a as u32, 255 - a as u32);
                for k in 0..3 {
                    px[k] = ((px[k] as u32 * a + b[k] as u32 * inv + 127) / 255) as u8;
                }
            }
        }
    }
}

/// Mezcla `rgb` con `bg` según la máscara SIDE×SIDE (1 = persona).
pub fn composite(rgb: &mut [u8], bg: &[u8], w: usize, h: usize, mask: &[f32]) {
    blend(rgb, bg, &alpha_from_mask(mask, w, h));
}

impl Processor {
    /// Devuelve el fondo a tamaño completo para este cuadro (la imagen se cachea; el desenfoque se recalcula).
    fn background(&mut self, effect: &Effect, rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
        match effect {
            Effect::Blur(r) => blurred(rgb, w, h, *r),
            Effect::Image(img) => {
                if let Some((e, cw, ch, data)) = &self.bg && e.same(effect) && *cw as usize == w && *ch as usize == h {
                    return data.clone();
                }
                let mut canvas = Canvas::new(w as u32, h as u32);
                canvas.blit_cover(&mut fast_image_resize::Resizer::new(), img, 0, 0, w as u32, h as u32);
                let data: Vec<u8> = canvas.data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
                self.bg = Some((effect.clone(), w as u32, h as u32, data.clone()));
                data
            }
            Effect::Off => Vec::new(),
        }
    }

    /// Aplica `effect` a `rgb` (w×h×3) en el sitio. Los primeros cuadros, mientras no hay máscara, salen sin tocar.
    pub fn apply(&mut self, effect: &Effect, rgb: &mut [u8], w: usize, h: usize) {
        if matches!(effect, Effect::Off) || w == 0 || h == 0 || rgb.len() != w * h * 3 {
            return;
        }
        {
            let mut slot = self.slot.lock().unwrap();
            if let Some(e) = &slot.error {
                self.error = Some(e.clone());
                return;
            }
            if let Some(o) = slot.output.take() {
                (self.alpha, self.blur_bg, self.dims) = (o.alpha, o.blur_bg, (o.w, o.h));
            }
            if slot.input.is_none() {
                let blur = if let Effect::Blur(r) = effect { Some(*r) } else { None };
                slot.input = Some((rgb.to_vec(), w, h, blur));
            }
        }
        if self.dims != (w, h) {
            return;
        }
        let bg = match effect {
            Effect::Blur(_) if self.blur_bg.len() == rgb.len() => std::mem::take(&mut self.blur_bg),
            Effect::Image(_) => self.background(effect, rgb, w, h),
            _ => return,
        };
        blend(rgb, &bg, &self.alpha);
        if matches!(effect, Effect::Blur(_)) {
            self.blur_bg = bg;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: usize, h: usize) -> Vec<u8> {
        (0..w * h).flat_map(|i| { let v = if ((i % w) / 2 + (i / w) / 2) % 2 == 0 { 255 } else { 0 }; [v, v, v] }).collect()
    }

    #[test]
    fn the_model_loads_and_gives_a_unit_range_mask() {
        let m = Segmenter::new().expect("el modelo incluido carga").mask(&vec![128u8; SIDE * SIDE * 3]).unwrap();
        assert_eq!(m.len(), SIDE * SIDE);
        assert!(m.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn compositing_keeps_the_person_and_replaces_the_rest() {
        let (w, h) = (64, 64);
        let mut fg = vec![200u8; w * h * 3];
        let bg = vec![10u8; w * h * 3];
        // Máscara: persona en la mitad izquierda.
        let mask: Vec<f32> = (0..SIDE * SIDE).map(|i| if i % SIDE < SIDE / 2 { 1.0 } else { 0.0 }).collect();
        composite(&mut fg, &bg, w, h, &mask);
        assert_eq!(&fg[(10 * w + 5) * 3..][..3], &[200, 200, 200], "la persona no cambia");
        assert_eq!(&fg[(10 * w + 60) * 3..][..3], &[10, 10, 10], "el fondo se sustituye");
    }

    #[test]
    fn blur_removes_detail_but_keeps_the_average_brightness() {
        let (w, h) = (128, 128);
        let img = checker(w, h);
        let b = blurred(&img, w, h, 20);
        let spread = |d: &[u8]| { let (mn, mx) = d.iter().fold((255u8, 0u8), |a, v| (a.0.min(*v), a.1.max(*v))); mx - mn };
        assert_eq!(spread(&img), 255);
        assert!(spread(&b) < 40, "el detalle fino desaparece");
        let mean = b.iter().map(|v| *v as f32).sum::<f32>() / b.len() as f32;
        assert!((mean - 127.5).abs() < 10.0, "el brillo medio se conserva ({mean})");
    }

    #[test]
    fn every_bundled_background_decodes_and_unknown_choices_mean_no_effect() {
        for (id, _, _) in BACKGROUNDS {
            assert!(matches!(effect_for(id), Effect::Image(f) if f.width >= 640 && f.height >= 360), "{id}");
        }
        assert!(matches!(effect_for("blur"), Effect::Blur(_)));
        assert!(matches!(effect_for("off"), Effect::Off));
        assert!(matches!(effect_for("nada"), Effect::Off));
    }

    #[test]
    fn off_changes_nothing_and_an_image_background_fills_outside_the_mask() {
        let (w, h) = (32, 32);
        let mut p = Processor::default();
        let original = vec![77u8; w * h * 3];
        let mut a = original.clone();
        p.apply(&Effect::Off, &mut a, w, h);
        assert_eq!(a, original);
        let bg = Arc::new(Frame { width: 8, height: 8, bgra: [0u8, 0, 255, 255].repeat(64) }); // rojo
        let img = Effect::Image(bg);
        let b = p.background(&img, &original, w, h);
        assert_eq!(&b[..3], &[255, 0, 0], "RGB rojo");
        assert_eq!(b.len(), w * h * 3);
        // La segunda petición sale de la caché con el mismo contenido.
        assert_eq!(p.background(&img, &original, w, h), b);
    }
}
