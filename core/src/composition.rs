//! Composición del programa: dónde va cada cámara, quién se ve y cómo avanza un clip.
//! Port de `frontend/src/composition.ts` (y `allowedTrack` de `media.ts`).
use streamhive_model::{ContentMode, Layout, OutputFormat, Playback, Program};

/// Rectángulo en porcentaje del lienzo de salida (0–100).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Centra una fila de `in_row` cuadros de ancho `width` con separación `gap`.
fn row_left(in_row: usize, width: f64, gap: f64) -> f64 {
    (100.0 - in_row as f64 * width - (in_row as f64 - 1.0) * gap) / 2.0
}

/// Cuadrícula de cámaras: 16:9 en horizontal (los cuadros son cuadrados en porcentaje porque el
/// lienzo es 16:9 y se reparte a partes iguales), en columnas en vertical.
pub fn camera_positions(count: usize, format: OutputFormat) -> Vec<Rect> {
    if count == 0 {
        return vec![];
    }
    let (gap, pad) = (2.0, 3.0);
    if format == OutputFormat::Portrait {
        let columns = if count <= 3 { 1 } else { 2 };
        let rows = count.div_ceil(columns);
        let width = (100.0 - pad * 2.0 - (columns as f64 - 1.0) * gap) / columns as f64;
        let height = (100.0 - pad * 2.0 - (rows as f64 - 1.0) * gap) / rows as f64;
        return (0..count)
            .map(|i| {
                let in_row = columns.min(count - (i / columns) * columns);
                Rect {
                    left: row_left(in_row, width, gap) + (i % columns) as f64 * (width + gap),
                    top: pad + (i / columns) as f64 * (height + gap),
                    width,
                    height,
                }
            })
            .collect();
    }
    let columns = if count == 1 { 1 } else if count <= 4 { 2 } else { 3 };
    let rows = count.div_ceil(columns);
    let width = (100.0 - pad * 2.0 - gap * (columns as f64 - 1.0)) / columns as f64;
    let height = width;
    let top = (100.0 - rows as f64 * height - (rows as f64 - 1.0) * gap) / 2.0;
    (0..count)
        .map(|i| {
            let row = i / columns;
            let in_row = columns.min(count - row * columns);
            Rect {
                left: row_left(in_row, width, gap) + (i % columns) as f64 * (width + gap),
                top: top + row as f64 * (height + gap),
                width,
                height,
            }
        })
        .collect()
}

/// El original usa la veracidad de JavaScript (`program.spotlight && ...`): la cadena vacía cuenta
/// como "no hay valor". Se replica para que el comportamiento sea idéntico con datos raros.
fn present(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty())
}

/// Quién lleva la vista con protagonista: la cámara destacada (si está en la lista) o la primera.
pub fn lead_identity(program: &Program) -> Option<&str> {
    match present(&program.spotlight) {
        Some(s) if program.identities.iter().any(|i| i == s) => Some(s),
        _ => program.identities.first().map(String::as_str),
    }
}

/// Cámaras que se ven según la composición. El resto de la lista se oye, pero no se ve.
pub fn visible_identities(program: &Program) -> Vec<String> {
    let lead = lead_identity(program);
    match program.layout {
        // En "spotlight" basta con que haya cámara destacada, aunque no esté en la lista (igual que el original).
        Layout::Spotlight => present(&program.spotlight).map(str::to_owned).into_iter().collect(),
        Layout::Featured => match lead {
            Some(lead) => std::iter::once(lead.to_owned())
                .chain(program.identities.iter().filter(|id| id.as_str() != lead).cloned())
                .collect(),
            None => vec![],
        },
        Layout::Screen => match program.content_mode {
            ContentMode::Full => vec![],
            ContentMode::Pip => lead.map(|l| vec![l.to_owned()]).unwrap_or_default(),
            ContentMode::Side => program.identities.clone(),
        },
        Layout::Grid => program.identities.clone(),
    }
}

