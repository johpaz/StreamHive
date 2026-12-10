//! Componentes comunes de la interfaz: paneles, insignias, estados vacíos, botones de icono.
//! Todos reciben los `Tokens` del tema: nada de colores sueltos.
use crate::theme::Tokens;
use gpui::{div, px, Div, ElementId, Hsla, IntoElement, ParentElement, SharedString, Styled};
use gpui_component::{button::{Button, ButtonVariants}, h_flex, v_flex, Icon, Sizable, StyledExt};

/// Estado que una insignia puede mostrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Live,
    Rec,
    Ok,
    Warn,
    Danger,
    Neutral,
}

impl Tone {
    pub fn color(self, t: &Tokens) -> Hsla {
        match self {
            Tone::Live => t.live,
            Tone::Rec => t.rec,
            Tone::Ok => t.ok,
            Tone::Warn => t.warn,
            Tone::Danger => t.danger,
            Tone::Neutral => t.muted,
        }
    }
}

/// Punto de estado.
pub fn dot(t: &Tokens, tone: Tone) -> Div {
    div().w(px(8.)).h(px(8.)).rounded_full().bg(tone.color(t)).flex_none()
}

/// Insignia (punto + texto) con fondo tenue del color del estado: nunca solo color.
pub fn badge(t: &Tokens, tone: Tone, label: impl Into<SharedString>) -> Div {
    let c = tone.color(t);
    h_flex().gap_1p5().items_center().px_2().py_0p5().rounded_full().bg(Tokens::tint(c, 0.16)).text_color(c).text_xs().font_semibold().child(dot(t, tone)).child(label.into())
}

/// Panel acoplado: cabecera fina con título en mayúsculas y acciones, y cuerpo.
pub fn panel(t: &Tokens, title: &str, actions: impl IntoElement, body: impl IntoElement) -> Div {
    v_flex()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .rounded(px(10.))
        .overflow_hidden()
        .child(
            h_flex()
                .h(px(34.))
                .px_3()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(t.border)
                .child(div().flex_1().text_xs().font_semibold().text_color(t.muted).child(title.to_uppercase()))
                .child(actions),
        )
        .child(div().flex_1().min_h_0().p_2().child(body))
}

/// Estado vacío: icono, título y ayuda.
pub fn empty_state(t: &Tokens, icon: impl Into<Icon>, title: &str, hint: &str) -> Div {
    v_flex()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .text_center()
        .child(div().text_color(t.muted).child(icon.into().size_8()))
        .child(div().font_semibold().text_color(t.text).child(title.to_owned()))
        .child(div().text_sm().text_color(t.muted).child(hint.to_owned()))
}

/// Botón de solo icono con descripción emergente.
pub fn icon_btn(id: impl Into<ElementId>, icon: impl Into<Icon>, tip: &str) -> Button {
    Button::new(id).ghost().small().icon(icon).tooltip(tip.to_owned())
}

/// Título de sección dentro de un panel o página.
pub fn heading(t: &Tokens, text: &str) -> Div {
    div().text_xs().font_semibold().text_color(t.muted).child(text.to_uppercase())
}

/// Formato de cronómetro `hh:mm:ss` (o `mm:ss` si dura menos de una hora).
pub fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_formats_minutes_and_hours() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(75), "01:15");
        assert_eq!(clock(3600 + 61), "1:01:01");
    }
    #[test]
    fn every_tone_has_a_distinct_colour_per_theme() {
        for dark in [true, false] {
            let t = Tokens::new(dark);
            let colours = [Tone::Live, Tone::Rec, Tone::Ok, Tone::Danger, Tone::Neutral].map(|x| x.color(&t));
            for (i, a) in colours.iter().enumerate() {
                for b in &colours[i + 1..] {
                    assert_ne!(a, b);
                }
            }
        }
    }
}

/// Insignia cuadrada con el logo de la plataforma (o un icono genérico para destinos personalizados).
pub fn platform_logo(t: &Tokens, platform: &str, size: f32) -> Div {
    let base = div().w(px(size)).h(px(size)).flex_none().rounded_md().bg(t.raised).flex().items_center().justify_center();
    match crate::assets::brand(platform) {
        Some((path, color)) => base.text_color(color.map(|c| gpui::rgb(c).into()).unwrap_or(t.text)).child(Icon::new(Icon::empty().path(path)).size(px(size * 0.58))),
        None => base.text_color(t.muted).child(Icon::new(crate::assets::Ic::Radio).size(px(size * 0.58))),
    }
}
