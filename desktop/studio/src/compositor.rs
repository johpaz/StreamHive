//! Compositor nativo: pinta el programa (cámaras y contenido en sus recuadros) en un lienzo,
//! lo codifica con ffmpeg (MPEG-4 + PCM en Matroska) y lo envía al backend por `/ingest`. Sustituye a la
//! ventana oculta de Electron: el backend recibe exactamente lo mismo que antes.
use crate::audio_bus::Bus;
use crate::live::{Frame, Shared};
use crate::text;
use crate::stage::{tiles, Tile, TileKind};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use futures_util::SinkExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use streamhive_client::Client;
use streamhive_core::color::hex_to_rgb;
use streamhive_core::model::{OutputFormat, Program, Slate};
use streamhive_core::slate::{fitted_size, format_countdown, ink_for, shown_slate, slate_program};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const FPS: u32 = 30;

/// Lienzo BGRA opaco.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, data: vec![0; (width * height * 4) as usize] }
    }

    pub fn fill(&mut self, rgb: (u8, u8, u8)) {
        for p in self.data.chunks_exact_mut(4) {
            p.copy_from_slice(&[rgb.2, rgb.1, rgb.0, 255]);
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    /// Pinta `frame` ocupando el recuadro `(x, y, w, h)` en píxeles, recortando para llenarlo
    /// (misma regla que `object-fit: cover`). El recuadro se acota al lienzo.
    pub fn blit_cover(&mut self, resizer: &mut Resizer, frame: &Frame, x: i64, y: i64, w: u32, h: u32) {
        let (x0, y0) = (x.max(0) as u32, y.max(0) as u32);
        let (x1, y1) = (((x + w as i64).min(self.width as i64)).max(0) as u32, ((y + h as i64).min(self.height as i64)).max(0) as u32);
        if w == 0 || h == 0 || x1 <= x0 || y1 <= y0 || frame.width == 0 || frame.height == 0 {
            return;
        }
        let Ok(src) = ImageRef::new(frame.width, frame.height, &frame.bgra, PixelType::U8x4) else { return };
        // Recorte centrado del origen con la proporción del recuadro.
        let (sw, sh) = (frame.width as f64, frame.height as f64);
        let scale = (w as f64 / sw).max(h as f64 / sh);
        let (cw, ch) = ((w as f64 / scale).min(sw), (h as f64 / scale).min(sh));
        let opts = ResizeOptions::new().crop((sw - cw) / 2.0, (sh - ch) / 2.0, cw, ch).resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
        let mut dst = Image::new(w, h, PixelType::U8x4);
        if resizer.resize(&src, &mut dst, &opts).is_err() {
            return;
        }
        let buf = dst.buffer();
        for row in y0..y1 {
            let src_row = (row as i64 - y) as usize * w as usize * 4 + (x0 as i64 - x) as usize * 4;
            let n = (x1 - x0) as usize * 4;
            let at = ((row * self.width + x0) * 4) as usize;
            self.data[at..at + n].copy_from_slice(&buf[src_row..src_row + n]);
        }
    }
}

/// Lo que hay que pintar en un cuadro.
pub struct Scene<'a> {
    pub program: &'a Program,
    pub names: &'a std::collections::BTreeMap<String, String>,
    pub frames: &'a HashMap<String, Arc<Frame>>,
    /// Imágenes de la biblioteca ya descargadas (premultiplicadas), por id de recurso.
    pub assets: &'a HashMap<String, Arc<Frame>>,
    /// Pantalla al aire (inicio/pausa/fin) con los segundos que le quedan, si tiene temporizador.
    pub slate: Option<(&'a Slate, Option<u64>)>,
}

fn rgb_of(hex: &str) -> (u8, u8, u8) {
    let c = hex_to_rgb(hex);
    (c[0] as u8, c[1] as u8, c[2] as u8)
}

impl Canvas {
    /// Rectángulo con opacidad `alpha` (0–1), acotado al lienzo.
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: (u8, u8, u8), alpha: f32) {
        let (x0, y0) = (x.max(0.0) as u32, y.max(0.0) as u32);
        let (x1, y1) = (((x + w).min(self.width as f32)).max(0.0) as u32, ((y + h).min(self.height as f32)).max(0.0) as u32);
        for row in y0..y1 {
            for col in x0..x1 {
                let i = ((row * self.width + col) * 4) as usize;
                for (k, v) in [rgb.2, rgb.1, rgb.0].into_iter().enumerate() {
                    self.data[i + k] = (self.data[i + k] as f32 * (1.0 - alpha) + v as f32 * alpha).round() as u8;
                }
                self.data[i + 3] = 255;
            }
        }
    }

    /// Texto con la esquina superior izquierda de la línea en `(x, y)`.
    pub fn text(&mut self, t: &str, x: f32, y: f32, size: f32, bold: bool, rgb: (u8, u8, u8), alpha: f32) {
        text::draw(&mut self.data, self.width, self.height, t, x, y, size, bold, rgb, alpha);
    }

    /// Texto centrado horizontalmente en `cx`.
    pub fn text_centered(&mut self, t: &str, cx: f32, y: f32, size: f32, bold: bool, rgb: (u8, u8, u8), alpha: f32) {
        self.text(t, cx - text::measure(t, size, bold) / 2.0, y, size, bold, rgb, alpha);
    }

    /// Pinta `img` (premultiplicada) completa dentro de `(x, y, w, h)` conservando su proporción y centrada
    /// (`object-fit: contain`), mezclando su transparencia con lo que haya debajo.
    pub fn blit_contain(&mut self, resizer: &mut Resizer, img: &Frame, x: f32, y: f32, w: f32, h: f32) {
        if img.width == 0 || img.height == 0 || w < 1.0 || h < 1.0 {
            return;
        }
        let scale = (w / img.width as f32).min(h / img.height as f32);
        let (dw, dh) = (((img.width as f32 * scale).round() as u32).max(1), ((img.height as f32 * scale).round() as u32).max(1));
        let Ok(src) = ImageRef::new(img.width, img.height, &img.bgra, PixelType::U8x4) else { return };
        let mut dst = Image::new(dw, dh, PixelType::U8x4);
        if resizer.resize(&src, &mut dst, &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))).is_err() {
            return;
        }
        let (ox, oy) = ((x + (w - dw as f32) / 2.0).round() as i64, (y + (h - dh as f32) / 2.0).round() as i64);
        let buf = dst.buffer();
        for row in 0..dh as i64 {
            let cy = oy + row;
            if cy < 0 || cy >= self.height as i64 {
                continue;
            }
            for col in 0..dw as i64 {
                let cx = ox + col;
                if cx < 0 || cx >= self.width as i64 {
                    continue;
                }
                let s = ((row as u32 * dw + col as u32) * 4) as usize;
                let d = ((cy as u32 * self.width + cx as u32) * 4) as usize;
                let inv = 255 - buf[s + 3] as u32;
                for k in 0..3 {
                    self.data[d + k] = (buf[s + k] as u32 + self.data[d + k] as u32 * inv / 255).min(255) as u8; // premultiplicado: src + dst·(1−a)
                }
                self.data[d + 3] = 255;
            }
        }
    }
}

/// Imagen decodificada → BGRA premultiplicado (lo que esperan `blit_*`).
pub fn decode_image(bytes: &[u8]) -> Option<Frame> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut bgra = Vec::with_capacity(rgba.as_raw().len());
    for p in rgba.as_raw().chunks_exact(4) {
        let a = p[3] as u32;
        let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        bgra.extend_from_slice(&[m(p[2]), m(p[1]), m(p[0]), p[3]]);
    }
    Some(Frame { width, height, bgra })
}