/// Una cámara grande y el resto en una tira, sin bandas: conserva 16:9 en horizontal.
pub fn featured_positions(count: usize, format: OutputFormat) -> Vec<Rect> {
    if count == 0 {
        return vec![];
    }
    let (pad, gap, others) = (3.0, 2.0, count - 1);
    if others == 0 {
        return vec![Rect { left: pad, top: pad, width: 94.0, height: 94.0 }];
    }
    if format == OutputFormat::Portrait {
        let lead_height = 60.0;
        let columns = if others <= 2 { others } else if others <= 4 { 2 } else { 3 };
        let rows = others.div_ceil(columns);
        let top = pad + lead_height + gap;
        let height = (100.0 - pad - top - (rows as f64 - 1.0) * gap) / rows as f64;
        let width = (94.0 - (columns as f64 - 1.0) * gap) / columns as f64;
        let mut rects = vec![Rect { left: pad, top: pad, width: 94.0, height: lead_height }];
        rects.extend((0..others).map(|i| {
            let row = i / columns;
            let in_row = columns.min(others - row * columns);
            Rect {
                left: row_left(in_row, width, gap) + (i % columns) as f64 * (width + gap),
                top: top + row as f64 * (height + gap),
                width,
                height,
            }
        }));
        return rects;
    }
    let side = if others == 5 { 17.0 } else { 20.0 };
    let lead = 100.0 - pad * 2.0 - gap - side;
    let start = (100.0 - others as f64 * side - (others as f64 - 1.0) * gap) / 2.0;
    let mut rects = vec![Rect { left: pad, top: (100.0 - lead) / 2.0, width: lead, height: lead }];
    rects.extend((0..others).map(|i| Rect {
        left: 100.0 - pad - side,
        top: start + i as f64 * (side + gap),
        width: side,
        height: side,
    }));
    rects
}

/// Segundos transcurridos desde el inicio del clip según el reloj del servidor (`now_ms` ya
/// compensado con `server_time_ms`). Pausado, la posición queda fija. Con `looped` da la vuelta;
/// si no, se detiene 30 ms antes del final para no mostrar un cuadro en negro.
pub fn playback_time(playback: &Playback, now_ms: f64, duration: f64) -> f64 {
    let elapsed = match playback.started_at_ms {
        Some(started) if playback.playing => ((now_ms - started as f64) / 1000.0).max(0.0),
        _ => 0.0,
    };
    let time = playback.position + elapsed;
    if playback.looped && duration.is_finite() && duration > 0.0 {
        time % duration
    } else {
        time.min(if duration.is_finite() { (duration - 0.03).max(0.0) } else { time })
    }
}

/// Un clip termina en lugar de reiniciarse, salvo que la repetición esté activa.
pub fn playback_finished(playback: &Playback, now_ms: f64, duration: f64) -> bool {
    if playback.looped || !duration.is_finite() || duration <= 0.0 {
        return false;
    }
    let elapsed = match playback.started_at_ms {
        Some(started) if playback.playing => ((now_ms - started as f64) / 1000.0).max(0.0),
        _ => 0.0,
    };
    playback.position + elapsed >= duration - 0.03
}

/// Equivalente a `encodeURIComponent`: deja sin escapar `A-Z a-z 0-9 - _ . ! ~ * ' ( )`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Ruta de un archivo de la biblioteca. Solo el compositor lleva el token con alcance limitado.
pub fn asset_url(id: &str, render_token: Option<&str>) -> String {
    match render_token.filter(|t| !t.is_empty()) {
        Some(t) => format!("/api/v1/assets/{}?render_token={}", encode_uri_component(id), encode_uri_component(t)),
        None => format!("/api/v1/assets/{}", encode_uri_component(id)),
    }
}

/// Dimensiones que hay que pedir al SFU para un cuadro: su tamaño real en píxeles del lienzo de
/// salida. Se entrega la capa más pequeña que las cubre, así no se decodifica más de lo que se ve.
pub fn layer_dimensions(width: f64, height: f64) -> (u32, u32) {
    (width.ceil().max(1.0) as u32, height.ceil().max(1.0) as u32)
}

