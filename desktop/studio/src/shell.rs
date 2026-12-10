//! Armazón de la app: barra superior (formato y estado de la sesión), barra lateral de iconos,
//! barra de estado y avisos flotantes. Las secciones se dibujan en el área central.
use super::*;
use crate::assets::Ic;
use crate::theme::Tokens;
use crate::ui::{badge, clock, dot, Tone};
use gpui::prelude::FluentBuilder as _;
use gpui_component::{Icon, IconName};

/// Resumen de la sesión para la barra superior: (en directo, grabando, segundos).
pub fn session_summary(b: Option<&streamhive_client::BroadcastView>, now_secs: u64) -> Option<(bool, bool, u64)> {
    let b = b.filter(|b| b.ended.is_none())?;
    Some((b.live, b.recording, now_secs.saturating_sub(b.created)))
}

/// El logo se decodifica una sola vez, no en cada repintado.
fn logo_image() -> Arc<gpui::Image> {
    static LOGO: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../assets/branding/logo.png").to_vec()))).clone()
}

/// La barra de título mueve la ventana al arrastrar; los controles que viven en ella no deben iniciar ese arrastre
/// (en Wayland el movimiento se traga el clic).
fn no_drag(d: Div) -> Div {
    d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl Studio {
    /// Barra superior: marca, formato del programa y estado de la sesión con su acción principal.
    pub fn topbar(&self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let session = session_summary(self.snapshot.as_ref().and_then(|s| s.broadcast.as_ref()), now);
        let secs = session.map(|s| s.2).unwrap_or(0);
        let format_btn = |label: &'static str, f: OutputFormat, cx: &mut Context<Self>| {
            let b = Button::new(SharedString::from(format!("fmt-top-{label}"))).small().label(label);
            (if self.format == f { b.primary() } else { b.ghost() }).on_click(cx.listener(move |t, _, _, cx| {
                t.format = f;
                t.preview = None;
                cx.notify();
            }))
        };
        let mut right = h_flex().gap_2().items_center().child(Button::new("top-invite").ghost().small().icon(Icon::new(Ic::Link)).label("Invitar").tooltip("Crear un enlace de invitación y copiarlo").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.create_invitation(cx))));
        match session {
            Some((live, rec, _)) => {
                if live {
                    right = right.child(badge(t, Tone::Live, format!("EN VIVO · {}", clock(secs))));
                }
                if rec {
                    right = right.child(badge(t, Tone::Rec, if live { "GRABANDO".to_string() } else { format!("GRABANDO · {}", clock(secs)) }));
                }
                right = right.child(Button::new("top-stop").danger().small().icon(Icon::new(Ic::Stop)).label("Detener").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Stop, cx))));
            }
            None => {
                right = right
                    .child(Button::new("top-rec").outline().small().icon(Icon::new(Ic::Rec)).label("Grabar").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Record, cx))))
                    .child(Button::new("top-live").primary().small().icon(Icon::new(Ic::Radio)).label("Iniciar directo").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Live, cx))));
            }
        }
        h_flex()
            .flex_1()
            .px_1()
            .gap_4()
            .items_center()
            .child(h_flex().gap_2().items_center().child(gpui::img(logo_image()).w(px(26.)).h(px(26.))).child(div().font_semibold().child("StreamHive")))
            .child(no_drag(h_flex().gap_1().p_0p5().rounded_md().bg(t.raised).child(format_btn("Horizontal", OutputFormat::Landscape, cx)).child(format_btn("Vertical", OutputFormat::Portrait, cx))))
            .child(div().flex_1())
            .child(no_drag(right))
    }

    /// Barra lateral: icono sobre etiqueta; la sección activa lleva una marca de acento.
    pub fn rail(&self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let waiting = self.snapshot.as_ref().map(|s| s.participants.iter().filter(|p| p.status == "waiting").count()).unwrap_or(0);
        let item = |id: &'static str, label: &'static str, icon: Icon, section: Section, badge_n: usize, on_click: Box<dyn Fn(&mut Studio, &mut Window, &mut Context<Studio>)>, cx: &mut Context<Self>| {
            let active = self.section == section;
            let mut cell = v_flex()
                .id(id)
                .relative()
                .w_full()
                .h(px(60.))
                .items_center()
                .justify_center()
                .gap_1()
                .cursor_pointer()
                .text_color(if active { t.text } else { t.muted })
                .when(active, |d| d.bg(t.raised))
                .hover(|d| d.bg(t.raised).text_color(t.text))
                .child(icon.size_5())
                .child(div().text_size(px(11.)).child(label))
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.error = None;
                    on_click(s, w, cx);
                    cx.notify();
                }));
            if active {
                cell = cell.child(div().absolute().left_0().top(px(10.)).bottom(px(10.)).w(px(3.)).rounded_r_md().bg(t.accent));
            }
            if badge_n > 0 {
                cell = cell.child(div().absolute().top(px(6.)).right(px(14.)).min_w(px(16.)).h(px(16.)).px_1().rounded_full().bg(t.live).text_color(gpui::white()).text_size(px(10.)).font_semibold().flex().items_center().justify_center().child(badge_n.to_string()));
            }
            cell
        };
        let go = |section: Section| -> Box<dyn Fn(&mut Studio, &mut Window, &mut Context<Studio>)> { Box::new(move |s, _, _| s.section = section) };
        v_flex()
            .w(px(88.))
            .h_full()
            .flex_none()
            .py_2()
            .bg(t.surface)
            .border_r_1()
            .border_color(t.border)
            .child(item("nav-studio", "Estudio", Icon::new(IconName::LayoutDashboard), Section::Studio, 0, go(Section::Studio), cx))
            .child(item("nav-scenes", "Escenas", Icon::new(Ic::Layers), Section::Scenes, 0, go(Section::Scenes), cx))
            .child(item("nav-dest", "Destinos", Icon::new(Ic::Radio), Section::Destinations, 0, go(Section::Destinations), cx))
            .child(item("nav-slates", "Pantallas", Icon::new(Ic::Tv), Section::Slates, 0, Box::new(|s, w, cx| s.open_slate(s.slate_form.kind, w, cx)), cx))
            .child(item("nav-rec", "Grabaciones", Icon::new(Ic::Drive), Section::Recordings, 0, go(Section::Recordings), cx))
            .child(item("nav-inv", "Invitados", Icon::new(Ic::Users), Section::Invitations, waiting, go(Section::Invitations), cx))
            .child(item("nav-chat", "Chat", Icon::new(Ic::Message), Section::Chat, 0, go(Section::Chat), cx))
            .child(div().flex_1())
            .child(item("nav-settings", "Ajustes", Icon::new(IconName::Settings), Section::Settings, 0, Box::new(|s, w, cx| s.open_settings(w, cx)), cx))
    }

    /// Barra de estado: conexión, medios y recursos del equipo.
    pub fn statusbar(&self, t: &Tokens) -> Div {
        let (tone, text) = if self.offline { (Tone::Danger, "Sin conexión con el servidor") } else { (Tone::Ok, "Conectado") };
        let media = match (&self.live, &self.media_error) {
            (Some(_), None) => "Medios en vivo".to_string(),
            (Some(_), Some(e)) | (None, Some(e)) => format!("Medios: {e}"),
            (None, None) => "Conectando los medios…".to_string(),
        };
        let machine = match self.settings.resources.as_ref() {
            Some(r) if r["ready"].as_bool() == Some(true) => {
                let s = &r["sample"];
                format!("CPU {:.0} % · RAM {:.0} % · disco libre {}", s["cpu"].as_f64().unwrap_or(0.0), 100.0 * s["mem_used"].as_f64().unwrap_or(0.0) / s["mem_total"].as_f64().unwrap_or(1.0).max(1.0), format_bytes(s["disk_free"].as_u64().unwrap_or(0)))
            }
            _ => String::new(),
        };
        let compositor = self.compositor_status.lock().unwrap().clone();
        h_flex()
            .h(px(28.))
            .px_3()
            .gap_4()
            .items_center()
            .flex_none()
            .bg(t.surface)
            .border_t_1()
            .border_color(t.border)
            .text_size(px(12.))
            .text_color(t.muted)
            .child(h_flex().gap_1p5().items_center().child(dot(t, tone)).child(text))
            .child(div().child(media))
            .children(compositor.map(|e| div().text_color(t.danger).child(e)))
            .child(div().flex_1())
            .child(div().child(machine))
            .child(div().child(format!("v{}", env!("CARGO_PKG_VERSION"))))
    }

    /// Avisos flotantes arriba a la derecha: llegadas a la sala de espera y errores.
    pub fn toasts(&self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let mut col = v_flex().absolute().top(px(60.)).right(px(16.)).w(px(340.)).gap_2();
        if self.screen == Screen::Main {
            for w in self.arrivals() {
                let (a, d) = (w.id.clone(), w.id.clone());
                let initial: String = w.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                col = col.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .p_3()
                        .rounded(px(10.))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.accent)
                        .shadow_lg()
                        .child(div().w(px(34.)).h(px(34.)).rounded_full().bg(t.raised).flex().items_center().justify_center().font_semibold().child(initial))
                        .child(v_flex().flex_1().child(div().font_semibold().child(w.name.clone())).child(div().text_sm().text_color(t.muted).child("quiere entrar")))
                        .child(Button::new(SharedString::from(format!("al-adm-{}", w.id))).primary().small().label("Admitir").on_click(cx.listener(move |t, _, _, cx| {
                            t.participant(a.clone(), ParticipantAction::Admit, cx);
                            t.dismiss_arrival(a.clone(), cx);
                        })))
                        .child(Button::new(SharedString::from(format!("al-ok-{}", w.id))).ghost().small().icon(Icon::new(IconName::Close)).on_click(cx.listener(move |t, _, _, cx| t.dismiss_arrival(d.clone(), cx)))),
                );
            }
        }
        if let Some(n) = self.notice.clone() {
            col = col.child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .p_3()
                    .rounded(px(10.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.ok)
                    .shadow_lg()
                    .child(div().text_color(t.ok).child(Icon::new(IconName::Check).size_5()))
                    .child(div().flex_1().text_sm().child(n))
                    .child(Button::new("notice-close").ghost().small().icon(Icon::new(IconName::Close)).on_click(cx.listener(|t, _, _, cx| {
                        t.notice = None;
                        cx.notify();
                    }))),
            );
        }
        if let Some(e) = self.error.clone() {
            col = col.child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .p_3()
                    .rounded(px(10.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.danger)
                    .shadow_lg()
                    .child(div().text_color(t.danger).child(Icon::new(IconName::TriangleAlert).size_5()))
                    .child(div().flex_1().text_sm().child(e))
                    .child(Button::new("toast-close").ghost().small().icon(Icon::new(IconName::Close)).on_click(cx.listener(|t, _, _, cx| {
                        t.error = None;
                        cx.notify();
                    }))),
            );
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::session_summary;
    use streamhive_client::BroadcastView;

    fn view(live: bool, recording: bool, ended: Option<u64>) -> BroadcastView {
        BroadcastView { id: "b".into(), status: "live".into(), created: 1000, ended, error: None, live, recording, destination_statuses: Default::default() }
    }

    #[test]
    fn session_summary_reports_live_recording_and_elapsed_time() {
        assert_eq!(session_summary(None, 2000), None);
        assert_eq!(session_summary(Some(&view(true, false, None)), 1090), Some((true, false, 90)));
        assert_eq!(session_summary(Some(&view(false, true, None)), 1000), Some((false, true, 0)));
        assert_eq!(session_summary(Some(&view(true, true, Some(1500))), 2000), None, "una sesión terminada no cuenta");
        assert_eq!(session_summary(Some(&view(true, false, None)), 500), Some((true, false, 0)), "un reloj adelantado no da tiempo negativo");
    }
}