/// Pinta un cuadro del programa: fondo, personas con sus nombres y, si hay una pantalla al aire,
/// la pantalla en su lugar. El contenido compartido (pantalla/medios) llega en una fase siguiente.
pub fn compose(canvas: &mut Canvas, resizer: &mut Resizer, scene: &Scene, format: OutputFormat) {
    let w = canvas.width as f32;
    let u = w / 100.0; // 1cqw
    let program = &scene.program;
    // Con una pantalla al aire se ve el programa "vacío" que define el propio core: sin personas ni audio.
    let effective;
    let program = match scene.slate {
        Some((slate, _)) => {
            effective = slate_program(program, slate);
            &effective
        }
        None => *program,
    };
    canvas.fill(rgb_of(&program.background));
    if let Some(bg) = program.background_asset.as_ref().and_then(|id| scene.assets.get(id)) {
        canvas.blit_cover(resizer, bg, 0, 0, canvas.width, canvas.height);
    }
    if let Some((slate, remaining)) = scene.slate {
        // Fondo generado (Colmena/Aurora/Líneas) salvo que la pantalla traiga su propia imagen.
        if !slate.background_asset.as_ref().is_some_and(|id| scene.assets.contains_key(id))
            && let Some(art) = crate::slate_art::cached(slate.style, &slate.background, &slate.accent, canvas.width, canvas.height)
        {
            canvas.blit_cover(resizer, &art, 0, 0, canvas.width, canvas.height);
        }
        draw_slate(canvas, resizer, slate, remaining, format, scene.assets);
        return;
    }
    let content_layout = program.layout == streamhive_core::model::Layout::Screen;
    for Tile { kind, rect } in tiles(program, format) {
        let (cw, ch) = (canvas.width as f64, canvas.height as f64);
        let px = |v: f64, total: f64| (v / 100.0 * total).round();
        let (tx, ty, tw, th) = (px(rect.left, cw), px(rect.top, ch), px(rect.width, cw), px(rect.height, ch));
        let TileKind::Camera(id) = kind else {
            // Contenido compartido: fondo oscuro y la pantalla o la imagen entera (`object-fit: contain`).
            canvas.fill_rect(tx as f32, ty as f32, tw as f32, th as f32, (0x08, 0x0e, 0x16), 1.0);
            let shared = program.screen.as_ref().and_then(|id| scene.frames.get(&crate::live::screen_key(id))).or_else(|| program.media_asset.as_ref().and_then(|id| scene.assets.get(id).or_else(|| scene.frames.get(crate::media_play::VIDEO_KEY))));
            match shared {
                Some(img) => canvas.blit_contain(resizer, img, tx as f32, ty as f32, tw as f32, th as f32),
                None => canvas.text_centered("Esperando contenido", tx as f32 + tw as f32 / 2.0, ty as f32 + th as f32 / 2.0 - 0.75 * u, 1.5 * u, false, (0x77, 0x91, 0xa5), 1.0),
            }
            continue;
        };
        let name = scene.names.get(&id).cloned().unwrap_or_default();
        match scene.frames.get(&id) {
            Some(frame) => canvas.blit_cover(resizer, frame, tx as i64, ty as i64, tw as u32, th as u32),
            None => {
                // Sin video todavía: fondo del recuadro y la inicial de la persona.
                canvas.fill_rect(tx as f32, ty as f32, tw as f32, th as f32, (0x1b, 0x27, 0x33), 1.0);
                let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                let size = (th as f32 * 0.3).min(tw as f32 * 0.3);
                canvas.text_centered(&initial, tx as f32 + tw as f32 / 2.0, ty as f32 + th as f32 / 2.0 - size * 0.58, size, true, (0xe8, 0xee, 0xf3), 1.0);
            }
        }
        if program.names && !name.is_empty() {
            // Rótulo con el nombre: mismas medidas que `.lower-third` (más pequeño en composición de contenido).
            let (font, margin, padx, pady, bar) = if content_layout { (1.0, 0.4, 0.5, 0.3, 0.2) } else { (1.55, 1.4, 1.2, 0.75, 0.3) };
            let (font, margin, padx, pady, bar) = (font * u, margin * u, padx * u, pady * u, bar * u);
            let label = text::ellipsize(&name, font, false, tw as f32 * 0.9 - 2.0 * padx - bar);
            let (lw, lh) = (text::measure(&label, font, false) + 2.0 * padx + bar, font * 1.15 + 2.0 * pady);
            let (lx, ly) = (tx as f32 + margin, ty as f32 + th as f32 - margin - lh);
            canvas.fill_rect(lx, ly, lw, lh, (0x0d, 0x19, 0x21), 0.88);
            canvas.fill_rect(lx, ly, bar, lh, (0xb9, 0xee, 0x79), 1.0);
            canvas.text(&label, lx + bar + padx, ly + pady, font, false, (0xff, 0xff, 0xff), 1.0);
        }
    }
}

/// Pantalla de inicio/pausa/fin, con las medidas de `SlateView.tsx` y `workspace.css` (1 cqw = 1 % del ancho).
fn draw_slate(canvas: &mut Canvas, resizer: &mut Resizer, slate: &Slate, remaining: Option<u64>, format: OutputFormat, assets: &HashMap<String, Arc<Frame>>) {
    let portrait = format == OutputFormat::Portrait;
    let u = canvas.width as f32 / 100.0;
    let has_image = slate.background_asset.as_ref().is_some_and(|id| assets.contains_key(id));
    let ink = if slate.background_asset.is_some() { (0xf5, 0xf8, 0xfa) } else { rgb_of(ink_for(&slate.background)) };
    let accent = rgb_of(&slate.accent);
    let logo = if !slate.show_logo { None } else { slate.logo_asset.as_ref().and_then(|id| assets.get(id)).cloned() };
    let corner = slate.logo_position == streamhive_core::model::LogoPosition::Corner;
    if corner && let Some(l) = &logo {
        let (mw, mh) = if portrait { (26.0, 12.0) } else { (13.0, 7.0) };
        canvas.blit_contain(resizer, l, canvas.width as f32 - 3.5 * u - mw * u, 3.5 * u, mw * u, mh * u);
    }
    // Líneas de texto: (texto, tamaño en cqw, negrita, color, opacidad, margen superior extra en cqw)
    let size_of = |t: &str, base: f64| fitted_size(t, if portrait { base * 1.6 } else { base }) as f32 * u;
    let has_timer = remaining.is_some();
    let done = remaining == Some(0);
    let timer_text = if done && !slate.done_label.is_empty() { slate.done_label.clone() } else { format_countdown(remaining.unwrap_or(0) as f64) };
    enum Row<'a> {
        Logo(&'a Frame, f32, f32),
        Text(String, f32, bool, (u8, u8, u8), f32, f32),
        Rule,
    }
    let mut rows: Vec<Row> = Vec::new();
    if !corner && let Some(l) = &logo {
        let (mw, mh) = if portrait { (46.0, 16.0) } else { (22.0, 9.0) };
        let scale = (mw * u / l.width as f32).min(mh * u / l.height as f32).min(f32::MAX);
        rows.push(Row::Logo(l, l.width as f32 * scale, l.height as f32 * scale + 0.6 * u));
    }
    if !slate.brand_line.is_empty() {
        rows.push(Row::Text(slate.brand_line.clone(), size_of(&slate.brand_line, 1.9), true, accent, 1.0, 0.0));
    }
    rows.push(Row::Text(slate.title.clone(), size_of(&slate.title, 6.0), true, ink, 1.0, 0.0));
    rows.push(Row::Rule);
    if !slate.subtitle.is_empty() {
        rows.push(Row::Text(slate.subtitle.clone(), size_of(&slate.subtitle, 2.6), false, ink, 0.85, 0.0));
    }
    if has_timer && !done && !slate.timer_label.is_empty() {
        rows.push(Row::Text(slate.timer_label.clone(), size_of(&slate.timer_label, 2.2), false, ink, 0.8, 1.0 * u));
    }
    if has_timer {
        let with_label = done && !slate.done_label.is_empty();
        rows.push(Row::Text(timer_text.clone(), size_of(&timer_text, if with_label { 3.4 } else { 8.0 }), !with_label, ink, 1.0, 0.0));
    }
    let (rule_w, rule_h) = if portrait { (12.0 * u, 0.7 * u) } else { (6.0 * u, 0.35 * u) };
    let (gap, pad_x, pad_y) = (1.6 * u, 4.0 * u, 3.0 * u);
    let height_of = |r: &Row| match r {
        Row::Logo(_, _, h) => *h,
        Row::Text(_, size, _, _, _, extra) => size * 1.15 + extra,
        Row::Rule => rule_h + 0.6 * u,
    };
    let width_of = |r: &Row| match r {
        Row::Logo(_, w, _) => *w,
        Row::Text(t, size, bold, ..) => text::measure(t, *size, *bold),
        Row::Rule => rule_w,
    };
    let inner_h: f32 = rows.iter().map(height_of).sum::<f32>() + gap * (rows.len().saturating_sub(1)) as f32;
    let inner_w = rows.iter().map(width_of).fold(0.0, f32::max);
    let (card_w, card_h) = (inner_w + 2.0 * pad_x, inner_h + 2.0 * pad_y);
    let (cx, top) = (canvas.width as f32 / 2.0, (canvas.height as f32 - card_h) / 2.0);
    if has_image {
        canvas.fill_rect(cx - card_w / 2.0, top, card_w, card_h, (8, 12, 18), 0.62);
    }
    let mut y = top + pad_y;
    for r in &rows {
        let h = height_of(r);
        match r {
            Row::Logo(img, w, hh) => canvas.blit_contain(resizer, img, cx - w / 2.0, y, *w, *hh - 0.6 * u),
            Row::Text(t, size, bold, color, alpha, extra) => canvas.text_centered(t, cx, y + extra, *size, *bold, *color, *alpha),
            Row::Rule => canvas.fill_rect(cx - rule_w / 2.0, y + 0.2 * u, rule_w, rule_h, accent, 1.0),
        }
        y += h + gap;
    }
}

