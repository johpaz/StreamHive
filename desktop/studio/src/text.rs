//! Texto en el lienzo del compositor: Liberation Sans (SIL OFL 1.1, ver `assets/fonts/LICENSE`)
//! embebida en el binario, para que el programa se vea igual en cualquier equipo. Sin
//! sustitución de fuentes ni formas complejas: alcanza para nombres, títulos y temporizadores.
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};

static REGULAR: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Bold.ttf");

fn font(bold: bool) -> FontRef<'static> {
    // Las fuentes son estáticas y válidas (se prueba): no falla.
    FontRef::try_from_slice(if bold { BOLD } else { REGULAR }).expect("fuente embebida")
}

/// Ancho en píxeles de `text` a `size` px.
pub fn measure(text: &str, size: f32, bold: bool) -> f32 {
    let f = font(bold);
    let scaled = f.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}

/// Acorta `text` con «…» hasta que quepa en `max_width`.
pub fn ellipsize(text: &str, size: f32, bold: bool, max_width: f32) -> String {
    if measure(text, size, bold) <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for n in (0..chars.len()).rev() {
        let candidate: String = chars[..n].iter().collect::<String>() + "…";
        if measure(&candidate, size, bold) <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

/// Dibuja `text` con la esquina superior izquierda de su línea en `(x, y)` sobre un búfer BGRA
/// de `width`×`height` píxeles. `alpha` (0–1) multiplica la opacidad del texto.
#[allow(clippy::too_many_arguments)]
pub fn draw(buf: &mut [u8], width: u32, height: u32, text: &str, x: f32, y: f32, size: f32, bold: bool, rgb: (u8, u8, u8), alpha: f32) {
    let f = font(bold);
    let scaled = f.as_scaled(PxScale::from(size));
    let baseline = y + scaled.ascent();
    let mut cursor = x;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            cursor += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(size), ab_glyph::point(cursor, baseline));
        if let Some(outlined) = f.outline_glyph(glyph) {
            let b = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                    return;
                }
                let a = (coverage * alpha).clamp(0.0, 1.0);
                let i = ((py as u32 * width + px as u32) * 4) as usize;
                for (k, v) in [rgb.2, rgb.1, rgb.0].into_iter().enumerate() {
                    buf[i + k] = (buf[i + k] as f32 * (1.0 - a) + v as f32 * a).round() as u8;
                }
            });
        }
        cursor += scaled.h_advance(id);
        prev = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_fonts_load() {
        assert!(measure("Hola", 20.0, false) > 0.0);
        assert!(measure("Hola", 20.0, true) > measure("Hola", 20.0, false), "la negrita es más ancha");
    }

    #[test]
    fn width_grows_with_size_and_length() {
        assert!(measure("Hola", 40.0, false) > measure("Hola", 20.0, false) * 1.9);
        assert!(measure("Hola mundo", 20.0, false) > measure("Hola", 20.0, false));
    }

    #[test]
    fn ellipsize_fits_or_leaves_text_alone() {
        assert_eq!(ellipsize("Hola", 20.0, false, 1000.0), "Hola");
        let cut = ellipsize("Un nombre bastante largo para caber", 20.0, false, 100.0);
        assert!(cut.ends_with('…') && measure(&cut, 20.0, false) <= 100.0, "{cut}");
    }

    #[test]
    fn accents_and_enye_render_visible_ink() {
        // Si faltara el glifo saldría «tofu» vacío; aquí comprobamos que hay tinta en cada carácter español.
        for c in ["á", "é", "í", "ó", "ú", "ñ", "¿", "¡", "Ñ"] {
            let (w, h) = (60u32, 60u32);
            let mut buf = vec![0u8; (w * h * 4) as usize];
            draw(&mut buf, w, h, c, 5.0, 5.0, 40.0, false, (255, 255, 255), 1.0);
            assert!(buf.iter().any(|b| *b != 0), "{c} no dibuja nada");
        }
    }

    #[test]
    fn drawing_blends_with_the_background_and_clips_at_the_edges() {
        let (w, h) = (40u32, 30u32);
        let mut buf = [10u8, 20, 30, 255].repeat((w * h) as usize);
        draw(&mut buf, w, h, "W", -10.0, -5.0, 60.0, true, (255, 0, 0), 1.0); // medio fuera del búfer
        assert!(buf.chunks(4).any(|p| p[2] > 200 && p[0] < 60), "hay tinta roja (BGRA)");
        assert_eq!(&buf[((h * w - 1) * 4) as usize..][..4], &[10, 20, 30, 255], "lejos del texto no cambia nada");
    }
}
