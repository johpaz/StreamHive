//! Pantalla de Ajustes: perfil, cupos, carpeta de grabaciones y monitor de recursos.
use super::*;
use gpui::prelude::FluentBuilder as _;
use crate::capture;
use streamhive_core::chat::format_bytes;
use streamhive_core::model::Profile;

#[derive(Default)]
pub struct SettingsData {
    /// `GET /settings/recordings`: ruta, si es la predeterminada, si se puede cambiar, si está en uso.
    pub location: Option<Value>,
    /// `GET /resources`: muestra de CPU/RAM/disco, nivel y consejos.
    pub resources: Option<Value>,
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

impl Studio {
    /// Copia el perfil guardado a los campos al abrir la sección (los campos necesitan la ventana).
    /// Elección de cámara y micrófono; se aplica al encender de nuevo (el cambio se aplica al volver a encenderlos).
    fn devices_card(&self, cx: &mut Context<Self>) -> Div {
        let mut card = Self::card("Cámara y micrófono");
        let cams = capture::cameras();
        let mut row = h_flex().gap_2().flex_wrap();
        if cams.is_empty() {
            row = row.child(div().text_sm().opacity(0.7).child("No se detectó ninguna cámara"));
        }
        for (i, name) in cams {
            let on = self.cam_choice == Some(i);
            let b = Button::new(SharedString::from(format!("cam-{i}"))).small().label(format!("{name} ({i})"));
            row = row.child(if on { b.primary() } else { b.outline() }.on_click(cx.listener(move |t, _, _, cx| {
                t.cam_choice = Some(i);
                cx.notify();
            })));
        }
        card = card.child(div().text_sm().child("Cámara")).child(row);
        let mut row = h_flex().gap_2().flex_wrap();
        let mics = capture::microphones();
        if mics.is_empty() {
            row = row.child(div().text_sm().opacity(0.7).child("No se detectó ningún micrófono"));
        }
        for (n, name) in mics.into_iter().enumerate() {
            let on = self.mic_choice.as_deref() == Some(name.as_str());
            let pick = name.clone();
            let b = Button::new(SharedString::from(format!("mic-{n}"))).small().label(name);
            row = row.child(if on { b.primary() } else { b.outline() }.on_click(cx.listener(move |t, _, _, cx| {
                t.mic_choice = Some(pick.clone());
                cx.notify();
            })));
        }
        card = card.child(div().text_sm().child("Micrófono")).child(row);
        // Fondo de la cámara: se aplica al instante, con la cámara encendida o no.
        let mut fx = h_flex().gap_2().flex_wrap();
        let options: Vec<(String, String)> = [("off".to_string(), "Sin efecto".to_string()), ("blur".to_string(), "Desenfoque".to_string())].into_iter().chain(crate::effects::BACKGROUNDS.iter().map(|b| (b.0.to_string(), b.1.to_string()))).collect();
        for (key, label) in options {
            let on = self.effect_choice == key;
            let pick = key.clone();
            let b = Button::new(SharedString::from(format!("fx-{key}"))).small().label(label);
            fx = fx.child(if on { b.primary() } else { b.outline() }.on_click(cx.listener(move |t, _, _, cx| {
                t.effect_choice = pick.clone();
                let effect = crate::effects::effect_for(&pick);
                *t.effect.lock().unwrap() = effect;
                cx.notify();
            })));
        }
        card.child(div().text_sm().child("Fondo de la cámara")).child(fx).child(div().text_xs().opacity(0.7).child("Segmenta a la persona en tu equipo; no sube nada a ningún servicio."))
            .child(div().text_xs().opacity(0.7).child("El cambio se aplica la próxima vez que enciendas el dispositivo."))
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.section = Section::Settings;
        self.error = None;
        if let Some(p) = self.snapshot.as_ref().and_then(|s| s.profile.clone()) {
            self.profile_name.update(cx, |s, cx| s.set_value(p.name, window, cx));
            self.profile_studio.update(cx, |s, cx| s.set_value(p.studio, window, cx));
            self.profile_title.update(cx, |s, cx| s.set_value(p.title, window, cx));
        }
        self.reload_settings(cx);
        cx.notify();
    }

