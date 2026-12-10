//! Editor de las pantallas de inicio, pausa y fin. La vista previa usa la lógica de
//! `streamhive-core` (tinta legible, tamaño del texto, formato del temporizador).
use super::*;
use streamhive_core::{
    color::ink_for,
    model::{LogoPosition, Slate, SlateStyle},
    slate::fitted_size,
};

pub struct SlateForm {
    pub kind: SlateKind,
    /// Copia editable; los textos viven en los campos y se recogen al guardar.
    pub draft: Option<Slate>,
    pub title: Entity<InputState>,
    pub subtitle: Entity<InputState>,
    pub brand: Entity<InputState>,
    pub timer: Entity<InputState>,
    pub timer_label: Entity<InputState>,
    pub done: Entity<InputState>,
    pub accent: Entity<InputState>,
    pub background: Entity<InputState>,
}

impl SlateForm {
    pub fn new(window: &mut Window, cx: &mut Context<Studio>) -> Self {
        let mut field = |hint: &str| {
            let e = cx.new(|cx| InputState::new(window, cx).placeholder(hint.to_owned()));
            // La vista previa lee los campos: hay que repintar al escribir.
            cx.subscribe(&e, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            e
        };
        Self {
            kind: SlateKind::Start,
            draft: None,
            title: field("Título"),
            subtitle: field("Subtítulo (opcional)"),
            brand: field("Línea de marca, p. ej. el canal (opcional)"),
            timer: field("Temporizador en segundos (0 = sin temporizador)"),
            timer_label: field("Texto sobre el temporizador (opcional)"),
            done: field("Texto al llegar a cero (opcional)"),
            accent: field("#b9ee79"),
            background: field("#101923"),
        }
    }
}

impl Studio {
    /// Carga la pantalla `kind` del estudio en el editor.
    pub fn open_slate(&mut self, kind: SlateKind, window: &mut Window, cx: &mut Context<Self>) {
        self.section = Section::Slates;
        self.error = None;
        let Some(s) = self.snapshot.as_ref().map(|s| match kind {
            SlateKind::Start => s.slates.start.clone(),
            SlateKind::Pause => s.slates.pause.clone(),
            SlateKind::End => s.slates.end.clone(),
        }) else {
            return cx.notify();
        };
        let f = &self.slate_form;
        let set = |e: &Entity<InputState>, v: String, window: &mut Window, cx: &mut Context<Self>| e.update(cx, |i, cx| i.set_value(v, window, cx));
        set(&f.title, s.title.clone(), window, cx);
        set(&f.subtitle, s.subtitle.clone(), window, cx);
        set(&f.brand, s.brand_line.clone(), window, cx);
        set(&f.timer, s.timer_seconds.to_string(), window, cx);
        set(&f.timer_label, s.timer_label.clone(), window, cx);
        set(&f.done, s.done_label.clone(), window, cx);
        set(&f.accent, s.accent.clone(), window, cx);
        set(&f.background, s.background.clone(), window, cx);
        self.slate_form.kind = kind;
        self.slate_form.draft = Some(s);
        cx.notify();
    }

    /// Junta el borrador con lo escrito en los campos.
    fn collect_slate(&self, cx: &mut Context<Self>) -> Result<Slate, String> {
        let f = &self.slate_form;
        let mut s = f.draft.clone().ok_or("No hay pantalla cargada")?;
        let text = |e: &Entity<InputState>, cx: &mut Context<Self>| e.read(cx).value().trim().to_owned();
        s.title = text(&f.title, cx);
        s.subtitle = text(&f.subtitle, cx);
        s.brand_line = text(&f.brand, cx);
        s.timer_label = text(&f.timer_label, cx);
        s.done_label = text(&f.done, cx);
        s.accent = text(&f.accent, cx);
        s.background = text(&f.background, cx);
        let t = text(&f.timer, cx);
        s.timer_seconds = if t.is_empty() { 0 } else { t.parse().map_err(|_| "El temporizador son segundos, un número entero".to_string())? };
        Ok(s)
    }

