//! Esquema del escenario: dónde va cada cámara y el contenido según la composición.
//! Es lógica pura (sin GPUI) sobre `streamhive-core`; la vista solo pinta los recuadros.
//! Hasta la Fase 3 (medios en vivo) el escenario es un esquema con nombres, no video.
use streamhive_core::composition::{Rect, camera_positions, featured_positions, visible_identities};
use streamhive_core::model::{ContentMode, Layout, OutputFormat, Program};

#[derive(Clone, Debug, PartialEq)]
pub enum TileKind {
    /// Cámara de esa identidad.
    Camera(String),
    /// Pantalla compartida o archivo de la biblioteca.
    Content,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub kind: TileKind,
    /// Porcentaje del lienzo (0–100).
    pub rect: Rect,
}

fn r(left: f64, top: f64, width: f64, height: f64) -> Rect {
    Rect { left, top, width, height }
}

/// Recuadros del programa. En composición "Contenido" se aproxima lo que hace el CSS del
/// escenario web: al lado (columna a la derecha), imagen en imagen (cámaras en una esquina) o
/// solo contenido.
pub fn tiles(program: &Program, format: OutputFormat) -> Vec<Tile> {
    let ids = visible_identities(program);
    if program.layout != Layout::Screen {
        let rects = if program.layout == Layout::Featured { featured_positions(ids.len(), format) } else { camera_positions(ids.len(), format) };
        return ids.into_iter().zip(rects).map(|(id, rect)| Tile { kind: TileKind::Camera(id), rect }).collect();
    }
    let mut out = Vec::new();
    match program.content_mode {
        ContentMode::Full => out.push(Tile { kind: TileKind::Content, rect: r(0.0, 0.0, 100.0, 100.0) }),
        ContentMode::Side => {
            let portrait = format == OutputFormat::Portrait;
            out.push(Tile { kind: TileKind::Content, rect: if ids.is_empty() { r(2.0, 2.0, 96.0, 96.0) } else if portrait { r(2.0, 2.0, 96.0, 62.0) } else { r(2.0, 2.0, 66.0, 96.0) } });
            let n = ids.len().max(1) as f64;
            for (i, id) in ids.into_iter().enumerate() {
                let i = i as f64;
                let rect = if portrait {
                    let w = (96.0 - (n - 1.0) * 2.0) / n;
                    r(2.0 + i * (w + 2.0), 68.0, w, 30.0)
                } else {
                    let h = ((96.0 - (n - 1.0) * 2.0) / n).min(30.0);
                    r(71.0, 2.0 + i * (h + 2.0), 27.0, h)
                };
                out.push(Tile { kind: TileKind::Camera(id), rect });
            }
        }
        ContentMode::Pip => {
            out.push(Tile { kind: TileKind::Content, rect: r(0.0, 0.0, 100.0, 100.0) });
            let (w, h) = if format == OutputFormat::Portrait { (40.0, 22.0) } else { (24.0, 24.0) };
            let left = if program.pip_position.ends_with("left") { 2.0 } else { 98.0 - w };
            let top = if program.pip_position.starts_with("top") { 2.0 } else { 98.0 - h };
            for (i, id) in ids.into_iter().enumerate() {
                out.push(Tile { kind: TileKind::Camera(id), rect: r(left, top - i as f64 * (h + 2.0) * if program.pip_position.starts_with("top") { -1.0 } else { 1.0 }, w, h) });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn program(layout: Layout, ids: &[&str]) -> Program {
        Program { layout, identities: ids.iter().map(|s| s.to_string()).collect(), ..Program::default() }
    }
    fn inside(r: &Rect) -> bool {
        r.left >= -1e-9 && r.top >= -1e-9 && r.left + r.width <= 100.0 + 1e-9 && r.top + r.height <= 100.0 + 1e-9
    }
    fn overlap(a: &Rect, b: &Rect) -> bool {
        a.left < b.left + b.width - 1e-9 && b.left < a.left + a.width - 1e-9 && a.top < b.top + b.height - 1e-9 && b.top < a.top + a.height - 1e-9
    }

    #[test]
    fn grid_places_every_camera_inside_the_canvas_without_overlap() {
        for format in [OutputFormat::Landscape, OutputFormat::Portrait] {
            for n in 0..=6 {
                let ids: Vec<String> = (0..n).map(|i| format!("p{i}")).collect();
                let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                let t = tiles(&program(Layout::Grid, &refs), format);
                assert_eq!(t.len(), n);
                for (i, a) in t.iter().enumerate() {
                    assert!(inside(&a.rect), "{format:?} {n}: {:?}", a.rect);
                    for b in &t[i + 1..] {
                        assert!(!overlap(&a.rect, &b.rect), "{format:?} con {n} cámaras se solapan");
                    }
                }
            }
        }
    }

    #[test]
    fn spotlight_shows_only_the_lead() {
        let mut p = program(Layout::Spotlight, &["a", "b", "c"]);
        p.spotlight = Some("b".into());
        assert_eq!(tiles(&p, OutputFormat::Landscape).iter().map(|t| t.kind.clone()).collect::<Vec<_>>(), vec![TileKind::Camera("b".into())]);
        p.spotlight = None;
        assert!(tiles(&p, OutputFormat::Landscape).is_empty(), "sin protagonista no hay cámaras");
    }

    #[test]
    fn a_stale_lead_falls_back_to_the_first_camera_in_featured_and_pip() {
        let mut p = program(Layout::Featured, &["a", "b", "c"]);
        p.spotlight = Some("fantasma".into());
        let t = tiles(&p, OutputFormat::Landscape);
        assert_eq!(t[0].kind, TileKind::Camera("a".into()), "la cámara grande es la primera si el protagonista ya no está");
        assert_eq!(t.len(), 3);
        let mut q = program(Layout::Screen, &["a", "b"]);
        q.content_mode = ContentMode::Pip;
        q.spotlight = Some("fantasma".into());
        let t = tiles(&q, OutputFormat::Landscape);
        assert_eq!(t.iter().filter(|x| matches!(x.kind, TileKind::Camera(_))).count(), 1);
        assert!(t.iter().any(|x| x.kind == TileKind::Camera("a".into())));
    }

    #[test]
    fn content_layouts_stay_inside_the_canvas_and_full_hides_the_cameras() {
        for format in [OutputFormat::Landscape, OutputFormat::Portrait] {
            for mode in [ContentMode::Side, ContentMode::Pip, ContentMode::Full] {
                for corner in ["bottom_right", "bottom_left", "top_right", "top_left"] {
                    for n in 0..=4 {
                        let ids: Vec<String> = (0..n).map(|i| format!("p{i}")).collect();
                        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                        let mut p = program(Layout::Screen, &refs);
                        p.content_mode = mode.clone();
                        p.pip_position = corner.into();
                        let t = tiles(&p, format);
                        assert!(t.iter().all(|x| inside(&x.rect)), "{format:?} {mode:?} {corner} {n}: {t:?}");
                        assert_eq!(t.iter().filter(|x| x.kind == TileKind::Content).count(), 1);
                        if mode == ContentMode::Full {
                            assert!(t.iter().all(|x| x.kind == TileKind::Content), "en pantalla completa no se ven cámaras");
                        }
                    }
                }
            }
        }
    }
}