/// Fuentes de audio que suenan en el programa: micrófonos de quienes están en pantalla (si están
/// activados) y el audio de la pantalla compartida cuando el anfitrión lo pidió. Con una pantalla de
/// inicio/pausa/fin al aire no se oye nada.
fn audible_ids(program: &Program, slate: Option<&Slate>) -> Vec<String> {
    if let Some(slate) = slate {
        return if slate.music_asset.is_some() { vec![crate::media_play::MUSIC_KEY.to_string()] } else { vec![] };
    }
    let mut ids = if program.microphones_enabled { program.identities.clone() } else { vec![] };
    if program.layout == streamhive_core::model::Layout::Screen && program.screen_audio && let Some(id) = &program.screen {
        ids.push(crate::live::screen_key(id));
    }
    if program.layout == streamhive_core::model::Layout::Screen && program.screen.is_none() && program.media_asset.is_some() {
        ids.push(crate::media_play::AUDIO_KEY.to_string());
    }
    ids
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
}

/// Recursos de la biblioteca que hay que descargar para pintar este estado.
fn wanted_assets(st: &streamhive_client::RenderState) -> Vec<String> {
    let mut ids: Vec<String> = st.program.background_asset.iter().cloned().collect();
    // Solo imágenes: los vídeos de la biblioteca aún no se reproducen en el compositor nativo.
    ids.extend(st.program.media_asset.iter().filter(|id| st.assets.iter().any(|a| &a.id == *id && a.kind == "image")).cloned());
    for slate in [&st.slates.start, &st.slates.pause, &st.slates.end] {
        ids.extend(slate.background_asset.iter().cloned());
        ids.extend(slate.logo_asset.iter().cloned());
    }
    ids
}

/// Archivos (vídeo, audio, música de pantallas) que hay que tener en disco para reproducirlos.
fn wanted_files(st: &streamhive_client::RenderState) -> Vec<String> {
    let mut ids: Vec<String> = st.program.media_asset.iter().filter(|id| st.assets.iter().any(|a| &a.id == *id && a.kind != "image")).cloned().collect();
    for slate in [&st.slates.start, &st.slates.pause, &st.slates.end] {
        ids.extend(slate.music_asset.iter().cloned());
    }
    ids
}

/// Lo que debe sonar/verse de la biblioteca ahora: (especificación, posición en s, volumen).
fn content_media(st: &streamhive_client::RenderState, now_server_ms: f64) -> Option<(crate::media_play::Spec, f64, f32)> {
    let p = &st.program;
    if p.layout != streamhive_core::model::Layout::Screen || p.screen.is_some() {
        return None;
    }
    let id = p.media_asset.as_ref()?;
    let asset = st.assets.iter().find(|a| &a.id == id)?;
    if asset.kind == "image" {
        return None;
    }
    let pb = &p.playback;
    let spec = crate::media_play::Spec { asset: id.clone(), playing: pb.playing, looped: pb.looped, position_bits: pb.position.to_bits(), started_at_ms: pb.started_at_ms, video: asset.kind == "video" };
    Some((spec, streamhive_core::composition::playback_time(pb, now_server_ms, f64::INFINITY), pb.volume as f32))
}

/// Música de la pantalla al aire: en bucle desde que se mostró, con su volumen.
fn slate_music(st: &streamhive_client::RenderState, now_server_ms: f64) -> Option<(crate::media_play::Spec, f64, f32)> {
    let shown = shown_slate(Some(&st.slates), st.active_slate.as_ref())?;
    let id = shown.slate.music_asset.as_ref()?;
    let spec = crate::media_play::Spec { asset: id.clone(), playing: true, looped: true, position_bits: 0, started_at_ms: None, video: false };
    let _ = now_server_ms;
    Some((spec, 0.0, shown.slate.music_volume as f32))
}

pub fn dimensions(format: OutputFormat) -> (u32, u32) {
    if format == OutputFormat::Portrait { (1080, 1920) } else { (1920, 1080) }
}

fn ffmpeg_args(w: u32, h: u32, audio_port: u16) -> Vec<String> {
    let v = |s: &str| s.to_string();
    [
        "-hide_banner", "-loglevel", "error",
        // El vídeo va primero: ffmpeg abre y sondea las entradas en orden, y el audio (TCP, ffmpeg escucha)
        // se conecta desde otra tarea sin frenar al vídeo. El vídeo lleva reloj de pared para que los
        // cuadros perdidos no acorten el programa; el audio cuenta muestras (un bloque cada 10 ms reales).
        "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &format!("{w}x{h}"), "-framerate", &FPS.to_string(), "-use_wallclock_as_timestamps", "1", "-i", "pipe:0",
        "-f", "s16le", "-ar", "48000", "-ac", "2", "-i", &format!("tcp://127.0.0.1:{audio_port}?listen=1"),
        // Paso intermedio local: el backend lo decodifica y lo vuelve a codificar a H.264, así que aquí
        // basta un códec barato y de calidad alta. MPEG-4 parte 2 y no MJPEG: MJPEG sale en rango
        // completo (`yuvj420p`) y el backend lo reetiqueta como `yuv420p` sin convertir, lo que
        // expande el contraste ((32,64,96) salía como (17,54,90)).
        "-c:v", "mpeg4", "-q:v", "2", "-g", "30", "-pix_fmt", "yuv420p",
        "-c:a", "pcm_s16le",
        "-map", "0:v", "-map", "1:a",
        "-f", "matroska", "-live", "1", "pipe:1",
    ]
    .map(v)
    .into()
}

/// Un compositor en marcha. Al soltarlo se detiene y cierra la ingesta.
pub struct Running {
    pub format: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Mantiene un compositor por cada formato que el backend pida y lo detiene cuando deja de pedirlo.
/// Dentro del runtime de red. `status` recibe el último error (o `None` cuando todo va bien).
pub async fn supervise(client: Client, frames: Shared, bus: Arc<Bus>, status: Arc<std::sync::Mutex<Option<String>>>) {
    let mut running: HashMap<String, (String, Running)> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Ok(targets) = client.renderers().await else { continue };
        if targets.is_empty() {
            // Nadie pide compositor (p. ej. terminó la grabación): un fallo anterior ya no tiene sentido.
            *status.lock().unwrap() = None;
        }
        running.retain(|format, (token, r)| targets.iter().any(|t| &t.format == format && t.render_token().as_deref() == Some(token.as_str())) && !r.task.is_finished());
        for t in targets {
            let Some(token) = t.render_token() else { continue };
            if running.contains_key(&t.format) {
                continue;
            }
            let (c, f, b, st, tk, fmt) = (client.clone(), frames.clone(), bus.clone(), status.clone(), token.clone(), t.format.clone());
            let task = tokio::spawn(async move {
                let mut r = run(c.clone(), f, b, &tk, &fmt).await;
                if r.is_err() {
                    // Al parar la grabación el backend cierra la ingesta un instante antes de retirar el destino:
                    // si ya no lo pide, no es un fallo.
                    tokio::time::sleep(Duration::from_millis(2000)).await;
                    let wanted = c.renderers().await.map(|t| t.iter().any(|x| x.render_token().as_deref() == Some(tk.as_str()))).unwrap_or(true);
                    if !wanted {
                        r = Ok(());
                    }
                }
                if let Err(e) = &r {
                    eprintln!("{e}");
                }
                *st.lock().unwrap() = r.err();
            });
            running.insert(t.format.clone(), (token, Running { format: t.format, task }));
        }
    }
}