    pub fn save_slate(&mut self, cx: &mut Context<Self>) {
        let slate = match self.collect_slate(cx) {
            Ok(s) => s,
            Err(e) => {
                self.error = Some(e);
                return cx.notify();
            }
        };
        let (c, kind) = (self.c(), self.slate_form.kind);
        self.call(cx, async move { c.update_slate(kind, &slate).await }, |_, _, _| {});
    }

    fn edit_draft(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Slate)) {
        if let Some(d) = self.slate_form.draft.as_mut() {
            f(d);
        }
        cx.notify();
    }

    /// Fila de botones para elegir un archivo de la biblioteca (o ninguno).
    fn asset_picker(&self, id: &'static str, kind: &'static str, current: Option<String>, cx: &mut Context<Self>, set: fn(&mut Slate, Option<String>)) -> Div {
        let assets: Vec<_> = self.snapshot.iter().flat_map(|s| s.assets.iter()).filter(|a| a.kind == kind).collect();
        let mut row = h_flex().gap_2().flex_wrap().child({
            let b = Button::new(SharedString::from(format!("{id}-none"))).small().label("Ninguno");
            (if current.is_none() { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.edit_draft(cx, |d| set(d, None))))
        });
        for a in assets {
            let aid = a.id.clone();
            let b = Button::new(SharedString::from(format!("{id}-{}", a.id))).small().label(a.name.clone());
            row = row.child((if current.as_deref() == Some(a.id.as_str()) { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| {
                let aid = aid.clone();
                t.edit_draft(cx, move |d| set(d, Some(aid)))
            })));
        }
        row
    }

    fn slate_preview(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.slate_form;
        let bg_text = f.background.read(cx).value().to_string();
        let c = hex_to_rgb(&bg_text);
        let bg = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        let ink = rgb(u32::from_str_radix(&ink_for(&bg_text)[1..], 16).unwrap_or(0xffffff));
        let a = hex_to_rgb(&f.accent.read(cx).value());
        let accent = rgb(((a[0] as u32) << 16) | ((a[1] as u32) << 8) | a[2] as u32);
        let title = f.title.read(cx).value().to_string();
        let subtitle = f.subtitle.read(cx).value().to_string();
        let brand = f.brand.read(cx).value().to_string();
        let timer: u32 = f.timer.read(cx).value().trim().parse().unwrap_or(0);
        // Mismo tamaño de texto que el compositor: un título largo se reduce para caber en una línea.
        // `fitted_size` es un porcentaje del ancho del lienzo; la vista previa mide 480 px.
        let title_size = fitted_size(&title, 6.0) * 4.8;
        v_flex()
            .w(px(480.))
            .h(px(270.))
            .bg(rgb(bg))
            .rounded_md()
            .border_1()
            .border_color(rgba(0x88888888))
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(ink)
            .children((!brand.is_empty()).then(|| div().text_sm().text_color(accent).child(brand)))
            .child(div().whitespace_nowrap().text_size(px(title_size.clamp(8.0, 60.0) as f32)).font_semibold().child(if title.is_empty() { "Título".into() } else { title }))
            .child(div().h(px(3.)).w(px(60.)).bg(accent))
            .children((!subtitle.is_empty()).then(|| div().text_sm().child(subtitle)))
            .children((timer > 0).then(|| div().text_size(px(32.)).font_semibold().child(format_countdown(timer as f64))))
    }

