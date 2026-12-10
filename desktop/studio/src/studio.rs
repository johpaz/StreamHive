//! Pantalla de Estudio: visor (modo directo o vista previa + programa) y los paneles de Escenas, Fuentes,
//! Mezclador de audio y Controles, como en OBS. El modo estudio es solo del cliente: lo que se edita
//! afecta a `preview` y no sale al aire hasta "Pasar al aire" (un `set_program` con esa vista previa).
use super::*;
use crate::assets::Ic;
use crate::sources::{sources_for, Source, SourceKind};
use crate::theme::Tokens;
use crate::ui::{badge, empty_state, icon_btn, panel, Tone};
use gpui::prelude::FluentBuilder as _;
use gpui_component::{Icon, IconName};
use streamhive_core::scene_summary::same_look;

/// Orden de los fondos de cámara al pulsar el botón de efecto.
fn next_effect(current: &str) -> String {
    let mut order: Vec<String> = vec!["off".into(), "blur".into()];
    order.extend(crate::effects::BACKGROUNDS.iter().map(|b| b.0.to_string()));
    let i = order.iter().position(|x| x == current).unwrap_or(0);
    order[(i + 1) % order.len()].clone()
}

fn effect_label(key: &str) -> String {
    match key {
        "off" => "Sin efecto".into(),
        "blur" => "Desenfoque".into(),
        id => crate::effects::BACKGROUNDS.iter().find(|b| b.0 == id).map(|b| b.1.to_string()).unwrap_or_else(|| "Sin efecto".into()),
    }
}

/// Volumen del contenido en pasos de 10 %, dentro de 0–1.
pub fn step_volume(v: f64, delta: i32) -> f64 {
    (((v * 10.0).round() as i32 + delta).clamp(0, 10) as f64) / 10.0
}

impl Studio {
    /// El programa sobre el que se edita: la vista previa en modo estudio, el programa al aire si no.
    pub fn working_program(&self) -> Option<Program> {
        if self.studio_mode { self.preview.clone().or_else(|| self.program()) } else { self.program() }
    }

    pub fn toggle_studio_mode(&mut self, cx: &mut Context<Self>) {
        crate::trace::log(format!("modo estudio: pulsado (antes {})", self.studio_mode));
        self.studio_mode = !self.studio_mode;
        self.preview = None;
        cx.notify();
    }

    /// Vuelve la vista previa a una copia del programa al aire.
    pub fn discard_preview(&mut self, cx: &mut Context<Self>) {
        self.preview = None;
        cx.notify();
    }

    /// Envía la vista previa al aire. La revisión es la del programa actual: si alguien lo cambió entretanto,
    /// el servidor responde con conflicto y se muestra el aviso.
    pub fn take_to_air(&mut self, cx: &mut Context<Self>) {
        let (Some(mut p), Some(live)) = (self.preview.clone(), self.program()) else { return };
        p.revision = live.revision;
        let (c, format) = (self.c(), self.format);
        self.call(cx, async move { c.set_program(format, &p).await }, |t, saved, cx| {
            t.preview = Some(saved);
            cx.notify();
        });
    }

    /// Activa una escena: al aire, o en la vista previa si está el modo estudio.
    pub fn activate_scene(&mut self, id: String, cx: &mut Context<Self>) {
        if self.studio_mode {
            let (Some(scene), Some(live)) = (self.snapshot.as_ref().and_then(|s| s.scenes.iter().find(|s| s.id == id)).cloned(), self.program()) else { return };
            let mut p = scene.program;
            p.revision = live.revision;
            self.preview = Some(p);
            cx.notify();
        } else {
            self.scene_op(id, SceneOp::Activate, cx);
        }
    }

