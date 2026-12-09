//! Fondos generados de las pantallas (Colmena, Aurora, Líneas), portados de `frontend/src/slate-art.ts`.
//! Se calcula pixel a pixel con las mismas fórmulas del canvas y se guarda en caché: se pinta una vez
//! por combinación de estilo, colores y tamaño, no en cada cuadro.
use crate::live::Frame;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use streamhive_core::color::{hex_to_rgb, mix, shift_hue};
use streamhive_core::model::SlateStyle;

type F3 = [f32; 3];

fn f3(c: [i32; 3]) -> F3 {
    [c[0] as f32, c[1] as f32, c[2] as f32]
}

/// `over`: mezcla `c` con opacidad `a` sobre `px`.
fn over(px: &mut F3, c: F3, a: f32) {
    let a = a.clamp(0.0, 1.0);
    for k in 0..3 {
        px[k] = px[k] * (1.0 - a) + c[k] * a;
    }
}

/// Degradado radial de 3 paradas (alfa en 0, 0.45 y 1) como el `glow` del original.
fn glow_alpha(d: f32, r: f32, alpha: f32) -> f32 {
    let t = d / r;
    if t >= 1.0 {
        0.0
    } else if t <= 0.45 {
        alpha * (1.0 - t / 0.45 * 0.65)
    } else {
        alpha * 0.35 * (1.0 - (t - 0.45) / 0.55)
    }
}

/// Máscara de `pattern`: 1 en el foco, 0.45 al 55 % del alcance y 0 en el borde.
fn mask(d: f32, reach: f32) -> f32 {
    let t = d / reach;
    if t >= 1.0 {
        0.0
    } else if t <= 0.55 {
        1.0 - t / 0.55 * 0.55
    } else {
        0.45 * (1.0 - (t - 0.55) / 0.45)
    }
}

fn dist(x: f32, y: f32, c: (f32, f32)) -> f32 {
    ((x - c.0).powi(2) + (y - c.1).powi(2)).sqrt()
}

/// Cobertura (0–1) de un trazo de grosor `lw` a distancia `d` de su eje, con borde suavizado.
fn stroke(d: f32, lw: f32) -> f32 {
    (lw / 2.0 + 0.5 - d).clamp(0.0, 1.0)
}

/// Distancia de `(px, py)` al contorno de un hexágono de vértice arriba (radio `r`) centrado en `(cx, cy)`.
fn hex_edge_dist(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let (dx, dy) = (px - cx, py - cy);
    let apothem = r * 0.866_025_4;
    let m = [0.0f32, 60f32.to_radians(), 120f32.to_radians()].into_iter().map(|a| (dx * a.cos() + dy * a.sin()).abs()).fold(0.0, f32::max);
    m - apothem // negativo dentro
}

