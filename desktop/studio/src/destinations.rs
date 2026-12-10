//! Secciones Destinos (tarjetas con estado en vivo y asistente para añadir) y Escenas (rejilla).
use super::*;
use crate::assets::Ic;
use crate::theme::Tokens;
use crate::ui::{badge, empty_state, icon_btn, Tone};
use gpui_component::{Icon, IconName};
use streamhive_core::scene_summary::same_look;

/// Estado visible de un destino: (tono, texto). `status` es lo que informa el servidor durante el directo.
pub fn destination_state(enabled: bool, session_live: bool, status: Option<&str>) -> (Tone, &'static str) {
    if !enabled {
        return (Tone::Neutral, "Desactivado");
    }
    if !session_live {
        return (Tone::Neutral, "Listo");
    }
    match status {
        Some("live") => (Tone::Live, "En directo"),
        Some("reconnecting") => (Tone::Warn, "Reconectando"),
        Some("error") | Some("failed") | Some("ended") => (Tone::Danger, "Con error"),
        _ => (Tone::Warn, "Conectando"),
    }
}

/// Validación del formulario de un destino nuevo; devuelve el mensaje a mostrar.
pub fn validate_destination(needs_url: bool, url: &str, key: &str) -> Option<&'static str> {
    if key.trim().is_empty() {
        return Some("Falta la clave de transmisión.");
    }
    if needs_url && !(url.starts_with("rtmp://") || url.starts_with("rtmps://")) {
        return Some("La dirección debe empezar por rtmp:// o rtmps://");
    }
    None
}