async fn run(client: Client, frames: Shared, bus: Arc<Bus>, token: &str, format: &str) -> Result<(), String> {
    let fmt = if format == "portrait" { OutputFormat::Portrait } else { OutputFormat::Landscape };
    let (w, h) = dimensions(fmt);
    // 1. El estado del programa y su confirmación (el backend espera el ack para dar el inicio por bueno).
    let state = client.render_state(token, format).await.map_err(|e| format!("Compositor: {e}"))?;
    client.render_ack(token, state.program.revision, format).await.map_err(|e| format!("Compositor: {e}"))?;
    // 2. La ingesta.
    let url = client.ingest_url(token, format).map_err(|e| e.to_string())?;
    let (mut ws, _) = tokio_tungstenite::connect_async(url.as_str()).await.map_err(|e| format!("Compositor: no se pudo abrir la ingesta: {e}"))?;
    // 3. El codificador.
    let mut command = tokio::process::Command::new(crate::launcher::ffmpeg_bin());
    let audio_port = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|e| format!("Compositor: sin puerto libre: {e}"))?;
    command.args(ffmpeg_args(w, h, audio_port)).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::inherit()).kill_on_drop(true);
    // Si la app muere sin limpiar, ffmpeg no debe quedar vivo consumiendo CPU.
    crate::launcher::die_with_parent(&mut command, 9);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Compositor: no se pudo lanzar ffmpeg: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg sin entrada")?;
    let mut stdout = child.stdout.take().ok_or("ffmpeg sin salida")?;
    // WebM de ffmpeg → WebSocket.
    let pump = tokio::spawn(async move {
        let mut buf = vec![0u8; 64 * 1024];
        // Diagnóstico: `STREAMHIVE_DUMP_INGEST=ruta` guarda lo mismo que se envía al backend.
        let mut dump = match std::env::var_os("STREAMHIVE_DUMP_INGEST") {
            Some(p) => tokio::fs::File::create(p).await.ok(),
            None => None,
        };
        while let Ok(n) = stdout.read(&mut buf).await {
            if let Some(f) = dump.as_mut() {
                let _ = f.write_all(&buf[..n]).await;
            }
            if n == 0 || ws.send(tokio_tungstenite::tungstenite::Message::Binary(buf[..n].to_vec().into())).await.is_err() {
                break;
            }
        }
        let _ = ws.close(None).await;
    });
    // 4. Estado del programa en segundo plano (2 veces por segundo) y el bucle de cuadros.
    // Estado del servidor y diferencia de reloj (servidor − local, ms) medida al recibirlo.
    let offset_of = |st: &streamhive_client::RenderState| st.server_time_ms as f64 - now_ms();
    let shared = Arc::new(std::sync::Mutex::new((state.clone(), offset_of(&state))));
    let assets: Arc<std::sync::Mutex<HashMap<String, Arc<Frame>>>> = Arc::default();
    // Vídeos/audios de la biblioteca ya descargados a disco (carpeta propia de este proceso).
    let media_dir = std::env::temp_dir().join(format!("streamhive-media-{}", std::process::id()));
    let files: Arc<std::sync::Mutex<HashMap<String, std::path::PathBuf>>> = Arc::default();
    let poller = {
        let (c, tk, fm, sh, assets, files, dir) = (client.clone(), token.to_string(), format.to_string(), shared.clone(), assets.clone(), files.clone(), media_dir.clone());
        tokio::spawn(async move {
            let mut acked = state.program.revision;
            let mut requested: std::collections::HashSet<String> = Default::default();
            loop {
                if let Ok(next) = c.render_state(&tk, &fm).await {
                    if next.program.revision != acked && c.render_ack(&tk, next.program.revision, &fm).await.is_ok() {
                        acked = next.program.revision;
                    }
                    // Imágenes que el programa o sus pantallas usan y aún no se han pedido (una sola vez cada una).
                    for id in wanted_assets(&next) {
                        if requested.insert(id.clone()) {
                            let (c, assets) = (c.clone(), assets.clone());
                            tokio::spawn(async move {
                                let Ok(bytes) = c.download_asset(&id).await else { return };
                                if let Ok(Some(frame)) = tokio::task::spawn_blocking(move || decode_image(&bytes)).await {
                                    assets.lock().unwrap().insert(id, Arc::new(frame));
                                }
                            });
                        }
                    }
                    for id in wanted_files(&next) {
                        if requested.insert(format!("file:{id}")) {
                            let (c, files, dir) = (c.clone(), files.clone(), dir.clone());
                            tokio::spawn(async move {
                                let Ok(bytes) = c.download_asset(&id).await else { return };
                                let path = dir.join(id.replace(['/', '\\'], "_"));
                                if tokio::fs::create_dir_all(&dir).await.is_ok() && tokio::fs::write(&path, bytes).await.is_ok() {
                                    files.lock().unwrap().insert(id, path);
                                }
                            });
                        }
                    }
                    let offset = offset_of(&next);
                    *sh.lock().unwrap() = (next, offset);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
    };
    // Audio: un bloque de 10 ms por tic de reloj real; si el bucle se atrasa, recupera los bloques perdidos.
    let audio_state = shared.clone();
    let mixer_bus = bus.clone();
    let mixer = tokio::spawn(async move {
        let bus = mixer_bus;
        // ffmpeg abre el puerto de audio cuando termina de sondear el vídeo: se reintenta.
        let mut audio = None;
        for _ in 0..500 {
            if let Ok(s) = tokio::net::TcpStream::connect(("127.0.0.1", audio_port)).await {
                audio = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let Some(mut audio) = audio else {
            eprintln!("Compositor: ffmpeg no abrió la entrada de audio");
            return;
        };
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
        let mut sent = 0usize;
        loop {
            tick.tick().await;
            if std::env::var_os("STREAMHIVE_DEBUG_COMPOSITOR").is_some() && sent % 96_000 == 0 {
                eprintln!("compositor: audio enviado {sent} bytes");
            }
            let ids: Vec<String> = {
                let guard = audio_state.lock().unwrap();
                let st = &guard.0;
                // Con una pantalla al aire no se oye a nadie (lo define `slate_program`).
                audible_ids(&st.program, shown_slate(Some(&st.slates), st.active_slate.as_ref()).map(|s| s.slate))
            };
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            let block: Vec<u8> = bus.next_block(&refs).into_iter().flat_map(i16::to_le_bytes).collect();
            sent += block.len();
            if let Err(e) = audio.write_all(&block).await {
                eprintln!("Compositor: se cerró el audio: {e}");
                break;
            }
        }
    });
    let (mut canvas, mut resizer) = (Canvas::new(w, h), Resizer::new());
    let mut media = crate::media_play::Player::new(crate::media_play::AUDIO_KEY, bus.clone());
    let mut music = crate::media_play::Player::new(crate::media_play::MUSIC_KEY, bus.clone());
    let mut tick = tokio::time::interval(Duration::from_micros(1_000_000 / FPS as u64));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result = loop {
        tick.tick().await;
        let (state, offset) = shared.lock().unwrap().clone();
        let mut snapshot: HashMap<String, Arc<Frame>> = frames.lock().unwrap().latest.clone();
        let now_server = now_ms() + offset;
        let path_of = |id: &str| files.lock().unwrap().get(id).cloned();
        media.sync(content_media(&state, now_server), &path_of);
        music.sync(slate_music(&state, now_server), &path_of);
        if let Some(f) = media.frame.lock().unwrap().clone() {
            snapshot.insert(crate::media_play::VIDEO_KEY.to_string(), f);
        }
        let loaded = assets.lock().unwrap().clone();
        let shown = shown_slate(Some(&state.slates), state.active_slate.as_ref());
        let slate = shown.map(|s| (s.slate, s.ends_at_ms.map(|end| streamhive_core::slate::remaining_seconds(end as f64, now_ms(), offset))));
        compose(&mut canvas, &mut resizer, &Scene { program: &state.program, names: &state.names, frames: &snapshot, assets: &loaded, slate }, fmt);
        if stdin.write_all(&canvas.data).await.is_err() {
            break Err("Compositor: ffmpeg se cerró".to_string());
        }
    };
    poller.abort();
    let _ = std::fs::remove_dir_all(&media_dir);
    pump.abort();
    mixer.abort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamhive_core::model::{ContentMode, Layout, SlateStyle};

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Arc<Frame> {
        Arc::new(Frame { width: w, height: h, bgra: bgra.repeat((w * h) as usize) })
    }

    fn names() -> std::collections::BTreeMap<String, String> {
        [("a".to_string(), "Ana Pérez".to_string()), ("b".to_string(), "Beto".to_string())].into()
    }

    /// Pinta sin nombres propios ni pantallas (lo que hacían los primeros tests).
    fn render(c: &mut Canvas, r: &mut Resizer, program: &Program, frames: &HashMap<String, Arc<Frame>>) {
        let mut p = program.clone();
        p.names = false;
        let (n, a) = (names(), HashMap::new());
        compose(c, r, &Scene { program: &p, names: &n, frames, assets: &a, slate: None }, OutputFormat::Landscape);
    }

    fn count_different(c: &Canvas, from: (u32, u32), to: (u32, u32), bg: [u8; 4]) -> usize {
        (from.1..to.1).flat_map(|y| (from.0..to.0).map(move |x| (x, y))).filter(|&(x, y)| c.pixel(x, y) != bg).count()
    }

    fn one_person(names_on: bool) -> Program {
        let mut p = Program::default();
        p.layout = Layout::Spotlight;
        p.identities = vec!["a".into()];
        p.spotlight = Some("a".into());
        p.names = names_on;
        p
    }

    #[test]
    fn the_name_label_sits_at_the_bottom_left_of_the_tile_and_only_when_names_are_on() {
        let frames = HashMap::from([("a".to_string(), solid(64, 36, [60, 60, 60, 255]))]);
        let (n, assets) = (names(), HashMap::new());
        let draw = |on: bool| {
            let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
            compose(&mut c, &mut r, &Scene { program: &one_person(on), names: &n, frames: &frames, assets: &assets, slate: None }, OutputFormat::Landscape);
            c
        };
        let (with, without) = (draw(true), draw(false));
        let t = &tiles(&one_person(true), OutputFormat::Landscape)[0].rect;
        let (left, bottom) = (((t.left / 100.0) * 640.0) as u32, (((t.top + t.height) / 100.0) * 360.0) as u32);
        let region = |c: &Canvas| count_different(c, (left, bottom - 40), (left + 140, bottom), [60, 60, 60, 255]);
        assert!(region(&with) > 500, "el rótulo cubre una zona apreciable: {}", region(&with));
        assert_eq!(region(&without), 0, "sin nombres no se toca el video");
        // La barra de acento (#b9ee79 → BGRA 79,ee,b9) está en el borde izquierdo del rótulo.
        assert!((bottom - 40..bottom).any(|y| with.pixel(left + 9, y) == [0x79, 0xee, 0xb9, 255]), "barra de acento");
    }

    #[test]
    fn a_person_without_video_shows_a_tile_and_their_initial() {
        let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
        let (n, assets, frames) = (names(), HashMap::new(), HashMap::new());
        compose(&mut c, &mut r, &Scene { program: &one_person(false), names: &n, frames: &frames, assets: &assets, slate: None }, OutputFormat::Landscape);
        let t = &tiles(&one_person(false), OutputFormat::Landscape)[0].rect;
        let (cx, cy) = ((((t.left + t.width / 2.0) / 100.0) * 640.0) as u32, (((t.top + t.height / 2.0) / 100.0) * 360.0) as u32);
        assert_eq!(c.pixel(cx - 100, cy - 60), [0x33, 0x27, 0x1b, 255], "fondo del recuadro");
        assert!(count_different(&c, (cx - 30, cy - 30), (cx + 30, cy + 30), [0x33, 0x27, 0x1b, 255]) > 50, "inicial «A» dibujada");
    }

    fn slate(title: &str, timer: u32) -> Slate {
        Slate { title: title.into(), background: "#102030".into(), timer_seconds: timer, style: SlateStyle::Liso, ..Slate::default() }
    }

    fn render_slate(slate: &Slate, remaining: Option<u64>, format: OutputFormat, assets: &HashMap<String, Arc<Frame>>) -> Canvas {
        let (w, h) = if format == OutputFormat::Portrait { (270, 480) } else { (640, 360) };
        let (mut c, mut r) = (Canvas::new(w, h), Resizer::new());
        let frames = HashMap::from([("a".to_string(), solid(64, 36, [0, 0, 255, 255]))]);
        let n = names();
        compose(&mut c, &mut r, &Scene { program: &one_person(true), names: &n, frames: &frames, assets, slate: Some((slate, remaining)) }, format);
        c
    }

    #[test]
    fn a_slate_replaces_the_program_and_draws_its_title_in_a_readable_colour() {
        let c = render_slate(&slate("Volvemos pronto", 0), None, OutputFormat::Landscape, &HashMap::new());
        assert_eq!(c.pixel(2, 2), [0x30, 0x20, 0x10, 255], "fondo de la pantalla");
        for y in 0..360 {
            for x in 0..640 {
                assert_ne!(c.pixel(x, y), [0, 0, 255, 255], "la cámara no se ve mientras hay una pantalla");
            }
        }
        // Fondo oscuro → tinta clara: hay píxeles casi blancos en el centro.
        assert!((100..260).any(|y| (150..490).any(|x| { let p = c.pixel(x, y); p[0] > 200 && p[1] > 200 && p[2] > 200 })), "título legible");
    }

    #[test]
    fn the_timer_shows_the_remaining_time_and_the_done_label_when_it_reaches_zero() {
        let mut s = slate("Pausa", 90);
        s.done_label = "Ya volvemos".into();
        let running = render_slate(&s, Some(90), OutputFormat::Landscape, &HashMap::new());
        let done = render_slate(&s, Some(0), OutputFormat::Landscape, &HashMap::new());
        let none = render_slate(&s, None, OutputFormat::Landscape, &HashMap::new());
        let ink = |c: &Canvas| count_different(c, (0, 200), (640, 360), [0x30, 0x20, 0x10, 255]);
        assert!(ink(&running) > 300, "el temporizador dibuja tinta");
        assert_ne!(running.data, done.data, "cambia al llegar a cero");
        // A cero, la etiqueta de fin sustituye al «00:00»: con y sin etiqueta el cuadro es distinto.
        let mut no_label = s.clone();
        no_label.done_label.clear();
        let done_plain = render_slate(&no_label, Some(0), OutputFormat::Landscape, &HashMap::new());
        assert_ne!(done.data, done_plain.data, "se muestra la etiqueta de fin");
        // Y mientras corre, la etiqueta de fin no aparece: da igual que exista o no.
        let running_plain = render_slate(&no_label, Some(90), OutputFormat::Landscape, &HashMap::new());
        assert_eq!(running.data, running_plain.data, "la etiqueta de fin solo se ve al terminar");
        assert_ne!(running.data, none.data, "sin temporizador no hay cuenta atrás");
        let ticking = render_slate(&s, Some(89), OutputFormat::Landscape, &HashMap::new());
        assert_ne!(running.data, ticking.data, "cada segundo se redibuja");
    }

    #[test]
    fn a_long_title_shrinks_to_stay_on_one_line_inside_the_canvas() {
        let long = "Un título larguísimo que en una sola línea no cabría nunca en el lienzo de la emisión";
        let c = render_slate(&slate(long, 0), None, OutputFormat::Landscape, &HashMap::new());
        // Nada de tinta pegada a los bordes laterales: el texto se redujo en lugar de desbordar.
        assert_eq!(count_different(&c, (0, 0), (4, 360), [0x30, 0x20, 0x10, 255]), 0);
        assert_eq!(count_different(&c, (636, 0), (640, 360), [0x30, 0x20, 0x10, 255]), 0);
    }

    #[test]
    fn portrait_slates_use_the_taller_canvas() {
        let c = render_slate(&slate("Hola", 0), None, OutputFormat::Portrait, &HashMap::new());
        assert_eq!((c.width, c.height), (270, 480));
        assert!(count_different(&c, (0, 150), (270, 330), [0x30, 0x20, 0x10, 255]) > 100);
    }

    #[test]
    fn a_background_image_covers_the_slate_and_gets_a_dark_card_behind_the_text() {
        let mut s = slate("Con imagen", 0);
        s.background_asset = Some("bg".into());
        let assets = HashMap::from([("bg".to_string(), solid(32, 18, [0, 200, 0, 255]))]); // verde
        let c = render_slate(&s, None, OutputFormat::Landscape, &assets);
        assert_eq!(c.pixel(2, 2), [0, 200, 0, 255], "la imagen llena el lienzo");
        let behind = c.pixel(320, 150);
        assert!(behind[1] < 200, "tarjeta oscura (62 %) tras el texto: {behind:?}");
    }

    #[test]
    fn a_logo_keeps_its_aspect_ratio_and_its_transparency() {
        // Logo 2:1 con la mitad izquierda opaca y la derecha transparente (premultiplicado).
        let (w, h) = (40u32, 20u32);
        let mut bgra = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                bgra.extend_from_slice(if x < w / 2 { &[0u8, 0, 255, 255] } else { &[0u8, 0, 0, 0] });
            }
        }
        let logo = Frame { width: w, height: h, bgra };
        let (mut c, mut r) = (Canvas::new(100, 100), Resizer::new());
        c.fill((0, 0, 255));
        c.fill_rect(0.0, 0.0, 100.0, 100.0, (0, 255, 0), 1.0); // fondo verde
        c.blit_contain(&mut r, &logo, 10.0, 10.0, 80.0, 80.0);
        // Cabe a 80×40 centrado verticalmente (y 30..70): arriba y abajo sigue el fondo.
        assert_eq!(c.pixel(30, 15), [0, 255, 0, 255]);
        assert_eq!(c.pixel(30, 50), [0, 0, 255, 255], "parte opaca");
        assert_eq!(c.pixel(70, 50), [0, 255, 0, 255], "parte transparente deja ver el fondo");
    }

    #[test]
    fn decoded_images_are_premultiplied_bgra() {
        let mut png = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 100, 50, 128]));
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let f = decode_image(&png).expect("png válido");
        assert_eq!((f.width, f.height), (2, 2));
        assert_eq!(&f.bgra[..4], &[25, 50, 100, 128], "B,G,R premultiplicados por 128/255; alfa intacto");
        assert!(decode_image(b"no es una imagen").is_none());
    }

    #[test]
    fn a_camera_fills_its_tile_and_the_rest_keeps_the_background() {
        let mut program = Program::default();
        program.layout = Layout::Spotlight;
        program.identities = vec!["a".into()];
        program.spotlight = Some("a".into());
        program.background = "#102030".into();
        let frames = HashMap::from([("a".to_string(), solid(64, 36, [0, 0, 255, 255]))]); // rojo en BGRA
        let (mut c, mut r) = (Canvas::new(320, 180), Resizer::new());
        render(&mut c, &mut r, &program, &frames);
        let t = tiles(&program, OutputFormat::Landscape);
        assert_eq!(t.len(), 1);
        let rect = t[0].rect;
        let centre = c.pixel((((rect.left + rect.width / 2.0) / 100.0) * 320.0) as u32, (((rect.top + rect.height / 2.0) / 100.0) * 180.0) as u32);
        assert_eq!(centre, [0, 0, 255, 255], "el centro del recuadro es el video");
        assert_eq!(c.pixel(0, 0), [0x30, 0x20, 0x10, 255], "la esquina conserva el fondo");
    }

    #[test]
    fn shared_screen_fills_the_content_tile_whole_and_the_camera_sits_in_the_rail() {
        let mut program = Program::default();
        program.layout = Layout::Screen;
        program.content_mode = ContentMode::Side;
        program.identities = vec!["a".into()];
        program.screen = Some("host".into());
        // Pantalla 16:9 azul y cámara roja: la pantalla ocupa su recuadro entero (misma proporción, sin bandas).
        let frames = HashMap::from([(crate::live::screen_key("host"), solid(64, 36, [255, 0, 0, 255])), ("a".to_string(), solid(32, 18, [0, 0, 255, 255]))]);
        let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
        render(&mut c, &mut r, &program, &frames);
        let t = tiles(&program, OutputFormat::Landscape);
        let mid = |i: usize| c.pixel((((t[i].rect.left + t[i].rect.width / 2.0) / 100.0) * 640.0) as u32, (((t[i].rect.top + t[i].rect.height / 2.0) / 100.0) * 360.0) as u32);
        assert_eq!(t[0].kind, TileKind::Content);
        assert_eq!(mid(0), [255, 0, 0, 255], "el centro del contenido es la pantalla compartida");
        assert_eq!(mid(1), [0, 0, 255, 255], "la cámara va aparte");
    }

    #[test]
    fn shared_content_is_letterboxed_not_stretched_and_a_library_image_works_too() {
        let mut program = Program::default();
        program.layout = Layout::Screen;
        program.content_mode = ContentMode::Full;
        program.media_asset = Some("img".into());
        // Imagen cuadrada en un recuadro 16:9: queda centrada con bandas laterales del color del fondo del área.
        let assets = HashMap::from([("img".to_string(), solid(20, 20, [0, 255, 0, 255]))]);
        let (n, f) = (names(), HashMap::new());
        let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
        compose(&mut c, &mut r, &Scene { program: &program, names: &n, frames: &f, assets: &assets, slate: None }, OutputFormat::Landscape);
        assert_eq!(c.pixel(320, 180), [0, 255, 0, 255], "la imagen se ve en el centro");
        assert_eq!(c.pixel(20, 180), [0x16, 0x0e, 0x08, 255], "a los lados queda el fondo del área, no la imagen estirada");
    }

    #[test]
    fn content_tile_without_source_says_it_is_waiting() {
        let mut program = Program::default();
        program.layout = Layout::Screen;
        program.content_mode = ContentMode::Full;
        let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
        render(&mut c, &mut r, &program, &HashMap::new());
        assert_eq!(c.pixel(5, 5), [0x16, 0x0e, 0x08, 255], "el área de contenido cubre el programa");
        assert!(count_different(&c, (200, 160), (440, 200), [0x16, 0x0e, 0x08, 255]) > 50, "se lee el aviso «Esperando contenido»");
    }

    #[test]
    fn screen_audio_is_mixed_only_when_asked_and_never_under_a_slate() {
        let mut p = Program::default();
        p.layout = Layout::Screen;
        p.identities = vec!["a".into()];
        p.screen = Some("host".into());
        assert_eq!(audible_ids(&p, None), vec!["a".to_string()]);
        p.screen_audio = true;
        assert_eq!(audible_ids(&p, None), vec!["a".to_string(), "host#screen".to_string()]);
        p.microphones_enabled = false;
        assert_eq!(audible_ids(&p, None), vec!["host#screen".to_string()], "el audio de la pantalla no depende de los micrófonos");
        assert!(audible_ids(&p, Some(&Slate::default())).is_empty());
        p.layout = Layout::Grid;
        assert!(audible_ids(&p, None).is_empty(), "fuera de la composición de contenido no suena");
    }

    fn render_state(program: Program) -> streamhive_client::RenderState {
        let asset = |id: &str, kind: &str| streamhive_core::model::Asset { id: id.into(), name: id.into(), filename: id.into(), mime: String::new(), kind: kind.into(), bytes: 1, created: 0 };
        streamhive_client::RenderState {
            program,
            assets: vec![asset("clip", "video"), asset("pic", "image"), asset("song", "audio")],
            server_time_ms: 0,
            slates: Default::default(),
            active_slate: None,
            names: Default::default(),
        }
    }

    #[test]
    fn library_video_plays_from_the_server_clock_and_images_do_not_need_a_player() {
        let mut p = Program::default();
        p.layout = Layout::Screen;
        p.media_asset = Some("clip".into());
        p.playback = streamhive_core::model::Playback { playing: true, position: 2.0, started_at_ms: Some(1000), volume: 0.5, looped: false };
        let (spec, at, volume) = content_media(&render_state(p.clone()), 4000.0).expect("hay que reproducir el vídeo");
        assert!(spec.video && spec.playing);
        assert_eq!(at, 5.0, "2 s guardados + 3 s transcurridos según el reloj del servidor");
        assert_eq!(volume, 0.5);
        assert!(wanted_files(&render_state(p.clone())).contains(&"clip".to_string()));
        assert!(!wanted_images_include(&render_state(p.clone()), "clip"), "un vídeo no se decodifica como imagen");
        p.media_asset = Some("pic".into());
        assert!(content_media(&render_state(p.clone()), 4000.0).is_none(), "las imágenes se pintan, no se reproducen");
        assert!(wanted_images_include(&render_state(p.clone()), "pic"));
        p.media_asset = Some("clip".into());
        p.screen = Some("host".into());
        assert!(content_media(&render_state(p.clone()), 4000.0).is_none(), "la pantalla compartida manda sobre el archivo");
        p.screen = None;
        p.layout = Layout::Grid;
        assert!(content_media(&render_state(p), 4000.0).is_none(), "fuera de la composición de contenido no se reproduce");
    }

    fn wanted_images_include(st: &streamhive_client::RenderState, id: &str) -> bool {
        wanted_assets(st).iter().any(|x| x == id)
    }

    #[test]
    fn slate_music_loops_quietly_while_the_slate_is_up() {
        let mut st = render_state(Program::default());
        st.slates.pause.music_asset = Some("song".into());
        st.slates.pause.music_volume = 0.3;
        assert!(slate_music(&st, 0.0).is_none(), "sin pantalla al aire no hay música");
        st.active_slate = Some(streamhive_core::model::ActiveSlate { kind: streamhive_core::model::SlateKind::Pause, started_at_ms: 0, ends_at_ms: None });
        let (spec, start, volume) = slate_music(&st, 0.0).expect("suena la música de la pausa");
        assert!(spec.looped && spec.playing && !spec.video);
        assert_eq!((start, volume), (0.0, 0.3));
        assert!(wanted_files(&st).contains(&"song".to_string()));
        assert_eq!(audible_ids(&st.program, Some(&st.slates.pause)), vec!["music".to_string()]);
    }

    #[test]
    fn two_cameras_land_in_different_tiles() {
        let mut program = Program::default();
        program.layout = Layout::Grid;
        program.identities = vec!["a".into(), "b".into()];
        let frames = HashMap::from([("a".to_string(), solid(32, 18, [255, 0, 0, 255])), ("b".to_string(), solid(32, 18, [0, 255, 0, 255]))]);
        let (mut c, mut r) = (Canvas::new(640, 360), Resizer::new());
        render(&mut c, &mut r, &program, &frames);
        let t = tiles(&program, OutputFormat::Landscape);
        let mid = |i: usize| c.pixel((((t[i].rect.left + t[i].rect.width / 2.0) / 100.0) * 640.0) as u32, (((t[i].rect.top + t[i].rect.height / 2.0) / 100.0) * 360.0) as u32);
        assert_eq!(mid(0), [255, 0, 0, 255]);
        assert_eq!(mid(1), [0, 255, 0, 255]);
    }

    #[test]
    fn cover_crops_instead_of_stretching() {
        // Frame 2:1 en tres bandas (rojo | verde | azul) dentro de un recuadro cuadrado. Recortando el
        // centro solo queda verde; si se aplastara la imagen entera, los bordes serían rojo y azul.
        let (w, h) = (40u32, 20u32);
        let mut bgra = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                bgra.extend_from_slice(if x < 10 { &[0u8, 0, 255, 255] } else if x < 30 { &[0u8, 255, 0, 255] } else { &[255u8, 0, 0, 255] });
            }
        }
        let frame = Frame { width: w, height: h, bgra };
        let (mut c, mut r) = (Canvas::new(40, 40), Resizer::new());
        c.fill((0, 0, 0));
        c.blit_cover(&mut r, &frame, 0, 0, 40, 40);
        assert_eq!(c.pixel(2, 20), [0, 255, 0, 255], "el borde izquierdo es del centro recortado, no del rojo");
        assert_eq!(c.pixel(37, 20), [0, 255, 0, 255]);
    }

    #[test]
    fn a_tile_partly_outside_the_canvas_is_clipped_not_a_crash() {
        let (mut c, mut r) = (Canvas::new(20, 20), Resizer::new());
        c.fill((0, 0, 0));
        c.blit_cover(&mut r, &Frame { width: 8, height: 8, bgra: [9, 9, 9, 255].repeat(64) }, -10, -10, 20, 20);
        c.blit_cover(&mut r, &Frame { width: 8, height: 8, bgra: [9, 9, 9, 255].repeat(64) }, 15, 15, 20, 20);
        assert_eq!(c.pixel(0, 0), [9, 9, 9, 255]);
        assert_eq!(c.pixel(19, 19), [9, 9, 9, 255]);
    }

    #[test]
    fn dimensions_follow_the_format() {
        assert_eq!(dimensions(OutputFormat::Landscape), (1920, 1080));
        assert_eq!(dimensions(OutputFormat::Portrait), (1080, 1920));
    }

    /// De punta a punta con el backend real: graba (solo grabación) un vídeo de la biblioteca, luego una imagen
    /// y luego una pantalla de pausa con música, y mira el MP4 resultante: colores por fase y audio por fase.
    /// `STREAMHIVE_BIN=$PWD/target/debug/streamhive cargo test -p streamhive-studio e2e_ -- --ignored --nocapture`
    /// Necesita ffmpeg y ffprobe.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "necesita STREAMHIVE_BIN, ffmpeg y ~35 s"]
    async fn e2e_recording_shows_library_video_then_image_then_slate_with_music() {
        use std::process::Command as Cmd;
        use streamhive_core::model::{OutputFormat, SlateKind};
        let dir = std::env::temp_dir().join(format!("sh-e2e-comp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ff = |args: &[&str]| assert!(Cmd::new("ffmpeg").args(["-y", "-loglevel", "error"]).args(args).status().unwrap().success(), "ffmpeg {args:?}");
        let (clip, pic, song) = (dir.join("clip.mp4"), dir.join("pic.png"), dir.join("song.wav"));
        ff(&["-f", "lavfi", "-i", "color=c=red:s=640x360:r=30:d=4", "-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-pix_fmt", "yuv420p", "-shortest", clip.to_str().unwrap()]);
        ff(&["-f", "lavfi", "-i", "color=c=0x00c000:s=400x400", "-frames:v", "1", pic.to_str().unwrap()]);
        ff(&["-f", "lavfi", "-i", "sine=frequency=880:duration=8", song.to_str().unwrap()]);

        let o = crate::launcher::Options { bin: std::env::var("STREAMHIVE_BIN").expect("STREAMHIVE_BIN").into(), data: dir.join("data"), recordings: dir.join("rec"), livekit: None , lan: false };
        let backend = crate::launcher::start(o).await.expect("arranque");
        let c = Client::new(&backend.base).unwrap();
        c.desktop_enter(&backend.token).await.unwrap();
        let clip_asset = c.upload_asset(&clip, "video/mp4").await.expect("subir vídeo");
        let pic_asset = c.upload_asset(&pic, "image/png").await.expect("subir imagen");
        let song_asset = c.upload_asset(&song, "audio/wav").await.expect("subir audio");
        let mut slate = c.studio().await.unwrap().slates.pause;
        slate.style = SlateStyle::Liso;
        slate.background = "#0000ff".into();
        slate.title = "Pausa".into();
        slate.music_asset = Some(song_asset.id.clone());
        slate.music_volume = 1.0;
        c.update_slate(SlateKind::Pause, &slate).await.expect("configurar pausa");

        let (frames, bus, status) = (Shared::default(), Arc::new(Bus::default()), Arc::new(std::sync::Mutex::new(None)));
        let _sup = crate::net::spawn_background(supervise(c.clone(), frames, bus, status.clone()));
        c.start_recording().await.expect("grabar");
        // El backend deja en pausa al cambiar de archivo: primero se elige y luego, si toca, se reproduce.
        let set = |asset: String, playing: bool| {
            let c = c.clone();
            async move {
                let st = c.studio().await.unwrap();
                let mut p = st.program.clone();
                p.layout = Layout::Screen;
                p.content_mode = ContentMode::Full;
                p.media_asset = Some(asset);
                p.screen = None;
                p.playback = streamhive_core::model::Playback { playing: false, position: 0.0, started_at_ms: None, volume: 1.0, looped: true };
                let p = c.set_program(OutputFormat::Landscape, &p).await.expect("programa");
                if playing {
                    let mut q = p.clone();
                    q.playback.playing = true;
                    c.set_program(OutputFormat::Landscape, &q).await.expect("reproducir");
                }
            }
        };
        tokio::time::sleep(Duration::from_secs(4)).await; // el compositor arranca y confirma
        set(clip_asset.id.clone(), true).await;
        tokio::time::sleep(Duration::from_secs(8)).await; // fase A: vídeo (con su audio de 440 Hz)
        set(pic_asset.id.clone(), false).await;
        tokio::time::sleep(Duration::from_secs(4)).await; // fase B: imagen
        c.show_slate(SlateKind::Pause).await.expect("mostrar pausa");
        tokio::time::sleep(Duration::from_secs(5)).await; // fase C: pausa con música
        c.hide_slate().await.unwrap();
        assert!(status.lock().unwrap().is_none(), "el compositor no falló durante la grabación: {:?}", status.lock().unwrap());
        c.stop_recording().await.expect("parar");
        tokio::time::sleep(Duration::from_secs(3)).await;

        let file = walk(&dir.join("rec")).into_iter().find(|p| p.extension().is_some_and(|e| e == "mp4")).expect("hay un MP4");
        let probe = Cmd::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type:format=duration", "-of", "default=nw=1"]).arg(&file).output().unwrap();
        let text = String::from_utf8_lossy(&probe.stdout).to_string();
        let duration: f64 = text.lines().find_map(|l| l.strip_prefix("duration=")).unwrap().parse().unwrap();
        assert!(text.contains("codec_type=video") && text.contains("codec_type=audio"), "{text}");
        eprintln!("duración {duration:.1}s");
        // Color en un punto (x, y) en el segundo t, en RGB.
        let colour = |t: f64, x: u32, y: u32| -> [i32; 3] {
            let o = Cmd::new("ffmpeg").args(["-v", "error", "-ss", &format!("{t:.2}"), "-i"]).arg(&file).args(["-frames:v", "1", "-vf", &format!("crop=8:8:{x}:{y},scale=1:1"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
            [o.stdout[0] as i32, o.stdout[1] as i32, o.stdout[2] as i32]
        };
        let near = |a: [i32; 3], b: [i32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 40);
        // Volumen máximo (dB) del tramo [from, from+len].
        let peak = |from: f64, len: f64| -> f64 {
            let o = Cmd::new("ffmpeg").args(["-ss", &format!("{from:.2}"), "-t", &format!("{len:.2}"), "-i"]).arg(&file).args(["-vn", "-af", "volumedetect", "-f", "null", "-"]).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            err.lines().find_map(|l| l.split("max_volume: ").nth(1)).and_then(|v| v.split(' ').next()).and_then(|v| v.parse().ok()).unwrap_or(-91.0)
        };
        // La grabación acaba al terminar la fase C (5 s); antes, B (4 s) y A (8 s). Se mira el centro de cada fase.
        let (a, b, cc) = (duration - 5.0 - 4.0 - 4.0, duration - 5.0 - 2.0, duration - 2.5);
        let (red, green, blue) = (colour(a, 960, 540), colour(b, 960, 540), colour(cc, 100, 100));
        eprintln!("picos por segundo: {:?}", (0..duration as u32).map(|t| peak(t as f64, 1.0) as i32).collect::<Vec<_>>());
        eprintln!("vídeo {red:?} imagen {green:?} pausa {blue:?} | audio vídeo {} dB, imagen {} dB, pausa {} dB", peak(a - 1.0, 2.0), peak(b - 0.5, 1.0), peak(cc - 0.5, 1.5));
        assert!(near(red, [255, 0, 0]), "fase A: vídeo rojo, fue {red:?}");
        assert!(near(green, [0, 192, 0]), "fase B: imagen verde, fue {green:?}");
        assert!(near(blue, [0, 0, 255]), "fase C: pantalla azul, fue {blue:?}");
        assert!(peak(a - 1.0, 2.0) > -35.0, "suena el audio del vídeo");
        assert!(peak(cc - 0.5, 1.5) > -35.0, "suena la música de la pausa");
        assert!(peak(b - 0.5, 1.0) < -50.0, "con la imagen fija no suena nada");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Directo real a dos servidores RTMP locales (horizontal y vertical a la vez) con una pantalla de pausa azul:
    /// cada receptor debe recibir su resolución (1920×1080 y 1080×1920) con la pantalla y con audio.
    /// `STREAMHIVE_BIN=$PWD/target/debug/streamhive cargo test -p streamhive-studio e2e_live -- --ignored --nocapture`
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "necesita STREAMHIVE_BIN, ffmpeg y ~40 s"]
    async fn e2e_live_rtmp_landscape_and_portrait_at_once() {
        use std::process::{Command as Cmd, Stdio};
        use streamhive_core::model::{OutputFormat, SlateKind};
        let dir = std::env::temp_dir().join(format!("sh-e2e-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Receptores: ffmpeg escucha RTMP y guarda lo que llega.
        let receive = |port: u16, out: &std::path::Path| {
            Cmd::new("ffmpeg").args(["-y", "-loglevel", "error", "-listen", "1", "-i", &format!("rtmp://127.0.0.1:{port}/live/clave"), "-c", "copy", "-t", "14"]).arg(out).stdin(Stdio::null()).spawn().expect("ffmpeg receptor")
        };
        let (land_out, port_out) = (dir.join("land.mkv"), dir.join("port.mkv"));
        let mut rx = [receive(19351, &land_out), receive(19352, &port_out)];
        tokio::time::sleep(Duration::from_secs(1)).await;

        let o = crate::launcher::Options { bin: std::env::var("STREAMHIVE_BIN").expect("STREAMHIVE_BIN").into(), data: dir.join("data"), recordings: dir.join("rec"), livekit: None , lan: false };
        let backend = crate::launcher::start(o).await.expect("arranque");
        let c = Client::new(&backend.base).unwrap();
        c.desktop_enter(&backend.token).await.unwrap();
        for (format, port) in [(OutputFormat::Landscape, 19351), (OutputFormat::Portrait, 19352)] {
            c.add_destination(&streamhive_client::NewDestination { platform: "custom".into(), key: "clave".into(), format, name: Some("local".into()), url: Some(format!("rtmp://127.0.0.1:{port}/live")) }).await.expect("destino");
        }
        let mut slate = c.studio().await.unwrap().slates.pause;
        slate.style = SlateStyle::Liso;
        slate.background = "#0000ff".into();
        slate.title = "Pausa".into();
        slate.music_asset = None;
        c.update_slate(SlateKind::Pause, &slate).await.unwrap();

        let (frames, bus, status) = (Shared::default(), Arc::new(Bus::default()), Arc::new(std::sync::Mutex::new(None)));
        let _sup = crate::net::spawn_background(supervise(c.clone(), frames, bus, status.clone()));
        c.start_broadcast(false).await.expect("iniciar directo");
        tokio::time::sleep(Duration::from_secs(5)).await;
        c.show_slate(SlateKind::Pause).await.unwrap(); // al iniciar el directo el backend limpia la pantalla: se muestra después
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert!(status.lock().unwrap().is_none(), "el compositor no falló: {:?}", status.lock().unwrap());
        c.stop_broadcast(true).await.ok();
        tokio::time::sleep(Duration::from_secs(3)).await;
        for r in rx.iter_mut() {
            let _ = r.kill();
            let _ = r.wait();
        }
        for (file, w, h) in [(&land_out, 1920, 1080), (&port_out, 1080, 1920)] {
            let probe = Cmd::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(file).output().unwrap();
            let size = String::from_utf8_lossy(&probe.stdout).trim().to_string();
            assert_eq!(size, format!("{w},{h}"), "resolución recibida en {file:?}");
            let o = Cmd::new("ffmpeg").args(["-v", "error", "-sseof", "-2", "-i"]).arg(file).args(["-frames:v", "1", "-vf", "crop=8:8:20:20,scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
            assert!(o.stdout.len() == 3 && o.stdout[2] > 200 && o.stdout[0] < 40, "pantalla azul en {file:?}: {:?}", o.stdout);
            let audio = Cmd::new("ffprobe").args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_name", "-of", "csv=p=0"]).arg(file).output().unwrap();
            assert!(!audio.stdout.is_empty(), "hay pista de audio en {file:?}");
            eprintln!("{file:?}: {size} OK");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
        }
        out
    }
}