pub fn render(style: SlateStyle, background: &str, accent: &str, w: u32, h: u32) -> Frame {
    let (wf, hf) = (w as f32, h as f32);
    let base = hex_to_rgb(background);
    let acc = hex_to_rgb(accent);
    let (big, unit) = (wf.max(hf), wf.min(hf));
    let portrait = h > w;
    let mut data = vec![0u8; (w * h * 4) as usize];
    let c_base = f3(base);
    let (light, dark) = (f3(mix(base, [255, 255, 255], 0.07)), f3(mix(base, [0, 0, 0], 0.35)));
    let (c_acc, c_acc_light) = (f3(acc), f3(mix(acc, [255, 255, 255], 0.15)));
    let c_line = f3(mix(acc, [255, 255, 255], 0.2));
    let (second, third) = (f3(shift_hue(acc, 55.0)), f3(shift_hue(acc, -40.0)));

    // Colmena.
    let focus_h = if portrait { (wf * 0.85, hf * 0.08) } else { (wf * 0.9, hf * 0.12) };
    let hr = unit * 0.06;
    let (hdx, hdy) = (3f32.sqrt() * hr, 1.5 * hr);
    let hex_lw = (unit * 0.0022).max(1.0);
    let (start_col, start_row) = ((focus_h.0 / hdx).floor() as i32, (focus_h.1 / hdy).round() as i32);
    let filled: Vec<(f32, f32)> = [(-2, 1), (-3, 2), (-1, 2), (-2, 3), (-4, 1), (-5, 4)]
        .into_iter()
        .map(|(col, row)| {
            let rr = start_row + row;
            (((start_col + col) as f32) * hdx + if rr.rem_euclid(2) == 1 { hdx / 2.0 } else { 0.0 }, rr as f32 * hdy)
        })
        .collect();
    // Líneas.
    let focus_l = (wf * 0.92, hf * 0.9);
    let gap = unit * 0.028;
    let line_lw = (unit * 0.0018).max(1.0);
    let norm = (1.0f32 + 0.64).sqrt();

    for y in 0..h {
        for x in 0..w {
            let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut px = c_base;
            if style != SlateStyle::Liso {
                // Profundidad: centro algo más claro, bordes más oscuros.
                let t = (dist(xf, yf, (wf / 2.0, hf * 0.45)) / (big * 0.75)).min(1.0);
                px = [0, 1, 2].map(|k| light[k] + (dark[k] - light[k]) * t);
                match style {
                    SlateStyle::Colmena => {
                        over(&mut px, c_acc, glow_alpha(dist(xf, yf, focus_h), big * 0.55, 0.22));
                        over(&mut px, c_acc, glow_alpha(dist(xf, yf, (wf * 0.05, hf * 0.98)), big * 0.4, 0.08));
                        let m = mask(dist(xf, yf, focus_h), big * 0.75);
                        if m > 0.0 {
                            // Celda más cercana de la retícula (dos filas candidatas por la compensación).
                            let row0 = (yf / hdy).round() as i32;
                            let mut best = f32::MAX;
                            for row in row0 - 1..=row0 + 1 {
                                let off = if row.rem_euclid(2) == 1 { hdx / 2.0 } else { 0.0 };
                                let col = ((xf - off) / hdx).round();
                                let (cx, cy) = (col * hdx + off, row as f32 * hdy);
                                best = best.min(hex_edge_dist(xf, yf, cx, cy, hr * 0.92).abs());
                            }
                            over(&mut px, c_acc_light, stroke(best, hex_lw) * 0.55 * m);
                        }
                        let m2 = mask(dist(xf, yf, focus_h), big * 0.42);
                        if m2 > 0.0 {
                            for &(cx, cy) in &filled {
                                if hex_edge_dist(xf, yf, cx, cy, hr * 0.86) < 0.0 {
                                    over(&mut px, c_acc, 0.16 * m2);
                                }
                            }
                        }
                    }
                    SlateStyle::Aurora => {
                        over(&mut px, c_acc, glow_alpha(dist(xf, yf, (wf * 0.18, hf * 0.2)), big * 0.62, 0.34));
                        over(&mut px, second, glow_alpha(dist(xf, yf, (wf * 0.88, hf * 0.78)), big * 0.58, 0.28));
                        over(&mut px, third, glow_alpha(dist(xf, yf, (wf * 0.6, if portrait { hf * 0.45 } else { hf * 0.05 })), big * 0.4, 0.14));
                    }
                    SlateStyle::Lineas => {
                        over(&mut px, c_acc, glow_alpha(dist(xf, yf, focus_l), big * 0.6, 0.18));
                        let m = mask(dist(xf, yf, focus_l), big * 0.95);
                        if m > 0.0 {
                            let x0 = xf - 0.8 * (hf - yf);
                            let r = (x0 + hf).rem_euclid(gap);
                            over(&mut px, c_line, stroke(r.min(gap - r) / norm, line_lw) * 0.42 * m);
                        }
                        if yf > hf - unit * 0.012 {
                            over(&mut px, c_acc, 0.9);
                        }
                    }
                    _ => {}
                }
                // Viñeta: el texto del centro siempre se lee.
                let (r0, r1) = (unit * 0.3, big * 0.78);
                let t = ((dist(xf, yf, (wf / 2.0, hf / 2.0)) - r0) / (r1 - r0)).clamp(0.0, 1.0);
                over(&mut px, [0.0; 3], 0.38 * t);
            }
            let i = ((y * w + x) * 4) as usize;
            data[i] = px[2].round().clamp(0.0, 255.0) as u8;
            data[i + 1] = px[1].round().clamp(0.0, 255.0) as u8;
            data[i + 2] = px[0].round().clamp(0.0, 255.0) as u8;
            data[i + 3] = 255;
        }
    }
    Frame { width: w, height: h, bgra: data }
}