    pub fn slates_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(d) = self.slate_form.draft.clone() else { return v_flex().child("Cargando pantallas…") };
        let kind = self.slate_form.kind;
        let tabs = h_flex().gap_2().children([SlateKind::Start, SlateKind::Pause, SlateKind::End].map(|k| {
            let b = Button::new(SharedString::from(format!("tab-{}", slate_name(k)))).small().label(slate_name(k));
            (if k == kind { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, w, cx| t.open_slate(k, w, cx)))
        }));
        let styles = h_flex().gap_2().flex_wrap().children([(SlateStyle::Colmena, "Colmena"), (SlateStyle::Aurora, "Aurora"), (SlateStyle::Lineas, "Líneas"), (SlateStyle::Liso, "Liso")].map(|(s, label)| {
            let b = Button::new(SharedString::from(format!("style-{label}"))).small().label(label);
            (if d.style == s { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.edit_draft(cx, |d| d.style = s)))
        }));
        let logo_pos = h_flex().gap_2().children([(LogoPosition::Top, "Arriba"), (LogoPosition::Corner, "En la esquina")].map(|(p, label)| {
            let b = Button::new(SharedString::from(format!("logo-{label}"))).small().label(label);
            (if d.logo_position == p { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.edit_draft(cx, |d| d.logo_position = p)))
        }));
        let toggle = |id: &'static str, label: &'static str, on: bool, set: fn(&mut Slate, bool), cx: &mut Context<Self>| {
            h_flex().gap_3().items_center().child(Switch::new(id).checked(on).on_click(cx.listener(move |t, v: &bool, _, cx| {
                let v = *v;
                t.edit_draft(cx, move |d| set(d, v))
            }))).child(label)
        };
        let f = &self.slate_form;
        let volume = (d.music_volume * 100.0).round() as i32;
        let t = crate::theme::Tokens::get(cx);
        let texts = v_flex()
            .gap_2()
            .child(Input::new(&f.title))
            .child(Input::new(&f.subtitle))
            .child(Input::new(&f.brand))
            .child(Input::new(&f.timer))
            .child(Input::new(&f.timer_label))
            .child(Input::new(&f.done))
            .child(h_flex().gap_2().child(div().flex_1().child(Input::new(&f.accent))).child(div().flex_1().child(Input::new(&f.background))));
        let look = v_flex()
            .gap_2()
            .child(crate::ui::heading(&t, "Diseño del fondo"))
            .child(styles)
            .child(crate::ui::heading(&t, "Imagen de fondo"))
            .child(self.asset_picker("bg", "image", d.background_asset.clone(), cx, |d, v| d.background_asset = v))
            .child(crate::ui::heading(&t, "Logo propio de la pantalla"))
            .child(self.asset_picker("logo", "image", d.logo_asset.clone(), cx, |d, v| d.logo_asset = v))
            .child(logo_pos)
            .child(crate::ui::heading(&t, "Música"))
            .child(self.asset_picker("music", "audio", d.music_asset.clone(), cx, |d, v| d.music_asset = v))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(format!("Volumen de la música: {volume} %")))
                    .child(Button::new("vol-minus").outline().small().label("−").on_click(cx.listener(|t, _, _, cx| t.edit_draft(cx, |d| d.music_volume = (d.music_volume - 0.1).max(0.0)))))
                    .child(Button::new("vol-plus").outline().small().label("+").on_click(cx.listener(|t, _, _, cx| t.edit_draft(cx, |d| d.music_volume = (d.music_volume + 0.1).min(1.0))))),
            )
            .child(toggle("t-logo", "Mostrar el logo del programa", d.show_logo, |d, v| d.show_logo = v, cx))
            .child(toggle("t-auto", "Al terminar el temporizador, continuar solo (el fin cierra la sesión)", d.auto_on_timer_end, |d, v| d.auto_on_timer_end = v, cx))
            .child(toggle("t-golive", "Mostrar al iniciar el directo", d.show_on_go_live, |d, v| d.show_on_go_live = v, cx));
        v_flex()
            .gap_4()
            .w_full()
            .child(h_flex().gap_4().items_center().child(div().text_xl().font_semibold().child("Pantallas de inicio, pausa y fin")).child(tabs).child(div().flex_1()).child(Button::new("slate-save").primary().label("Guardar pantalla").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.save_slate(cx)))))
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(crate::ui::panel(&t, "Textos", div(), texts).w(px(320.)).flex_none())
                    .child(crate::ui::panel(&t, "Vista previa", div(), v_flex().gap_1().child(self.slate_preview(cx)).child(div().text_xs().text_color(t.muted).child("Aproximada: el fondo generado (colmena, aurora…) se pinta al emitir"))).flex_none())
                    .child(crate::ui::panel(&t, "Apariencia", div(), look).flex_1().min_w(px(280.))),
            )
    }
}
