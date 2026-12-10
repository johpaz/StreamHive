//! Pantalla de Chat: historial de la conversación vigente, envío, adjuntos, borrado y reinicio.
//! La lógica pura (mezcla de mensajes, enlaces, tamaños) viene de `streamhive-core`.
use super::*;
use streamhive_client::{ChatMessage, ChatQuery, merge_chat};
use streamhive_core::chat::{CHAT_FILE_MAX, is_chat_image, link_parts};

#[derive(Default)]
pub struct ChatState {
    pub conversation: Option<String>,
    pub messages: Vec<ChatMessage>,
    /// Vistas previas de los adjuntos de imagen por id (`None` mientras se descargan o si fallan).
    pub thumbs: std::collections::HashMap<String, Option<Arc<RenderImage>>>,
}

/// UUID v4: el servidor exige uno por mensaje y lo usa para no duplicar reintentos.
fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("sin aleatoriedad del sistema");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

impl Studio {
    /// Mezcla una página recibida; si la conversación cambió (reinicio), reemplaza la lista.
    fn absorb_chat(&mut self, conversation: String, incoming: Vec<ChatMessage>) {
        if self.chat.conversation.as_deref() != Some(conversation.as_str()) {
            self.chat.messages.clear();
        }
        self.chat.conversation = Some(conversation);
        self.chat.messages = merge_chat(&self.chat.messages, &incoming);
        self.chat_scroll.scroll_to_bottom();
    }