thread_local! {
    static CACHE: RefCell<HashMap<(String, String, String, u32, u32), Arc<Frame>>> = RefCell::default();
}

/// Fondo generado con caché (por hilo). `Liso` no necesita imagen: el color ya es el fondo.
pub fn cached(style: SlateStyle, background: &str, accent: &str, w: u32, h: u32) -> Option<Arc<Frame>> {
    if style == SlateStyle::Liso {
        return None;
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 12 {
            c.clear();
        }
        Some(c.entry((format!("{style:?}"), background.into(), accent.into(), w, h)).or_insert_with(|| Arc::new(render(style, background, accent, w, h))).clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * f.width + x) * 4) as usize;
        [f.bgra[i + 2], f.bgra[i + 1], f.bgra[i]]
    }
    fn diff(a: &Frame, b: &Frame) -> usize {
        a.bgra.chunks(4).zip(b.bgra.chunks(4)).filter(|(p, q)| p != q).count()
    }

    #[test]
    fn plain_is_a_flat_colour_and_other_styles_are_not() {
        let flat = render(SlateStyle::Liso, "#204060", "#c05621", 160, 90);
        assert!(flat.bgra.chunks(4).all(|p| p == [0x60, 0x40, 0x20, 255]));
        for s in [SlateStyle::Colmena, SlateStyle::Aurora, SlateStyle::Lineas] {
            let f = render(s, "#204060", "#c05621", 160, 90);
            assert!(diff(&f, &flat) > 160 * 90 / 2, "{s:?} cambia casi toda la imagen");
        }
    }

    #[test]
    fn styles_differ_from_each_other_and_follow_the_accent() {
        let a = render(SlateStyle::Colmena, "#204060", "#c05621", 160, 90);
        let b = render(SlateStyle::Aurora, "#204060", "#c05621", 160, 90);
        let c = render(SlateStyle::Colmena, "#204060", "#21c056", 160, 90);
        assert!(diff(&a, &b) > 1000);
        assert!(diff(&a, &c) > 1000, "el acento tiñe el diseño");
    }

    #[test]
    fn the_centre_stays_readable_and_the_edges_are_darker() {
        let f = render(SlateStyle::Aurora, "#204060", "#c05621", 320, 180);
        let lum = |p: [u8; 3]| p[0] as u32 + p[1] as u32 + p[2] as u32;
        assert!(lum(px(&f, 0, 179)) < lum(px(&f, 160, 80)) + 200);
        let corner = px(&f, 160, 175);
        assert!(lum(corner) < 3 * 0x80, "la viñeta oscurece abajo");
    }

    #[test]
    fn lines_draw_the_accent_bar_at_the_bottom() {
        let f = render(SlateStyle::Lineas, "#204060", "#c05621", 320, 180);
        let [r, g, b] = px(&f, 160, 179);
        assert!(r > g && r > b, "barra de acento naranja: {r},{g},{b}");
    }

    #[test]
    fn the_cache_returns_the_same_image_and_none_for_plain() {
        let a = cached(SlateStyle::Aurora, "#204060", "#c05621", 64, 36).unwrap();
        let b = cached(SlateStyle::Aurora, "#204060", "#c05621", 64, 36).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(cached(SlateStyle::Liso, "#204060", "#c05621", 64, 36).is_none());
    }
}