    /// Un escenario con el programa dado: esquema de recuadros con el vídeo real de cada persona.
    fn viewer(&self, t: &Tokens, p: &Program, w: f32, title: &str, tone: Tone, caption: &str) -> Div {
        let portrait = self.format == OutputFormat::Portrait;
        let (w, h) = if portrait { (w * 0.5, w * 0.5 * 16.0 / 9.0) } else { (w, w * 9.0 / 16.0) };
        let c = hex_to_rgb(&p.background);
        let bg = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        let mut stage = div().relative().w(px(w)).h(px(h)).bg(rgb(bg)).rounded(px(6.)).overflow_hidden();
        for tile in stage::tiles(p, self.format) {
            let (label, fill) = match &tile.kind {
                TileKind::Camera(id) => (self.name_of(id), t.raised),
                TileKind::Content => ("Contenido".to_string(), t.raised),
            };
            let r = tile.rect;
            let key = match &tile.kind {
                TileKind::Camera(id) => Some(id.clone()),
                TileKind::Content => p.screen.as_ref().map(|id| live::screen_key(id)),
            };
            let stale = matches!(&tile.kind, TileKind::Camera(id) if self.last_frame.get(id).is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(3)));
            let video = key.and_then(|k| self.images.get(&k).cloned());
            stage = stage.child(
                div()
                    .absolute()
                    .left(px((r.left / 100.0 * w as f64) as f32))
                    .top(px((r.top / 100.0 * h as f64) as f32))
                    .w(px((r.width / 100.0 * w as f64) as f32))
                    .h(px((r.height / 100.0 * h as f64) as f32))
                    .bg(fill)
                    .rounded_sm()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(t.text)
                    .children(video.clone().map(|i| gpui::img(i).absolute().size_full().object_fit(ObjectFit::Cover)))
                    .children(stale.then(|| div().absolute().size_full().bg(rgba(0x000000aa)).flex().items_center().justify_center().text_color(gpui::white()).child("Sin señal")))
                    .child(if video.is_some() { div().absolute().bottom_1().left_2().px_1().bg(rgba(0x000000a0)).text_color(gpui::white()).rounded_sm().child(label) } else { div().child(label) }),
            );
        }
        if p.identities.is_empty() && p.layout != Layout::Screen {
            stage = stage.flex().items_center().justify_center().text_color(t.muted).child("Sin personas en pantalla");
        }
        v_flex()
            .gap_1p5()
            .child(h_flex().gap_2().items_center().child(badge(t, tone, title.to_owned())).child(div().text_xs().text_color(t.muted).child(caption.to_owned())))
            .child(div().p_1().rounded(px(8.)).bg(t.canvas).border_1().border_color(if tone == Tone::Live { t.live } else { t.border }).child(stage))
    }

    fn composition_bar(&self, t: &Tokens, p: &Program, cx: &mut Context<Self>) -> Div {
        let seg = |id: String, label: &'static str, on: bool, cx: &mut Context<Self>, f: Box<dyn Fn(&mut Program)>| {
            let b = Button::new(SharedString::from(id)).small().label(label);
            (if on { b.primary() } else { b.ghost() }).on_click(cx.listener(move |t, _, _, cx| t.edit_program(cx, |p| f(p))))
        };
        let mut layouts = h_flex().gap_0p5().p_0p5().rounded_md().bg(t.raised);
        for (i, (layout, label)) in [(Layout::Grid, "Cuadrícula"), (Layout::Spotlight, "Protagonista"), (Layout::Featured, "Con acompañantes"), (Layout::Screen, "Contenido")].into_iter().enumerate() {
            let l = layout.clone();
            layouts = layouts.child(seg(format!("lay-{i}"), label, p.layout == layout, cx, Box::new(move |p| p.layout = l.clone())));
        }
        let mut row = h_flex().gap_3().items_center().flex_wrap().child(layouts);
        if p.layout == Layout::Screen {
            let mut modes = h_flex().gap_0p5().p_0p5().rounded_md().bg(t.raised);
            for (i, (mode, label)) in [(ContentMode::Side, "Al lado"), (ContentMode::Pip, "Imagen en imagen"), (ContentMode::Full, "Solo contenido")].into_iter().enumerate() {
                let m = mode.clone();
                modes = modes.child(seg(format!("mode-{i}"), label, p.content_mode == mode, cx, Box::new(move |p| p.content_mode = m.clone())));
            }
            row = row.child(modes);
        }
        let names = p.names;
        row.child(
            h_flex().gap_2().items_center().child(Switch::new("names-switch").checked(names).on_click(cx.listener(move |t, v: &bool, _, cx| {
                let v = *v;
                t.edit_program(cx, move |p| p.names = v)
            }))).child(div().text_sm().text_color(t.muted).child("Mostrar nombres")),
        )
    }

    fn scenes_dock(&self, t: &Tokens, live: &Program, cx: &mut Context<Self>) -> Div {
        let scenes: Vec<_> = self.snapshot.as_ref().map(|s| s.scenes.iter().filter(|sc| sc.format == self.format).cloned().collect()).unwrap_or_default();
        let mut list = v_flex().gap_1();
        for sc in &scenes {
            let on_air = same_look(&sc.program, live);
            let (a, u, d) = (sc.id.clone(), sc.id.clone(), sc.id.clone());
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("sc-{}", sc.id)))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(on_air, |d| d.bg(Tokens::tint(t.accent, 0.16)))
                    .hover(|d| d.bg(t.raised))
                    .on_click(cx.listener(move |t, _, _, cx| t.activate_scene(a.clone(), cx)))
                    .child(self.mini_scheme(t, &sc.program))
                    .child(div().flex_1().truncate().child(sc.name.clone()))
                    .children(on_air.then(|| div().text_color(t.accent).child(Icon::new(IconName::Check).size_4())))
                    .child(icon_btn(SharedString::from(format!("scu-{}", sc.id)), Icon::new(IconName::Replace), "Actualizar con el programa actual").on_click(cx.listener(move |t, _, _, cx| t.scene_op(u.clone(), SceneOp::Update, cx))))
                    .child(icon_btn(SharedString::from(format!("scd-{}", sc.id)), Icon::new(IconName::Delete), "Eliminar escena").on_click(cx.listener(move |t, _, _, cx| t.scene_op(d.clone(), SceneOp::Delete, cx)))),
            );
        }
        let body = if scenes.is_empty() { empty_state(t, Icon::new(Ic::Layers), "Sin escenas", "Guarda el programa actual con un nombre.") } else { list };
        let save = h_flex()
            .gap_2()
            .child(div().flex_1().min_w(px(80.)).child(Input::new(&self.scene_name)))
            .child(Button::new("scene-save").primary().small().icon(Icon::new(IconName::Plus)).tooltip("Guardar el programa actual como escena").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.save_scene(t.format, w, cx))));
        panel(t, "Escenas", div(), v_flex().gap_2().size_full().child(div().id("scenes-scroll").flex_1().min_h_0().overflow_y_scroll().child(body)).child(save))
    }

    /// Esquema diminuto de una composición (recuadros sin vídeo).
    pub fn mini_scheme(&self, t: &Tokens, p: &Program) -> Div {
        let (w, h) = if self.format == OutputFormat::Portrait { (22., 38.) } else { (54., 30.) };
        let mut d = div().relative().w(px(w)).h(px(h)).flex_none().rounded_sm().bg(t.canvas).overflow_hidden();
        for tile in stage::tiles(p, self.format) {
            let r = tile.rect;
            d = d.child(div().absolute().left(px((r.left / 100.0 * w as f64) as f32)).top(px((r.top / 100.0 * h as f64) as f32)).w(px((r.width / 100.0 * w as f64) as f32 - 1.0)).h(px((r.height / 100.0 * h as f64) as f32 - 1.0)).rounded_sm().bg(if tile.kind == TileKind::Content { t.muted } else { t.accent }));
        }
        d
    }

    fn sources_dock(&self, t: &Tokens, p: &Program, cx: &mut Context<Self>) -> Div {
        let Some(snap) = self.snapshot.as_ref() else { return panel(t, "Fuentes", div(), div()) };
        let sharing: Vec<String> = self.images.keys().filter_map(|k| k.strip_suffix("#screen").map(str::to_owned)).collect();
        let name = |id: &str| self.name_of(id);
        let sources = sources_for(p, &snap.participants, &self.name_of("host"), &sharing, &snap.assets, &name);
        let mut list = v_flex().gap_0p5();
        for s in sources {
            list = list.child(self.source_row(t, &s, cx));
        }
        panel(t, "Fuentes", Button::new("invite-src").ghost().small().icon(Icon::new(Ic::Link)).label("Invitar").tooltip("Crear un enlace de invitación y copiarlo").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.create_invitation(cx))), div().id("sources-scroll").size_full().overflow_y_scroll().child(list))
    }

    fn source_row(&self, t: &Tokens, s: &Source, cx: &mut Context<Self>) -> Div {
        let id = s.id.clone();
        let icon = match &s.kind {
            SourceKind::Person => Icon::new(Ic::Video),
            SourceKind::Screen => Icon::new(Ic::Monitor),
            SourceKind::Asset(k) if k == "video" => Icon::new(Ic::Film),
            SourceKind::Asset(k) if k == "audio" => Icon::new(Ic::Volume),
            SourceKind::Asset(_) => Icon::new(Ic::Image),
        };
        let mut row = h_flex().gap_1().items_center().px_1().py_0p5().rounded_md().hover(|d| d.bg(t.raised)).child(div().w(px(22.)).text_color(t.muted).child(icon.size_4())).child(div().flex_1().truncate().text_color(if s.waiting { t.muted } else { t.text }).child(format!("{}{}", s.name, if s.waiting { " · en espera" } else { "" })));
        if s.waiting {
            let a = id.clone();
            return row.child(Button::new(SharedString::from(format!("adm-{id}"))).primary().small().label("Admitir").on_click(cx.listener(move |t, _, _, cx| t.participant(a.clone(), ParticipantAction::Admit, cx))));
        }
        // Ojo: dentro o fuera del programa.
        let eye = {
            let (kind, i) = (s.kind.clone(), id.clone());
            icon_btn(SharedString::from(format!("eye-{id}-{:?}", s.kind)), Icon::new(if s.on_screen { IconName::Eye } else { IconName::EyeOff }), if s.on_screen { "Quitar del programa" } else { "Poner en el programa" }).on_click(cx.listener(move |t, _, _, cx| {
                let (kind, i) = (kind.clone(), i.clone());
                match kind {
                    SourceKind::Person => t.toggle_on_screen(i, cx),
                    SourceKind::Screen => t.edit_program(cx, move |p| {
                        if p.layout == Layout::Screen && p.screen.as_deref() == Some(i.as_str()) {
                            p.screen = None;
                        } else {
                            p.layout = Layout::Screen;
                            p.screen = Some(i);
                            p.media_asset = None;
                        }
                    }),
                    SourceKind::Asset(_) => t.edit_program(cx, move |p| {
                        if p.layout == Layout::Screen && p.media_asset.as_deref() == Some(i.as_str()) {
                            p.media_asset = None;
                        } else {
                            p.layout = Layout::Screen;
                            p.media_asset = Some(i);
                            p.screen = None;
                        }
                    }),
                }
            }))
        };
        row = row.child(eye);
        match &s.kind {
            SourceKind::Person => {
                let l = id.clone();
                row = row.child(icon_btn(SharedString::from(format!("lead-{id}")), Icon::new(if s.lead { IconName::Star } else { IconName::StarOff }), if s.lead { "Es el protagonista" } else { "Hacer protagonista" }).on_click(cx.listener(move |t, _, _, cx| t.make_lead(l.clone(), cx))));
                if id != "host" {
                    let (w, r) = (id.clone(), id.clone());
                    row = row
                        .child(icon_btn(SharedString::from(format!("wait-{id}")), Icon::new(IconName::Inbox), "Mandar a la sala de espera").on_click(cx.listener(move |t, _, _, cx| t.participant(w.clone(), ParticipantAction::Wait, cx))))
                        .child(icon_btn(SharedString::from(format!("rm-p-{id}")), Icon::new(IconName::Delete), "Retirar de la sala").on_click(cx.listener(move |t, _, _, cx| t.participant(r.clone(), ParticipantAction::Remove, cx))));
                }
            }
            SourceKind::Asset(k) if k == "video" || k == "audio" => {
                let playing = s.on_screen && self.working_program().is_some_and(|p| p.playback.playing);
                row = row.child(icon_btn(SharedString::from(format!("play-{id}")), Icon::new(if playing { Ic::Pause } else { Ic::Play }), if playing { "Pausar" } else { "Reproducir" }).disabled(!s.on_screen).on_click(cx.listener(move |t, _, _, cx| {
                    t.edit_program(cx, |p| p.playback.playing = !p.playback.playing);
                })));
            }
            _ => {}
        }
        row
    }

    fn mixer_dock(&self, t: &Tokens, p: &Program, cx: &mut Context<Self>) -> Div {
        let level = self.mic.as_ref().map(|m| m.level.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0).unwrap_or(0.0).clamp(0.0, 1.0);
        let meter = div().h(px(6.)).flex_1().rounded_full().bg(t.raised).child(div().h_full().w(relative(level)).rounded_full().bg(if level > 0.85 { t.danger } else { t.ok }));
        let mic_row = h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(90.)).text_sm().child("Tu micrófono"))
            .child(meter)
            .child(icon_btn("mix-mic", Icon::new(if self.mic.is_some() { Ic::Mic } else { Ic::MicOff }), if self.mic.is_some() { "Apagar el micrófono" } else { "Encender el micrófono" }).disabled(self.live.is_none() || self.media_busy).on_click(cx.listener(|t, _, _, cx| t.toggle_mic(cx))));
        let in_program = p.identities.iter().map(|id| self.name_of(id)).collect::<Vec<_>>();
        let on = p.microphones_enabled;
        let mut col = v_flex()
            .gap_3()
            .child(mic_row)
            .child(h_flex().gap_2().items_center().child(Switch::new("mics-switch").checked(on).on_click(cx.listener(|t, v: &bool, _, cx| {
                let v = *v;
                t.edit_program(cx, move |p| p.microphones_enabled = v)
            }))).child(div().text_sm().child("Se oyen los micrófonos del programa")))
            .child(div().text_xs().text_color(t.muted).child(if !on { "Silenciados en el programa".to_string() } else if in_program.is_empty() { "Nadie en pantalla".to_string() } else { format!("Se oye: {}", in_program.join(", ")) }));
        if p.layout == Layout::Screen && p.media_asset.is_some() {
            let v = p.playback.volume;
            col = col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(90.)).text_sm().child("Contenido"))
                    .child(icon_btn("vol-down", Icon::new(IconName::Minus), "Bajar el volumen").on_click(cx.listener(|t, _, _, cx| t.edit_program(cx, |p| p.playback.volume = step_volume(p.playback.volume, -1)))))
                    .child(div().w(px(44.)).text_center().child(format!("{:.0} %", v * 100.0)))
                    .child(icon_btn("vol-up", Icon::new(IconName::Plus), "Subir el volumen").on_click(cx.listener(|t, _, _, cx| t.edit_program(cx, |p| p.playback.volume = step_volume(p.playback.volume, 1))))),
            );
        }
        panel(t, "Mezclador de audio", div(), col)
    }

    fn controls_dock(&self, t: &Tokens, snap: &Snapshot, cx: &mut Context<Self>) -> Div {
        let session = snap.broadcast.as_ref().filter(|b| b.ended.is_none());
        let air = snap.active_slate.as_ref().map(|a| slate_name(a.kind));
        let mut slates = h_flex().gap_1().flex_wrap();
        for k in [SlateKind::Start, SlateKind::Pause, SlateKind::End] {
            let label = match k {
                SlateKind::Start => "Inicio",
                SlateKind::Pause => "Pausa",
                SlateKind::End => "Fin",
            };
            let b = Button::new(SharedString::from(format!("sl-{}", slate_name(k)))).small().label(label);
            slates = slates.child((if air == Some(slate_name(k)) { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.slate(Some(k), cx))));
        }
        slates = slates.child(Button::new("sl-hide").small().ghost().label("Ocultar").disabled(air.is_none()).on_click(cx.listener(|t, _, _, cx| t.slate(None, cx))));
        let studio_toggle = {
            let b = Button::new("studio-mode").small().icon(Icon::new(Ic::Columns)).label("Modo estudio").tooltip("Prepara cambios en la vista previa y pásalos al aire cuando quieras");
            (if self.studio_mode { b.primary() } else { b.outline() }).on_click(cx.listener(|t, _, _, cx| t.toggle_studio_mode(cx)))
        };
        let devices = h_flex()
            .gap_2()
            .flex_wrap()
            .child(Button::new("cam").small().outline().icon(Icon::new(if self.cam.is_some() { Ic::Video } else { Ic::VideoOff })).label(if self.cam.is_some() { "Cámara encendida" } else { "Cámara apagada" }).disabled(self.live.is_none() || self.media_busy).on_click(cx.listener(|t, _, _, cx| t.toggle_camera(cx))))
            .child(Button::new("fx").small().ghost().label(format!("Fondo: {}", effect_label(&self.effect_choice))).tooltip("Cambiar el fondo de la cámara").on_click(cx.listener(|t, _, _, cx| {
                let next = next_effect(&t.effect_choice);
                *t.effect.lock().unwrap() = crate::effects::effect_for(&next);
                t.effect_choice = next;
                cx.notify();
            })));
        let live_btn = match session {
            None => Button::new("go-live").primary().icon(Icon::new(Ic::Radio)).label("Iniciar directo").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Live, cx))),
            Some(_) => Button::new("go-stop").danger().icon(Icon::new(Ic::Stop)).label("Terminar").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Stop, cx))),
        };
        let session_live = session.is_some_and(|b| b.live);
        let mut dests = v_flex().gap_1();
        for r in self.rows.iter().filter(|r| (r.format == "portrait") == (self.format == OutputFormat::Portrait)) {
            let status = session.and_then(|b| b.destination_statuses.get(&r.id)).map(String::as_str);
            let (tone, text) = crate::destinations::destination_state(r.enabled, session_live, status);
            let id = r.id.clone();
            dests = dests.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(crate::ui::platform_logo(t, &r.platform, 26.))
                    .child(div().flex_1().truncate().text_sm().child(r.name.clone()))
                    .child(badge(t, tone, text))
                    .child(Switch::new(SharedString::from(format!("ctl-on-{}", r.id))).checked(r.enabled).on_click(cx.listener(move |t, v: &bool, _, cx| t.toggle(id.clone(), *v, cx)))),
            );
        }
        let dests_section = v_flex().gap_1().child(crate::ui::heading(t, "Transmitir a")).child(if self.rows.is_empty() { div().text_sm().text_color(t.muted).child("Sin destinos: añádelos en Destinos.") } else { dests });
        let body = v_flex()
            .gap_3()
            .child(dests_section)
            .child(h_flex().gap_2().child(live_btn).children(session.is_none().then(|| Button::new("go-rec").outline().icon(Icon::new(Ic::Rec)).label("Grabar").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.broadcast(Broadcast::Record, cx))))))
            .child(h_flex().gap_2().items_center().child(Self::probe("studio-mode-probe", studio_toggle)))
            .child(devices)
            .child(v_flex().gap_1().child(crate::ui::heading(t, "Pantallas")).child(slates));
        panel(t, "Controles", div(), div().id("controls-scroll").size_full().overflow_y_scroll().child(body))
    }

    /// Solo para pruebas: marca el botón para localizarlo en la ventana de prueba.
    #[cfg(test)]
    fn probe(name: &'static str, b: Button) -> Div {
        div().debug_selector(|| name.into()).child(b)
    }
    #[cfg(not(test))]
    fn probe(_: &'static str, b: Button) -> Div {
        div().child(b)
    }

    pub fn studio_view(&self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::get(cx);
        let (Some(live), Some(snap)) = (self.program(), self.snapshot.as_ref()) else { return v_flex().child("Cargando…") };
        let on_air = snap.broadcast.as_ref().is_some_and(|b| b.ended.is_none() && b.live);
        let media = match (&self.live, &self.media_error) {
            (Some(_), Some(e)) => format!("Medios: {e}"),
            (Some(_), None) => "Vídeo en vivo".to_string(),
            (None, Some(e)) => format!("Sin vídeo: {e}"),
            (None, None) => "Conectando los medios…".to_string(),
        };
        let work = self.working_program().unwrap_or_else(|| live.clone());
        let air_tone = if on_air { Tone::Live } else { Tone::Neutral };
        let viewers = if self.studio_mode {
            let differs = !same_look(&work, &live);
            h_flex()
                .gap_4()
                .items_center()
                .justify_center()
                .child(self.viewer(&t, &work, 400.0, "VISTA PREVIA", Tone::Ok, if differs { "cambios sin pasar al aire" } else { "igual que el programa" }))
                .child(
                    v_flex()
                        .gap_2()
                        .items_center()
                        .child(Button::new("take").primary().icon(Icon::new(Ic::Swap)).label("Pasar al aire").disabled(!differs || self.busy).on_click(cx.listener(|t, _, _, cx| t.take_to_air(cx))))
                        .child(Button::new("discard").ghost().small().label("Descartar").disabled(!differs).on_click(cx.listener(|t, _, _, cx| t.discard_preview(cx)))),
                )
                .child(self.viewer(&t, &live, 400.0, if on_air { "AL AIRE" } else { "PROGRAMA" }, air_tone, &media))
        } else {
            h_flex().justify_center().child(self.viewer(&t, &live, 560.0, if on_air { "AL AIRE" } else { "PROGRAMA" }, air_tone, &media))
        };
        let docks = h_flex()
            .gap_3()
            .h(px(300.))
            .child(self.scenes_dock(&t, &live, cx).flex_1().min_w_0().h_full())
            .child(self.sources_dock(&t, &work, cx).flex_1().min_w_0().h_full())
            .child(self.mixer_dock(&t, &work, cx).flex_1().min_w_0().h_full())
            .child(self.controls_dock(&t, snap, cx).flex_1().min_w_0().h_full());
        v_flex().gap_4().w_full().child(viewers).child(self.composition_bar(&t, &work, cx)).child(docks)
    }
}

#[cfg(test)]
mod tests {
    use super::{next_effect, step_volume};

    #[test]
    fn the_camera_effect_cycles_through_every_option_and_wraps() {
        let mut seen = vec!["off".to_string()];
        let mut cur = "off".to_string();
        for _ in 0..8 {
            cur = next_effect(&cur);
            seen.push(cur.clone());
        }
        assert_eq!(seen[1], "blur");
        assert_eq!(seen[2], "office-daylight");
        assert_eq!(seen[6], "off", "tras el último vuelve a «sin efecto»");
        assert_eq!(next_effect("desconocido"), "blur");
    }

    #[test]
    fn the_volume_moves_in_tenths_and_stays_within_zero_and_one() {
        assert_eq!(step_volume(0.5, 1), 0.6);
        assert_eq!(step_volume(1.0, 1), 1.0);
        assert_eq!(step_volume(0.0, -1), 0.0);
        assert_eq!(step_volume(0.34, 1), 0.4, "redondea al paso más cercano antes de subir");
    }
}