/// Origen de una pista multimedia de un participante.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSource {
    Camera,
    Microphone,
    ScreenShare,
    ScreenShareAudio,
    /// Cualquier otra fuente: nunca se permite.
    Other,
}
impl TrackSource {
    /// Nombres que usa LiveKit y el frontend (`"camera"`, `"microphone"`, `"screen_share"`, …).
    pub fn parse(s: &str) -> Self {
        match s {
            "camera" => Self::Camera,
            "microphone" => Self::Microphone,
            "screen_share" => Self::ScreenShare,
            "screen_share_audio" => Self::ScreenShareAudio,
            _ => Self::Other,
        }
    }
}

/// ¿Puede esta pista formar parte de la salida? Es la regla que separa lo que se ve y se oye al
/// aire de lo que solo está en la sala.
pub fn allowed_track(program: &Program, identity: &str, source: TrackSource) -> bool {
    let listed = |id: &str| program.identities.iter().any(|i| i == id);
    match source {
        TrackSource::Microphone => program.microphones_enabled && listed(identity),
        TrackSource::ScreenShareAudio => {
            program.layout == Layout::Screen
                && present(&program.media_asset).is_none()
                && program.screen_audio
                && program.screen.as_deref() == Some(identity)
        }
        TrackSource::ScreenShare => {
            program.layout == Layout::Screen
                && present(&program.media_asset).is_none()
                && program.screen.as_deref() == Some(identity)
        }
        TrackSource::Camera => {
            if program.layout == Layout::Screen && program.content_mode == ContentMode::Full {
                return false;
            }
            if program.layout == Layout::Screen && program.content_mode == ContentMode::Pip {
                return lead_identity(program) == Some(identity);
            }
            if program.layout == Layout::Spotlight {
                return program.spotlight.as_deref() == Some(identity) && listed(identity);
            }
            listed(identity)
        }
        TrackSource::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use OutputFormat::{Landscape, Portrait};

    fn inside(r: &Rect) -> bool {
        r.left >= 0.0 && r.top >= 0.0 && r.left + r.width <= 100.01 && r.top + r.height <= 100.01
    }
    fn overlap(a: &Rect, b: &Rect) -> bool {
        a.left < b.left + b.width - 0.01
            && b.left < a.left + a.width - 0.01
            && a.top < b.top + b.height - 0.01
            && b.top < a.top + a.height - 0.01
    }
    fn program(f: impl FnOnce(&mut Program)) -> Program {
        let mut p = Program::default();
        f(&mut p);
        p
    }
    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn preserves_16_9_cameras_inside_a_16_9_program_for_1_to_6_people() {
        for n in 1..=6 {
            let tiles = camera_positions(n, Landscape);
            assert_eq!(tiles.len(), n);
            for t in &tiles {
                assert!((t.width / t.height - 1.0).abs() < 1e-9);
                assert!(t.left >= 0.0 && t.top >= 0.0);
                assert!(t.left + t.width <= 100.0 && t.top + t.height <= 100.0);
            }
        }
    }

    #[test]
    fn keeps_1_to_6_portrait_cameras_inside_the_canvas_without_overlap() {
        for count in 1..=6 {
            let tiles = camera_positions(count, Portrait);
            assert_eq!(tiles.len(), count);
            for (i, a) in tiles.iter().enumerate() {
                assert!(a.left >= 0.0 && a.top >= 0.0);
                assert!(a.left + a.width <= 100.0 && a.top + a.height <= 100.0);
                for b in &tiles[i + 1..] {
                    assert!(
                        a.left + a.width <= b.left || b.left + b.width <= a.left || a.top + a.height <= b.top || b.top + b.height <= a.top,
                        "{a:?} se solapa con {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_cameras_means_no_rectangles() {
        assert!(camera_positions(0, Landscape).is_empty());
        assert!(camera_positions(0, Portrait).is_empty());
        assert!(featured_positions(0, Landscape).is_empty());
    }

    #[test]
    fn full_content_hides_cameras_while_keeping_selected_microphones_explicit() {
        let p = program(|p| {
            p.layout = Layout::Screen;
            p.content_mode = ContentMode::Full;
            p.identities = names(&["host"]);
            p.media_asset = Some("image".into());
        });
        assert!(!allowed_track(&p, "host", TrackSource::Camera));
        assert!(allowed_track(&p, "host", TrackSource::Microphone));
        let muted = Program { microphones_enabled: false, ..p.clone() };
        assert!(!allowed_track(&muted, "host", TrackSource::Microphone));
        assert!(!allowed_track(&p, "other", TrackSource::Microphone));
    }

    #[test]
    fn uploaded_media_never_enables_a_leftover_shared_screen_audio_track() {
        let p = program(|p| {
            p.layout = Layout::Screen;
            p.screen = Some("host".into());
            p.screen_audio = true;
            p.media_asset = Some("image".into());
        });
        assert!(!allowed_track(&p, "host", TrackSource::ScreenShareAudio));
        assert!(!allowed_track(&p, "host", TrackSource::ScreenShare));
        // Sin archivo subido, la misma pantalla sí se permite.
        let live = Program { media_asset: None, ..p };
        assert!(allowed_track(&live, "host", TrackSource::ScreenShareAudio));
        assert!(allowed_track(&live, "host", TrackSource::ScreenShare));
        assert!(!allowed_track(&live, "otro", TrackSource::ScreenShare));
    }

    #[test]
    fn camera_rules_follow_the_layout() {
        let base = program(|p| {
            p.identities = names(&["a", "b"]);
            p.spotlight = Some("b".into());
        });
        assert!(allowed_track(&base, "a", TrackSource::Camera));
        let spot = Program { layout: Layout::Spotlight, ..base.clone() };
        assert!(allowed_track(&spot, "b", TrackSource::Camera));
        assert!(!allowed_track(&spot, "a", TrackSource::Camera));
        let pip = Program { layout: Layout::Screen, content_mode: ContentMode::Pip, ..base.clone() };
        assert!(allowed_track(&pip, "b", TrackSource::Camera));
        assert!(!allowed_track(&pip, "a", TrackSource::Camera));
        assert!(!allowed_track(&base, "a", TrackSource::Other));
        assert_eq!(TrackSource::parse("screen_share_audio"), TrackSource::ScreenShareAudio);
        assert_eq!(TrackSource::parse("loquesea"), TrackSource::Other);
    }

    #[test]
    fn playback_follows_server_time_and_keeps_paused_positions_fixed() {
        let playing = Playback { playing: true, position: 2.0, started_at_ms: Some(1000), ..Playback::default() };
        assert_eq!(playback_time(&playing, 4000.0, 60.0), 5.0);
        assert_eq!(playback_time(&Playback { playing: false, ..playing.clone() }, 4000.0, 60.0), 2.0);
        assert_eq!(playback_time(&Playback { looped: true, ..playing.clone() }, 14000.0, 10.0), 5.0);
        assert!(playback_time(&playing, 999_999.0, 10.0) < 10.0);
        // Sin duración conocida no hay tope.
        assert_eq!(playback_time(&playing, 4000.0, f64::INFINITY), 5.0);
        // Un reloj local adelantado al del servidor no da tiempos negativos.
        assert_eq!(playback_time(&playing, 0.0, 60.0), 2.0);
    }

    #[test]
    fn a_clip_finishes_instead_of_restarting_unless_repeat_is_enabled() {
        let p = Playback { playing: true, started_at_ms: Some(1000), ..Playback::default() };
        assert!(playback_finished(&p, 4000.0, 2.0));
        assert!(!playback_finished(&Playback { looped: true, ..p.clone() }, 4000.0, 2.0));
        assert!(!playback_finished(&p, 1500.0, 2.0));
        assert!(!playback_finished(&p, 4000.0, f64::INFINITY));
        assert!(!playback_finished(&p, 4000.0, 0.0));
    }

    #[test]
    fn only_renderer_asset_urls_carry_the_scoped_compositor_token() {
        assert_eq!(asset_url("id", None), "/api/v1/assets/id");
        assert_eq!(asset_url("id", Some("scope")), "/api/v1/assets/id?render_token=scope");
        assert_eq!(asset_url("id", Some("")), "/api/v1/assets/id");
    }

    #[test]
    fn asset_ids_are_escaped_like_encode_uri_component() {
        assert_eq!(asset_url("a b/c?d", None), "/api/v1/assets/a%20b%2Fc%3Fd");
        assert_eq!(asset_url("ñ", None), "/api/v1/assets/%C3%B1");
        assert_eq!(asset_url("a-b_c.d!e~f*g'h(i)", None), "/api/v1/assets/a-b_c.d!e~f*g'h(i)");
    }

    #[test]
    fn layer_dimensions_ask_for_the_real_size_rounded_up_and_never_zero() {
        assert_eq!(layer_dimensions(575.2, 323.9), (576, 324));
        assert_eq!(layer_dimensions(0.0, 0.2), (1, 1));
    }

    #[test]
    fn featured_layout_fits_without_overlaps_and_keeps_the_lead_largest() {
        for format in [Landscape, Portrait] {
            for count in 1..=6 {
                let rects = featured_positions(count, format);
                assert_eq!(rects.len(), count, "{format:?} con {count}");
                for r in &rects {
                    assert!(inside(r), "{format:?} con {count}: {r:?} fuera del lienzo");
                }
                for i in 0..count {
                    for j in i + 1..count {
                        assert!(!overlap(&rects[i], &rects[j]), "{format:?} con {count}: {i} y {j} se solapan");
                    }
                }
                for r in &rects[1..] {
                    assert!(r.width * r.height < rects[0].width * rects[0].height, "{format:?} con {count}: el protagonista no es el mayor");
                }
            }
        }
    }

    #[test]
    fn featured_landscape_tiles_stay_square() {
        for r in featured_positions(6, Landscape) {
            assert_eq!(r.width, r.height);
        }
    }

    #[test]
    fn says_who_is_visible_per_composition() {
        let base = program(|p| {
            p.identities = names(&["a", "b", "c"]);
            p.spotlight = Some("b".into());
        });
        let with = |layout, mode| Program { layout, content_mode: mode, ..base.clone() };
        assert_eq!(visible_identities(&with(Layout::Grid, ContentMode::Side)), names(&["a", "b", "c"]));
        assert_eq!(visible_identities(&with(Layout::Spotlight, ContentMode::Side)), names(&["b"]));
        assert_eq!(visible_identities(&with(Layout::Featured, ContentMode::Side)), names(&["b", "a", "c"]));
        let no_spot = Program { layout: Layout::Featured, spotlight: None, ..base.clone() };
        assert_eq!(visible_identities(&no_spot), names(&["a", "b", "c"]));
        assert_eq!(visible_identities(&with(Layout::Screen, ContentMode::Side)), names(&["a", "b", "c"]));
        assert_eq!(visible_identities(&with(Layout::Screen, ContentMode::Pip)), names(&["b"]));
        assert!(visible_identities(&with(Layout::Screen, ContentMode::Full)).is_empty());
        // Sin nadie en la lista, no hay protagonista ni cámaras.
        let empty = Program { layout: Layout::Featured, ..Program::default() };
        assert!(visible_identities(&empty).is_empty());
        assert_eq!(lead_identity(&empty), None);
    }

    #[test]
    fn a_stale_spotlight_falls_back_to_the_first_camera() {
        let p = program(|p| {
            p.identities = names(&["a", "b"]);
            p.spotlight = Some("ya-se-fue".into());
        });
        assert_eq!(lead_identity(&p), Some("a"));
    }
}
