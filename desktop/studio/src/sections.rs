//! Grabaciones e Invitados con el diseño común (paneles, estados vacíos, insignias).
use super::*;
use crate::assets::Ic;
use crate::theme::Tokens;
use crate::ui::{badge, empty_state, icon_btn, panel, Tone};
use gpui_component::{Icon, IconName};

/// Tono y texto del estado de una grabación según lo que informa el servidor.
pub fn recording_state(status: &str) -> (Tone, &'static str) {
    match status {
        "ready" | "complete" | "completed" => (Tone::Ok, "Lista"),
        "recording" | "active" => (Tone::Rec, "Grabando"),
        "failed" | "error" => (Tone::Danger, "Con error"),
        _ => (Tone::Neutral, "Procesando"),
    }
}

impl Studio {
    pub fn recordings_view(&self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let mut rows = v_flex().gap_1();
        for r in &self.recordings {
            let id = r["id"].as_str().unwrap_or_default().to_owned();
            let (tone, label) = recording_state(r["status"].as_str().unwrap_or(""));
            rows = rows.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .hover(|d| d.bg(t.raised))
                    .child(div().text_color(t.muted).child(Icon::new(Ic::Film).size_5()))
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().font_semibold().truncate().child(r["filename"].as_str().unwrap_or("").to_owned()))
                            .child(div().text_xs().text_color(t.muted).truncate().child(r["location"].as_str().unwrap_or("").to_owned())),
                    )
                    .child(div().w(px(80.)).text_sm().text_color(t.muted).child(format_countdown(r["duration"].as_f64().unwrap_or(0.0))))
                    .child(div().w(px(80.)).text_sm().text_color(t.muted).child(format_bytes(r["bytes"].as_u64().unwrap_or(0))))
                    .child(badge(&t, tone, label))
                    .child(icon_btn(SharedString::from(format!("rec-{id}")), Icon::new(IconName::Delete), "Eliminar grabación").on_click(cx.listener(move |t, _, _, cx| t.delete_recording(id.clone(), cx)))),
            );
        }
        let body = if self.recordings.is_empty() { empty_state(&t, Icon::new(Ic::Drive), "Aún no hay grabaciones", "Pulsa Grabar en la barra superior para guardar una sesión.") } else { rows };
        let free = self.settings.resources.as_ref().and_then(|r| r["sample"]["disk_free"].as_u64()).map(|b| format!("Espacio libre: {}", format_bytes(b))).unwrap_or_default();
        v_flex().gap_4().w_full().child(h_flex().gap_3().items_baseline().child(div().text_xl().font_semibold().child("Grabaciones")).child(div().text_sm().text_color(t.muted).child(free))).child(panel(&t, &format!("{} grabaciones", self.recordings.len()), div(), body))
    }

    pub fn invitations_view(&self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let mut room = v_flex().gap_1();
        let people: Vec<_> = self.snapshot.as_ref().map(|s| s.participants.clone()).unwrap_or_default();
        for p in &people {
            let waiting = p.status == "waiting";
            let (a, r) = (p.id.clone(), p.id.clone());
            let mut row = h_flex().gap_2().items_center().px_2().py_1().rounded_md().child(div().flex_1().truncate().child(self.name_of(&p.id))).child(badge(&t, if waiting { Tone::Warn } else { Tone::Ok }, if waiting { "En espera" } else { "Admitido" }));
            if waiting {
                row = row.child(Button::new(SharedString::from(format!("inv-adm-{}", p.id))).primary().small().label("Admitir").on_click(cx.listener(move |t, _, _, cx| t.participant(a.clone(), ParticipantAction::Admit, cx))));
            }
            row = row.child(icon_btn(SharedString::from(format!("inv-rm-{}", p.id)), Icon::new(IconName::Delete), "Retirar de la sala").on_click(cx.listener(move |t, _, _, cx| t.participant(r.clone(), ParticipantAction::Remove, cx))));
            room = room.child(row);
        }
        let room_body = if people.is_empty() { empty_state(&t, Icon::new(Ic::Users), "Sala vacía", "Cuando alguien abra tu enlace aparecerá aquí.") } else { room };

        let mut list = v_flex().gap_1();
        for i in &self.invitations {
            let id = i.id.clone();
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_1()
                    .child(div().text_color(t.muted).child(Icon::new(Ic::Link).size_4()))
                    .child(div().flex_1().child(format!("Invitación {}", &i.id[..i.id.len().min(8)])))
                    .child(badge(&t, if i.revoked { Tone::Neutral } else { Tone::Ok }, if i.revoked { "Revocada" } else { "Vigente" }))
                    .child(Button::new(SharedString::from(format!("inv-{}", i.id))).outline().small().label("Revocar").disabled(i.revoked).on_click(cx.listener(move |t, _, _, cx| t.revoke_invitation(id.clone(), cx)))),
            );
        }
        let link = self.new_link.clone().map(|url| {
            let copy = url.clone();
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(Tokens::tint(t.accent, 0.14))
                .border_1()
                .border_color(t.accent)
                .child(div().font_semibold().child("Enlace nuevo: cópialo ahora, no volverá a mostrarse"))
                .child(div().text_sm().child(url))
                .child(Button::new("copy-link").primary().small().icon(Icon::new(IconName::Copy)).label("Copiar enlace").on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
        });
        let inv_body = v_flex().gap_3().child(Button::new("new-invite").primary().icon(Icon::new(IconName::Plus)).label("Crear enlace de invitación").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.create_invitation(cx)))).children(link).child(if self.invitations.is_empty() { empty_state(&t, Icon::new(Ic::Link), "Sin invitaciones", "Crea un enlace y compártelo con tu invitado.") } else { list });
        v_flex().gap_4().w_full().child(div().text_xl().font_semibold().child("Invitados")).child(h_flex().gap_4().items_start().child(panel(&t, "En la sala", div(), room_body).flex_1()).child(panel(&t, "Invitaciones", div(), inv_body).flex_1()))
    }
}

#[cfg(test)]
mod tests {
    use super::recording_state;
    use crate::ui::Tone;
    #[test]
    fn recording_status_maps_to_tone() {
        assert_eq!(recording_state("ready").0, Tone::Ok);
        assert_eq!(recording_state("recording").0, Tone::Rec);
        assert_eq!(recording_state("failed").0, Tone::Danger);
        assert_eq!(recording_state("x").0, Tone::Neutral);
    }
}