    /// Descarga las imágenes adjuntas que aún no tienen vista previa (una vez cada una).
    fn load_thumbs(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = self.chat.conversation.clone() else { return };
        let wanted: Vec<String> = self.chat.messages.iter().filter(|m| !m.deleted).filter_map(|m| m.attachment.as_ref()).filter(|a| is_chat_image(&a.mime) && !self.chat.thumbs.contains_key(&a.id)).map(|a| a.id.clone()).collect();
        for id in wanted {
            self.chat.thumbs.insert(id.clone(), None);
            let (c, conv, key) = (self.c(), conv.clone(), id.clone());
            cx.spawn(async move |this, cx| {
                let bytes = net::run(async move { c.download_chat_file(&id, &conv).await }).await;
                let Some(Ok(bytes)) = bytes else { return };
                let Ok(Some(frame)) = tokio::task::spawn_blocking(move || crate::compositor::decode_image(&bytes)).await else { return };
                let Some(buf) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else { return };
                let img = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
                this.update(cx, |t, cx| {
                    t.chat.thumbs.insert(key, Some(img));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Guarda un adjunto donde elija la persona.
    fn save_attachment(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(conv) = self.chat.conversation.clone() else { return };
        let dir = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else { return };
            let result = net::run(async move {
                let bytes = c.download_chat_file(&id, &conv).await?;
                tokio::fs::write(&path, bytes).await.map_err(|e| Error::Api { status: 0, message: format!("No se pudo guardar el archivo: {e}") })
            })
            .await;
            this.update(cx, |t, cx| {
                if let Some(Err(e)) = result {
                    t.error = Some(message(&e));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Pide el historial sin tocar `busy` ni `error` (lo disparan los eventos del servidor).
    pub fn reload_chat(&mut self, cx: &mut Context<Self>) {
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let r = net::run(async move { c.chat_history(&ChatQuery::default()).await }).await;
            this.update(cx, |t, cx| {
                if let Some(Ok(page)) = r {
                    t.absorb_chat(page.conversation_id, page.messages);
                    t.load_thumbs(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn send_chat_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.chat_input.read(cx).value().trim().to_owned();
        let Some(conversation) = self.chat.conversation.clone() else { return };
        if text.is_empty() {
            return;
        }
        let (c, input, handle) = (self.c(), self.chat_input.clone(), window.window_handle());
        let id = uuid_v4();
        self.call(cx, async move { Ok((conversation.clone(), c.send_chat(&conversation, &id, &text, None).await?)) }, move |t, (conv, msg), cx| {
            t.absorb_chat(conv, vec![msg]);
            cx.update_window(handle, |_, w, cx| input.update(cx, |s, cx| s.set_value("", w, cx))).ok();
        });
    }

    /// Elige un archivo, lo sube y lo envía como mensaje.
    pub fn attach_file(&mut self, cx: &mut Context<Self>) {
        let Some(conversation) = self.chat.conversation.clone() else { return };
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Adjuntar al chat".into()) });
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |t, cx| {
                t.busy = true;
                t.error = None;
                cx.notify();
            })
            .ok();
            let conv = conversation.clone();
            let result = net::run(async move {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("archivo").to_owned();
                let meta = tokio::fs::metadata(&path).await.map_err(|e| Error::Api { status: 0, message: format!("No se pudo leer el archivo: {e}") })?;
                if meta.len() > CHAT_FILE_MAX {
                    return Err(Error::Api { status: 413, message: "Cada archivo puede pesar hasta 25 MB".into() });
                }
                let bytes = tokio::fs::read(&path).await.map_err(|e| Error::Api { status: 0, message: format!("No se pudo leer el archivo: {e}") })?;
                let att = c.upload_chat_file(&conv, &name, bytes).await?;
                c.send_chat(&conv, &uuid_v4(), "", Some(&att.id)).await
            })
            .await;
            this.update(cx, |t, cx| {
                t.busy = false;
                match result {
                    Some(Ok(msg)) => {
                        t.absorb_chat(conversation, vec![msg]);
                        t.load_thumbs(cx);
                    }
                    Some(Err(e)) => t.error = Some(message(&e)),
                    None => t.error = Some("La subida se interrumpió".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn delete_chat(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(conv) = self.chat.conversation.clone() else { return };
        let c = self.c();
        self.call(cx, async move { c.delete_chat_message(&id, &conv).await }, |t, _, cx| t.reload_chat(cx));
    }

    pub fn new_conversation(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = self.chat.conversation.clone() else { return };
        let c = self.c();
        self.call(cx, async move { c.rotate_chat(&conv).await }, |t, _, cx| t.reload_chat(cx));
    }

    /// Un mensaje: texto con enlaces pulsables, o el adjunto, o el aviso de borrado.
    fn message_row(&self, m: &ChatMessage, cx: &mut Context<Self>) -> Div {
        let body: Div = if m.deleted {
            div().italic().opacity(0.6).child("Mensaje eliminado")
        } else {
            let mut col = v_flex().gap_1();
            if !m.text.is_empty() {
                let mut line = h_flex().flex_wrap();
                for (i, part) in link_parts(&m.text).into_iter().enumerate() {
                    line = line.child(match part.href {
                        Some(href) => div()
                            .id(SharedString::from(format!("lnk-{}-{i}", m.id)))
                            .text_color(rgb(0x5b9bd5))
                            .underline()
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&href)))
                            .child(part.text)
                            .into_any_element(),
                        None => div().child(part.text).into_any_element(),
                    });
                }
                col = col.child(line);
            }
            if let Some(a) = &m.attachment {
                let kind = if is_chat_image(&a.mime) { "Imagen" } else { "Archivo" };
                if let Some(Some(img)) = self.chat.thumbs.get(&a.id) {
                    col = col.child(gpui::img(img.clone()).max_h(px(240.)).max_w(px(360.)).rounded_md());
                }
                let (id, name) = (a.id.clone(), a.name.clone());
                col = col.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_sm().child(format!("Adjunto · {kind}: {} ({})", a.name, format_bytes(a.size))))
                        .child(Button::new(SharedString::from(format!("csave-{}", m.id))).ghost().small().label("Guardar").on_click(cx.listener(move |t, _, _, cx| t.save_attachment(id.clone(), name.clone(), cx)))),
                );
            }
            div().child(col)
        };
        let role = match m.sender_role {
            streamhive_core::chat::SenderRole::Admin => "anfitrión",
            streamhive_core::chat::SenderRole::Guest => "invitado",
            streamhive_core::chat::SenderRole::Waiting => "en espera",
        };
        let id = m.id.clone();
        h_flex()
            .gap_2()
            .items_start()
            .child(v_flex().flex_1().child(div().text_sm().opacity(0.7).child(format!("{} · {role}", m.sender_name))).child(body))
            .children((!m.deleted).then(|| Button::new(SharedString::from(format!("cdel-{}", m.id))).ghost().small().label("Borrar").on_click(cx.listener(move |t, _, _, cx| t.delete_chat(id.clone(), cx)))))
    }

    pub fn chat_view(&self, cx: &mut Context<Self>) -> Div {
        let list = self.chat.messages.iter().fold(v_flex().gap_3(), |col, m| col.child(self.message_row(m, cx)));
        v_flex()
            .gap_3()
            .w_full()
            .max_w(px(760.))
            .h_full()
            .child(
                h_flex()
                    .items_center()
                    .child(div().flex_1().text_xl().font_semibold().child("Chat"))
                    .child(Button::new("chat-new").outline().small().label("Nueva conversación").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.new_conversation(cx)))),
            )
            .child(
                div()
                    .id("chat-list")
                    .track_scroll(&self.chat_scroll)
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(rgba(0x88888866))
                    .rounded_md()
                    .p_3()
                    .child(if self.chat.messages.is_empty() { v_flex().child(div().opacity(0.6).child("Aún no hay mensajes.")) } else { list }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.chat_input)))
                    .child(Button::new("chat-attach").outline().label("Adjuntar").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.attach_file(cx))))
                    .child(Button::new("chat-send").primary().label("Enviar").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.send_chat_text(w, cx)))),
            )
    }
}