impl Studio {
    pub fn destinations_view(&self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let session = self.snapshot.as_ref().and_then(|s| s.broadcast.as_ref()).filter(|b| b.ended.is_none());
        let session_live = session.is_some_and(|b| b.live);
        let mut cards = v_flex().gap_2();
        for r in &self.rows {
            let status = session.and_then(|b| b.destination_statuses.get(&r.id)).map(String::as_str);
            let (tone, text) = destination_state(r.enabled, session_live, status);
            let (id, id2, id3, on) = (r.id.clone(), r.id.clone(), r.id.clone(), r.enabled);
            let failed = tone == Tone::Danger || (tone == Tone::Warn && status.is_some());
            cards = cards.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .p_3()
                    .rounded(px(10.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(if tone == Tone::Live { t.live } else { t.border })
                    .child(crate::ui::platform_logo(&t, &r.platform, 40.))
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().font_semibold().child(r.name.clone()))
                            .child(div().text_sm().text_color(t.muted).child(format!("{} · {} · clave oculta", r.platform, if r.format == "portrait" { "vertical" } else { "horizontal" }))),
                    )
                    .child(badge(&t, tone, text))
                    .children(failed.then(|| Button::new(SharedString::from(format!("retry-{}", r.id))).outline().small().label("Reintentar").on_click(cx.listener(move |t, _, _, cx| {
                        let (c, id) = (t.c(), id3.clone());
                        t.call(cx, async move { c.retry_broadcast(Some(&id)).await }, |_, _, _| {});
                    }))))
                    .child(Switch::new(SharedString::from(format!("on-{}", r.id))).checked(on).on_click(cx.listener(move |t, v: &bool, _, cx| t.toggle(id.clone(), *v, cx))))
                    .child(icon_btn(SharedString::from(format!("del-{}", r.id)), Icon::new(IconName::Delete), "Quitar destino").on_click(cx.listener(move |t, _, _, cx| t.remove(id2.clone(), cx)))),
            );
        }
        let enabled_n = self.rows.iter().filter(|r| r.enabled).count();
        let has_format = self.rows.iter().any(|r| r.enabled && (r.format == "portrait") == (self.format == OutputFormat::Portrait));
        let needs_url = self.presets.iter().find(|p| p.id == self.platform).is_none_or(|p| p.needs_url);
        let presets = self.presets.iter().chain(std::iter::once(&Preset { id: "custom".into(), name: "Personalizado".into(), needs_url: true, help: "Pega la dirección RTMP y la clave que te da tu servicio.".into() })).fold(h_flex().gap_2().flex_wrap(), |row, p| {
            let id = p.id.clone();
            let b = Button::new(SharedString::from(format!("p-{}", p.id))).small().icon(Icon::empty().path(crate::assets::brand(&p.id).map(|b| b.0).unwrap_or_else(|| "icons/radio.svg".into()))).label(p.name.clone());
            let b = if self.platform == p.id { b.primary() } else { b.outline() };
            let (name, needs_url) = (p.name.clone(), p.needs_url);
            row.child(b.on_click(cx.listener(move |t, _, w, cx| {
                t.platform = id.clone();
                // Prellena lo que ya se sabe: el nombre es el de la plataforma (si no se escribió otro) y,
                // si la dirección es propia de cada canal, el comienzo del protocolo. La clave nunca se prellena.
                let known: Vec<String> = t.presets.iter().map(|p| p.name.clone()).chain(["Personalizado".to_string()]).collect();
                let current = t.name.read(cx).value().to_string();
                if current.trim().is_empty() || known.contains(&current) {
                    t.name.update(cx, |s, cx| s.set_value(name.clone(), w, cx));
                }
                let url = t.url.read(cx).value().to_string();
                if !needs_url {
                    t.url.update(cx, |s, cx| s.set_value("", w, cx));
                } else if url.trim().is_empty() {
                    t.url.update(cx, |s, cx| s.set_value("rtmps://", w, cx));
                }
                cx.notify();
            })))
        });
        let full = self.rows.len() >= self.max;
        let problem = validate_destination(needs_url, self.url.read(cx).value().trim(), &self.key.read(cx).value());
        let wizard = v_flex()
            .gap_3()
            .w(px(340.))
            .flex_none()
            .p_4()
            .rounded(px(10.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .child(crate::ui::heading(&t, "Añadir destino"))
            .child(div().text_sm().text_color(t.muted).child("1. Elige la plataforma"))
            .child(presets)
            .child(div().text_sm().text_color(t.muted).child("2. Pega los datos de tu transmisión"))
            .child(Input::new(&self.name))
            .children(needs_url.then(|| Input::new(&self.url)))
            .child(Input::new(&self.key))
            .children(self.presets.iter().find(|p| p.id == self.platform).map(|p| p.help.clone()).filter(|h| !h.is_empty()).map(|h| div().text_xs().text_color(t.muted).child(h)))
            .children(problem.map(|m| div().text_sm().text_color(t.warn).child(m)))
            .child(Button::new("add").primary().label(if full { "Máximo de destinos alcanzado" } else { "Añadir destino" }).disabled(full || self.busy || problem.is_some()).on_click(cx.listener(|t, _, w, cx| t.add(w, cx))));
        let list = if self.rows.is_empty() { empty_state(&t, Icon::new(Ic::Radio), "Aún no hay destinos", "Añade YouTube, Twitch u otro para transmitir en directo.") } else { cards };
        v_flex().gap_4().w_full().child(
            h_flex()
                .gap_3()
                .items_baseline()
                .child(div().text_xl().font_semibold().child("Destinos de transmisión"))
                .child(div().text_sm().text_color(t.muted).child(format!("{enabled_n} activos de {} (máximo {})", self.rows.len(), self.max))),
        )
        .children((!self.rows.is_empty() && !has_format).then(|| div().p_2().rounded_md().bg(Tokens::tint(t.warn, 0.18)).text_color(t.warn).text_sm().child(format!("Ningún destino activo para el formato {}.", if self.format == OutputFormat::Portrait { "vertical" } else { "horizontal" }))))
        .child(h_flex().gap_4().items_start().child(div().flex_1().child(list)).child(wizard))
    }

    pub fn scenes_view(&self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let live = self.program();
        let scenes = self.snapshot.as_ref().map(|s| s.scenes.clone()).unwrap_or_default();
        let mut grid = h_flex().gap_3().flex_wrap();
        for sc in &scenes {
            let on_air = live.as_ref().is_some_and(|p| sc.format == self.format && same_look(&sc.program, p));
            let (a, u, d) = (sc.id.clone(), sc.id.clone(), sc.id.clone());
            grid = grid.child(
                v_flex()
                    .w(px(210.))
                    .gap_2()
                    .p_3()
                    .rounded(px(10.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(if on_air { t.accent } else { t.border })
                    .child(h_flex().justify_center().p_2().rounded_md().bg(t.canvas).child(self.mini_scheme(&t, &sc.program)))
                    .child(h_flex().gap_2().items_center().child(div().flex_1().truncate().font_semibold().child(sc.name.clone())).children(on_air.then(|| badge(&t, Tone::Ok, "Al aire"))))
                    .child(div().text_xs().text_color(t.muted).child(if sc.format == OutputFormat::Portrait { "Vertical" } else { "Horizontal" }))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Button::new(SharedString::from(format!("act-{}", sc.id))).primary().small().label("Activar").on_click(cx.listener(move |t, _, _, cx| t.scene_op(a.clone(), SceneOp::Activate, cx))))
                            .child(icon_btn(SharedString::from(format!("upd-{}", sc.id)), Icon::new(IconName::Replace), "Actualizar con el programa actual").on_click(cx.listener(move |t, _, _, cx| t.scene_op(u.clone(), SceneOp::Update, cx))))
                            .child(icon_btn(SharedString::from(format!("rm-{}", sc.id)), Icon::new(IconName::Delete), "Eliminar escena").on_click(cx.listener(move |t, _, _, cx| t.scene_op(d.clone(), SceneOp::Delete, cx)))),
                    ),
            );
        }
        let body = if scenes.is_empty() { empty_state(&t, Icon::new(Ic::Layers), "Aún no hay escenas", "Guarda aquí tus composiciones favoritas y cámbialas con un clic.") } else { grid };
        v_flex()
            .gap_4()
            .w_full()
            .child(div().text_xl().font_semibold().child("Escenas"))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(260.)).child(Input::new(&self.scene_name)))
                    .child(Button::new("save-h").primary().icon(Icon::new(IconName::Plus)).label("Guardar horizontal").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.save_scene(OutputFormat::Landscape, w, cx))))
                    .child(Button::new("save-v").outline().icon(Icon::new(IconName::Plus)).label("Guardar vertical").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.save_scene(OutputFormat::Portrait, w, cx)))),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{destination_state, validate_destination};
    use crate::ui::Tone;

    #[test]
    fn destination_state_follows_enabled_session_and_server_status() {
        assert_eq!(destination_state(false, true, Some("live")).0, Tone::Neutral);
        assert_eq!(destination_state(true, false, None).1, "Listo");
        assert_eq!(destination_state(true, true, Some("live")), (Tone::Live, "En directo"));
        assert_eq!(destination_state(true, true, None), (Tone::Warn, "Conectando"));
        assert_eq!(destination_state(true, true, Some("reconnecting")).1, "Reconectando");
        assert_eq!(destination_state(true, true, Some("error")).0, Tone::Danger);
    }

    #[test]
    fn destination_form_validation_catches_empty_key_and_bad_url() {
        assert!(validate_destination(false, "", "  ").is_some());
        assert!(validate_destination(true, "http://x", "k").is_some());
        assert!(validate_destination(true, "rtmps://a/b", "k").is_none());
        assert!(validate_destination(false, "", "k").is_none());
    }
}
