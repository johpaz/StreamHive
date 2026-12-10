//! Tokens de diseño de toda la app (paleta oscura y clara) y su aplicación al tema de `gpui-component`.
//! Las vistas no usan colores sueltos: piden un rol (`Tokens::get(cx).surface`, `.live`, …).
//! La web de StreamHive es oscura con acento verde lima; aquí el tema sigue al sistema.
use gpui::{rgb, App, Hsla, Window};
use gpui_component::{ActiveTheme, Theme};

/// Paleta con roles semánticos (no con nombres de color).
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    /// Fondo de la ventana.
    pub bg: Hsla,
    /// Paneles y tarjetas.
    pub surface: Hsla,
    /// Elementos elevados dentro de un panel (filas activas, entradas).
    pub raised: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    /// Acento de marca (acciones principales, selección).
    pub accent: Hsla,
    /// Texto sobre el acento.
    pub on_accent: Hsla,
    /// En directo.
    pub live: Hsla,
    /// Grabando.
    pub rec: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub danger: Hsla,
    /// Fondo del visor (donde se dibuja el programa).
    pub canvas: Hsla,
}

const fn hex(v: u32) -> u32 {
    v
}

/// Valores en 0xRRGGBB. Oscuro: web de StreamHive. Claro: mismas relaciones con acento más oscuro para contraste.
const DARK: [u32; 14] = [
    hex(0x0b0e14), hex(0x141922), hex(0x1c2330), hex(0x262c38), hex(0xe9edf5), hex(0x9aa3b5), hex(0xb9ee79), hex(0x10200a), hex(0xff4d4d), hex(0xf5a524), hex(0x4ade80), hex(0xf5a524), hex(0xff6b6b), hex(0x05070b),
];
const LIGHT: [u32; 14] = [
    hex(0xeef1f5), hex(0xffffff), hex(0xf3f5f8), hex(0xd5dbe3), hex(0x141922), hex(0x57617a), hex(0x3d6b0f), hex(0xffffff), hex(0xc4161c), hex(0x9a5b00), hex(0x16794a), hex(0x9a5b00), hex(0xb42318), hex(0x0b0e14),
];

impl Tokens {
    pub fn new(dark: bool) -> Self {
        let v = if dark { DARK } else { LIGHT };
        let c = |i: usize| -> Hsla { rgb(v[i]).into() };
        Self { dark, bg: c(0), surface: c(1), raised: c(2), border: c(3), text: c(4), muted: c(5), accent: c(6), on_accent: c(7), live: c(8), rec: c(9), ok: c(10), warn: c(11), danger: c(12), canvas: c(13) }
    }
    /// Los tokens del tema actual de la app.
    pub fn get(cx: &App) -> Self {
        Self::new(cx.theme().is_dark())
    }
    /// Color con opacidad (para fondos tenues de estado).
    pub fn tint(color: Hsla, alpha: f32) -> Hsla {
        Hsla { a: alpha, ..color }
    }
}

/// Pasa los tokens al tema de `gpui-component` para que botones, entradas, listas y menús casen con la app.
pub fn apply(cx: &mut App) {
    let t = Tokens::get(cx);
    let theme = Theme::global_mut(cx);
    let c = &mut theme.colors;
    c.background = t.bg;
    c.foreground = t.text;
    c.border = t.border;
    c.input = t.border;
    c.muted = t.raised;
    c.muted_foreground = t.muted;
    c.popover = t.surface;
    c.popover_foreground = t.text;
    c.primary = t.accent;
    c.primary_hover = Hsla { l: (t.accent.l + if t.dark { -0.06 } else { 0.06 }).clamp(0.0, 1.0), ..t.accent };
    c.primary_active = Hsla { l: (t.accent.l + if t.dark { -0.12 } else { 0.12 }).clamp(0.0, 1.0), ..t.accent };
    c.primary_foreground = t.on_accent;
    c.secondary = t.raised;
    c.secondary_hover = Hsla { l: (t.raised.l + if t.dark { 0.04 } else { -0.03 }).clamp(0.0, 1.0), ..t.raised };
    c.secondary_active = Hsla { l: (t.raised.l + if t.dark { 0.08 } else { -0.06 }).clamp(0.0, 1.0), ..t.raised };
    c.secondary_foreground = t.text;
    c.accent = t.raised;
    c.accent_foreground = t.text;
    c.danger = t.danger;
    c.success = t.ok;
    c.list = t.surface;
    c.list_hover = t.raised;
    c.list_active = Tokens::tint(t.accent, 0.16);
    c.list_active_border = t.accent;
    c.sidebar = t.surface;
    c.sidebar_border = t.border;
    c.sidebar_foreground = t.text;
    c.ring = t.accent;
    c.switch = t.border;
    c.slider_bar = t.accent;
    c.progress_bar = t.accent;
}

