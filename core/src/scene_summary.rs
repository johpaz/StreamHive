//! Resumen en palabras de lo que guarda una escena (`frontend/src/scene-summary.ts`).
use std::collections::HashMap;
use streamhive_model::{Asset, Layout, Program};

fn layout_label(layout: &Layout) -> &'static str {
    match layout {
        Layout::Grid => "Cuadrícula",
        Layout::Spotlight => "Protagonista",
        Layout::Featured => "Protagonista y acompañantes",
        Layout::Screen => "Contenido",
    }
}

/// Dos programas se ven igual si coinciden en todo lo que define la imagen; la revisión y la
/// posición de reproducción no cuentan.
pub fn same_look(a: &Program, b: &Program) -> bool {
    a.layout == b.layout
        && a.identities == b.identities
        && a.spotlight == b.spotlight
        && a.screen == b.screen
        && a.screen_audio == b.screen_audio
        && a.names == b.names
        && a.logo == b.logo
        && a.media_asset == b.media_asset
        && a.content_mode == b.content_mode
        && a.pip_position == b.pip_position
        && a.microphones_enabled == b.microphones_enabled
        && a.background == b.background
        && a.background_asset == b.background_asset
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneSummary {
    pub layout: String,
    pub cameras: String,
    pub content: Option<String>,
    pub empty: bool,
}

/// Resume en palabras lo que guarda una escena. `names` traduce identidad → nombre; sin nombre
/// (o vacío) se dice "Invitado".
pub fn describe_scene(program: &Program, names: &HashMap<String, String>, assets: &[Asset]) -> SceneSummary {
    let person = |id: &str| names.get(id).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| "Invitado".into());
    // Veracidad de JavaScript: `""` cuenta como ausente (screen, media_asset) y como falso (content).
    let content = if let Some(screen) = program.screen.as_deref().filter(|s| !s.is_empty()) {
        Some(format!("Pantalla de {}", person(screen)))
    } else if let Some(asset) = program.media_asset.as_ref().filter(|s| !s.is_empty()) {
        Some(assets.iter().find(|a| &a.id == asset).map(|a| a.name.clone()).unwrap_or_else(|| "Archivo no disponible".into()))
    } else {
        None
    };
    let count = program.identities.len();
    SceneSummary {
        layout: layout_label(&program.layout).into(),
        cameras: if count == 0 {
            "Sin cámaras".into()
        } else {
            let who = program.identities.iter().map(|i| person(i)).collect::<Vec<_>>().join(", ");
            format!("{}: {who}", if count == 1 { "1 cámara".to_string() } else { format!("{count} cámaras") })
        },
        empty: count == 0 && content.as_deref().is_none_or(str::is_empty),
        content,
    }
}
