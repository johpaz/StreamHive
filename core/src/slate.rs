//! Pantallas de inicio, pausa y fin (`frontend/src/slate.ts`): lo puro, sin dibujo.
use streamhive_model::{ActiveSlate, LogoPosition, Program, Slate, SlateKind, Slates};

pub struct ShownSlate<'a> {
    pub slate: &'a Slate,
    /// Fin del temporizador en hora del servidor; `None` si no tiene.
    pub ends_at_ms: Option<u64>,
}

/// Nombre en español de cada pantalla.
pub fn slate_name(kind: SlateKind) -> &'static str {
    match kind {
        SlateKind::Start => "Inicio",
        SlateKind::Pause => "Pausa",
        SlateKind::End => "Fin",
    }
}

/// La pantalla que está al aire, si la hay (hace falta que existan las dos cosas).
pub fn shown_slate<'a>(slates: Option<&'a Slates>, active: Option<&ActiveSlate>) -> Option<ShownSlate<'a>> {
    let (slates, active) = (slates?, active?);
    let slate = match active.kind {
        SlateKind::Start => &slates.start,
        SlateKind::Pause => &slates.pause,
        SlateKind::End => &slates.end,
    };
    Some(ShownSlate { slate, ends_at_ms: active.ends_at_ms })
}

/// Segundos que faltan según el reloj del servidor (`clock_offset` = servidor − local). Nunca negativo.
pub fn remaining_seconds(ends_at_ms: f64, now_ms: f64, clock_offset: f64) -> u64 {
    ((ends_at_ms - (now_ms + clock_offset)) / 1000.0).ceil().max(0.0) as u64
}

/// `mm:ss`, o `h:mm:ss` si pasa de una hora. Los negativos se muestran como cero.
pub fn format_countdown(seconds: f64) -> String {
    let s = seconds.floor().max(0.0) as u64;
    let hours = s / 3600;
    if hours > 0 {
        format!("{hours}:{:02}:{:02}", (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Programa que se ve y se oye mientras hay una pantalla: sin personas, micrófonos ni contenido.
/// Lo usan el dibujo y las suscripciones, así nada de eso llega a la emisión.
pub fn slate_program(program: &Program, slate: &Slate) -> Program {
    Program {
        layout: streamhive_model::Layout::Grid,
        identities: vec![],
        spotlight: None,
        screen: None,
        screen_audio: false,
        media_asset: None,
        microphones_enabled: false,
        names: false,
        background: slate.background.clone(),
        background_asset: slate.background_asset.clone(),
        // Arriba lo pinta la propia pantalla; en la esquina, el sitio del logo del programa.
        logo: if slate.show_logo && slate.logo_position == LogoPosition::Corner && slate.logo_asset.is_none() { program.logo.clone() } else { None },
        ..program.clone()
    }
}

/// El compositor no parte líneas: un texto largo reduce su tamaño para caber en una.
pub fn fitted_size(text: &str, base: f64) -> f64 {
    base.min(150.0 / (text.encode_utf16().count().max(1) as f64))
}

/// Tinta legible sobre el color de fondo elegido.
pub fn ink_for(background: &str) -> &'static str {
    crate::color::ink_for(background)
}