/// Preferencia de tema elegida en Ajustes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pref {
    #[default]
    System,
    Light,
    Dark,
}

impl Pref {
    pub fn key(self) -> &'static str {
        match self {
            Pref::System => "system",
            Pref::Light => "light",
            Pref::Dark => "dark",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "light" => Pref::Light,
            "dark" => Pref::Dark,
            _ => Pref::System,
        }
    }
}

impl gpui::Global for Pref {}

fn pref_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))?;
    Some(base.join("streamhive-studio").join("theme"))
}

pub fn load_pref() -> Pref {
    pref_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| Pref::parse(&s)).unwrap_or_default()
}

/// Aplica la preferencia (y la guarda). `System` toma la apariencia del sistema.
pub fn set_pref(pref: Pref, window: &mut Window, cx: &mut App) {
    cx.set_global(pref);
    if let Some(p) = pref_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, pref.key());
    }
    match pref {
        Pref::System => Theme::sync_system_appearance(Some(window), cx),
        Pref::Light => Theme::change(gpui_component::ThemeMode::Light, Some(window), cx),
        Pref::Dark => Theme::change(gpui_component::ThemeMode::Dark, Some(window), cx),
    }
    apply(cx);
    window.refresh();
}

/// Aplica la preferencia guardada y, si es «sistema», sigue sus cambios con la app abierta.
pub fn follow_system(window: &mut Window, cx: &mut App) {
    set_pref(load_pref(), window, cx);
    window
        .observe_window_appearance(|window, cx| {
            if *cx.global::<Pref>() == Pref::System {
                Theme::sync_system_appearance(Some(window), cx);
                apply(cx);
                window.refresh();
            }
        })
        .detach();
}

/// Luminancia relativa WCAG de un color.
#[cfg(test)]
fn luminance(c: Hsla) -> f32 {
    let r = gpui::Rgba::from(c);
    let lin = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(r.r) + 0.7152 * lin(r.g) + 0.0722 * lin(r.b)
}
/// Contraste WCAG entre dos colores (1–21).
#[cfg(test)]
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// El texto legible exige AA (4,5:1) y los elementos grandes/iconos 3:1, en las dos paletas.
    #[test]
    fn text_and_status_colours_meet_contrast_in_both_themes() {
        for dark in [true, false] {
            let t = Tokens::new(dark);
            for (name, fg, bg, min) in [
                ("texto/fondo", t.text, t.bg, 4.5),
                ("texto/panel", t.text, t.surface, 4.5),
                ("texto/elevado", t.text, t.raised, 4.5),
                ("apagado/panel", t.muted, t.surface, 4.5),
                ("apagado/fondo", t.muted, t.bg, 4.5),
                ("acento/panel", t.accent, t.surface, 3.0),
                ("texto sobre acento", t.on_accent, t.accent, 4.5),
                ("en directo/panel", t.live, t.surface, 3.0),
                ("grabando/panel", t.rec, t.surface, 3.0),
                ("ok/panel", t.ok, t.surface, 3.0),
                ("peligro/panel", t.danger, t.surface, 3.0),
            ] {
                let ratio = contrast(fg, bg);
                assert!(ratio >= min, "{} ({name}): {ratio:.2} < {min}", if dark { "oscuro" } else { "claro" });
            }
        }
    }

    #[test]
    fn theme_preference_round_trips_and_defaults_to_system() {
        for p in [Pref::System, Pref::Light, Pref::Dark] {
            assert_eq!(Pref::parse(p.key()), p);
        }
        assert_eq!(Pref::parse("???"), Pref::System);
    }

    #[test]
    fn contrast_function_matches_known_values() {
        let black: Hsla = rgb(0x000000).into();
        let white: Hsla = rgb(0xffffff).into();
        assert!((contrast(black, white) - 21.0).abs() < 0.1);
        assert!((contrast(white, white) - 1.0).abs() < 0.01);
    }

    #[test]
    fn dark_and_light_palettes_differ_and_keep_the_brand_accent_in_dark() {
        let (d, l) = (Tokens::new(true), Tokens::new(false));
        assert_ne!(d.bg, l.bg);
        assert_eq!(d.accent, Hsla::from(rgb(0xb9ee79)), "el acento oscuro es el de la web");
    }
}