    /// Recarga carpeta y recursos sin tocar `busy` ni `error`.
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) {
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let r = net::run(async move { Ok::<_, Error>((c.recordings_location().await?, c.resources().await?)) }).await;
            this.update(cx, |t, cx| {
                if let Some(Ok((location, resources))) = r {
                    t.settings.location = Some(location);
                    t.settings.resources = Some(resources);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Mientras Ajustes está abierto, actualiza los recursos cada 3 s.
    /// Cada segundo repinta el cronómetro de la sesión; cada 3 s pide los recursos del equipo (barra de
    /// estado) y, con Ajustes abierto, también la carpeta de grabaciones.
    pub fn poll_settings(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                tick += 1;
                let open = this.update(cx, |t, cx| {
                    if tick % 3 == 1 {
                        t.reload_settings(cx);
                    }
                    if t.snapshot.as_ref().and_then(|s| s.broadcast.as_ref()).is_some_and(|b| b.ended.is_none()) {
                        cx.notify();
                    }
                });
                if open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn save_profile(&mut self, cx: &mut Context<Self>) {
        let p = Profile { name: self.profile_name.read(cx).value().to_string(), studio: self.profile_studio.read(cx).value().to_string(), title: self.profile_title.read(cx).value().to_string() };
        let c = self.c();
        self.call(cx, async move { c.update_profile(&p).await }, |_, _, _| {});
    }

    pub fn change_limits(&mut self, on_screen: i32, admitted: i32, cx: &mut Context<Self>) {
        let Some(l) = self.snapshot.as_ref().and_then(|s| s.limits.clone()) else { return };
        let on = (l.on_screen as i32 + on_screen).clamp(1, 6) as u32;
        let adm = (l.admitted as i32 + admitted).clamp(0, l.max_admitted as i32) as u32;
        let c = self.c();
        self.call(cx, async move { c.set_limits(on, adm).await.map(|_| ()) }, |_, _, _| {});
    }

    pub fn set_recordings_path(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.set_recordings_location(path.as_deref()).await }, |t, v, cx| {
            t.settings.location = Some(v);
            cx.notify();
        });
    }

    fn card(title: &str) -> Div {
        v_flex().gap_2().p_4().border_1().border_color(rgba(0x88888866)).rounded_md().w_full().child(div().font_semibold().child(title.to_owned()))
    }

    /// Cómo se conectan los invitados: solo este equipo o también la red local (HTTPS con certificado propio).
    fn guests_card(&self, cx: &mut Context<Self>) -> Div {
        let t = crate::theme::Tokens::get(cx);
        let wanted = crate::launcher::lan_enabled();
        let ip = crate::launcher::lan_ip();
        let active = self.lan_origin.clone();
        let mut card = Self::card("Invitados desde otros equipos");
        card = card.child(div().text_sm().text_color(t.muted).child("Por defecto los enlaces solo funcionan en este equipo. Activa la red local para que invitados conectados al mismo wifi o cable puedan entrar: la app abre una dirección HTTPS propia (los navegadores no dan cámara ni micrófono sin HTTPS)."));
        card = card.child(h_flex().gap_3().items_center().child(Switch::new("lan-switch").checked(wanted).on_click(cx.listener(|t, v: &bool, _, cx| {
            if let Err(e) = crate::launcher::set_lan_enabled(*v) {
                t.error = Some(format!("No se pudo guardar el ajuste: {e}"));
            }
            cx.notify();
        }))).child("Permitir invitados en mi red local"));
        match (&active, wanted, ip) {
            (Some(o), true, _) => {
                card = card
                    .child(div().text_color(t.ok).child(format!("Activo: los enlaces salen como {o}/join/…")))
                    .child(div().text_sm().text_color(t.muted).child("La primera vez, el navegador del invitado avisará de que el certificado no es de confianza: debe pulsar «Avanzado» y continuar, o instalar el certificado desde la dirección /ca.pem."))
                    .child(h_flex().child(Button::new("copy-ca").outline().small().label("Copiar dirección del certificado").on_click({
                        let ca = format!("{o}/ca.pem");
                        cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(ca.clone())))
                    })));
            }
            (None, true, None) => card = card.child(div().text_color(t.warn).child("No se detecta ninguna red local: conéctate al wifi o al cable y reinicia la app.")),
            (None, true, Some(ip)) => card = card.child(div().text_color(t.warn).child(format!("Se activará al reiniciar la app, con la dirección https://{ip}:{}.", crate::launcher::LAN_TLS_PORT))),
            (Some(_), false, _) => card = card.child(div().text_color(t.warn).child("Se desactivará al reiniciar la app.")),
            (None, false, _) => card = card.child(div().text_sm().text_color(t.muted).child("Desactivado: solo este equipo.")),
        }
        card.child(div().text_sm().text_color(t.muted).child("Fuera de tu red (internet) hace falta publicar la app con un túnel HTTPS; la app no lo instala."))
    }

    pub fn settings_view(&self, cx: &mut Context<Self>) -> Div {
        let profile = Self::card("Tu perfil")
            .child(Input::new(&self.profile_name))
            .child(Input::new(&self.profile_studio))
            .child(Input::new(&self.profile_title))
            .child(h_flex().child(Button::new("profile-save").primary().small().label("Guardar perfil").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.save_profile(cx)))));

        let limits = match self.snapshot.as_ref().and_then(|s| s.limits.clone()) {
            None => Self::card("Cupos"),
            Some(l) => {
                let stepper = |id: &'static str, label: &str, value: usize, on: bool, cx: &mut Context<Self>| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().child(label.to_owned()))
                        .child(Button::new(SharedString::from(format!("{id}-minus"))).outline().small().label("−").on_click(cx.listener(move |t, _, _, cx| if on { t.change_limits(-1, 0, cx) } else { t.change_limits(0, -1, cx) })))
                        .child(div().w(px(28.)).flex().justify_center().child(value.to_string()))
                        .child(Button::new(SharedString::from(format!("{id}-plus"))).outline().small().label("+").on_click(cx.listener(move |t, _, _, cx| if on { t.change_limits(1, 0, cx) } else { t.change_limits(0, 1, cx) })))
                };
                Self::card("Cupos")
                    .child(stepper("cap-screen", "Personas en pantalla (1–6)", l.on_screen, true, cx))
                    .child(stepper("cap-room", &format!("Invitados admitidos (máx. {})", l.max_admitted), l.admitted, false, cx))
            }
        };

        let mut rec = Self::card("Carpeta de grabaciones");
        if let Some(loc) = &self.settings.location {
            let editable = loc["editable"].as_bool().unwrap_or(false);
            let locked = loc["locked"].as_bool().unwrap_or(false);
            rec = rec.child(div().text_sm().child(loc["path"].as_str().unwrap_or("").to_owned()));
            rec = rec.child(div().text_xs().opacity(0.7).child(match (loc["is_default"].as_bool().unwrap_or(true), loc["free_bytes"].as_u64()) {
                (d, Some(f)) => format!("{} · {} libres", if d { "Carpeta predeterminada" } else { "Carpeta propia" }, gb(f)),
                (d, None) => (if d { "Carpeta predeterminada" } else { "Carpeta propia" }).to_owned(),
            }));
            if locked {
                rec = rec.child(div().text_xs().child("No se puede cambiar mientras se graba."));
            } else if !editable {
                rec = rec.child(div().text_xs().child("Este motor fija la carpeta al iniciar."));
            } else {
                let reset = loc["is_default"].as_bool() == Some(false);
                rec = rec
                    .child(Input::new(&self.rec_path))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("rec-set").primary().small().label("Usar esta carpeta").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| {
                                let p = t.rec_path.read(cx).value().trim().to_owned();
                                t.set_recordings_path((!p.is_empty()).then_some(p), cx);
                            })))
                            .child(Button::new("rec-reset").outline().small().label("Volver a la predeterminada").disabled(!reset || self.busy).on_click(cx.listener(|t, _, _, cx| t.set_recordings_path(None, cx)))),
                    );
            }
        }

        let mut res = Self::card("Recursos del equipo");
        match self.settings.resources.as_ref() {
            Some(r) if r["ready"].as_bool() == Some(true) => {
                let s = &r["sample"];
                let level = r["advice"]["level"].as_str().unwrap_or("ok");
                let (text, color) = match level {
                    "critical" => ("Sobrecargado", 0xc53030),
                    "warn" => ("Cerca del límite", 0xb7791f),
                    _ => ("Todo bien", 0x2f855a),
                };
                res = res
                    .child(div().font_semibold().text_color(rgb(color)).child(text))
                    .child(div().text_sm().child(r["advice"]["tip"].as_str().unwrap_or("").to_owned()))
                    .child(div().text_sm().child(format!(
                        "CPU {:.0} % · RAM {} de {} · disco libre {}",
                        s["cpu"].as_f64().unwrap_or(0.0),
                        gb(s["mem_used"].as_u64().unwrap_or(0)),
                        gb(s["mem_total"].as_u64().unwrap_or(0)),
                        format_bytes(s["disk_free"].as_u64().unwrap_or(0))
                    )));
                for reason in r["advice"]["reasons"].as_array().into_iter().flatten() {
                    res = res.child(div().text_sm().child(format!("• {}", reason.as_str().unwrap_or(""))));
                }
            }
            Some(_) => res = res.child(div().text_sm().opacity(0.7).child("Midiendo…")),
            None => res = res.child(div().text_sm().opacity(0.7).child("Cargando…")),
        }

        let t = crate::theme::Tokens::get(cx);
        let tabs = ["Perfil y cupos", "Cámara y micrófono", "Grabación", "Equipo", "Invitados", "Apariencia"];
        let mut nav = v_flex().w(px(190.)).flex_none().gap_1();
        for (i, name) in tabs.iter().enumerate() {
            let on = self.settings_tab == i;
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("set-tab-{i}")))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(if on { t.text } else { t.muted })
                    .when(on, |d| d.bg(t.raised).font_semibold())
                    .hover(|d| d.bg(t.raised))
                    .child(*name)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.settings_tab = i;
                        cx.notify();
                    })),
            );
        }
        let body = match self.settings_tab {
            0 => v_flex().gap_4().child(profile).child(limits),
            1 => v_flex().gap_4().child(self.devices_card(cx)),
            2 => v_flex().gap_4().child(rec),
            3 => v_flex().gap_4().child(res),
            4 => v_flex().gap_4().child(self.guests_card(cx)),
            _ => {
                let cur = *cx.global::<crate::theme::Pref>();
                let mut row = h_flex().gap_2();
                for (p, label) in [(crate::theme::Pref::System, "Según el sistema"), (crate::theme::Pref::Light, "Claro"), (crate::theme::Pref::Dark, "Oscuro")] {
                    let b = Button::new(SharedString::from(format!("theme-{}", p.key()))).small().label(label);
                    row = row.child((if cur == p { b.primary() } else { b.outline() }).on_click(cx.listener(move |_, _, w, cx| crate::theme::set_pref(p, w, cx))));
                }
                v_flex().gap_4().child(Self::card("Tema").child(row))
            }
        };
        v_flex().gap_4().w_full().child(div().text_xl().font_semibold().child("Ajustes")).child(h_flex().gap_6().items_start().child(nav).child(body.flex_1().max_w(px(680.))))
    }
}
