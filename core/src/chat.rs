//! Chat del estudio (`frontend/src/chat.ts`): tipos, mezcla de mensajes, enlaces y tamaños.
use crate::composition::encode_uri_component;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatSize {
    Reduced,
    Medium,
    Full,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SenderRole {
    Admin,
    Guest,
    Waiting,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ChatAttachment {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage {
    pub id: String,
    pub conversation_id: String,
    pub sender_id: String,
    pub sender_name: String,
    pub sender_role: SenderRole,
    pub text: String,
    pub created_at: u64,
    pub deleted: bool,
    pub client_message_id: String,
    pub sequence: i64,
    #[serde(default)]
    pub attachment: Option<ChatAttachment>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ChatEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: ChatMessage,
    pub sequence: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ChatPage {
    pub conversation_id: String,
    pub messages: Vec<ChatMessage>,
    pub events: Vec<ChatEvent>,
    #[serde(default)]
    pub viewer_id: Option<String>,
    #[serde(default)]
    pub can_reset: Option<bool>,
    pub cursor: i64,
    pub has_more: bool,
    pub next_before: Option<i64>,
}

/// Mezcla mensajes por id y los deja en el orden del servidor. Una respuesta tardía de un POST
/// nunca devuelve el texto que un moderador ya borró.
pub fn merge_messages(previous: &[ChatMessage], incoming: &[ChatMessage]) -> Vec<ChatMessage> {
    // Como un `Map` de JavaScript: una clave repetida conserva su primera posición y el último valor.
    let mut order: Vec<ChatMessage> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    fn put(order: &mut Vec<ChatMessage>, index: &mut HashMap<String, usize>, m: ChatMessage) {
        match index.get(&m.id) {
            Some(&i) => order[i] = m,
            None => {
                index.insert(m.id.clone(), order.len());
                order.push(m);
            }
        }
    }
    for m in previous {
        put(&mut order, &mut index, m.clone());
    }
    for m in incoming {
        let was_deleted = index.get(&m.id).is_some_and(|&i| order[i].deleted);
        let m = if was_deleted { ChatMessage { deleted: true, text: String::new(), ..m.clone() } } else { m.clone() };
        put(&mut order, &mut index, m);
    }
    order.sort_by_key(|m| m.sequence); // estable, como `Array.prototype.sort`
    order
}

/// Tipos que admite el servidor para adjuntar al chat.
pub const CHAT_FILE_ACCEPT: &str = ".pdf,.png,.jpg,.jpeg,.webp,.txt,.csv,.md,.docx,.xlsx,.pptx,.odt,.ods,.odp,.zip";
pub const CHAT_FILE_MAX: u64 = 25 * 1024 * 1024;

pub fn chat_file_path(id: &str, conversation: &str) -> String {
    format!("/api/v1/chat/files/{}?session_id={}", encode_uri_component(id), encode_uri_component(conversation))
}

/// Tamaño legible: `900 B`, `2 KB`, `1,5 MB`, `25 MB`. Redondea a mitades hacia arriba, como JavaScript.
pub fn format_bytes(n: u64) -> String {
    const MB: u128 = 1024 * 1024;
    if n < 1024 {
        return format!("{n} B");
    }
    if n < MB as u64 {
        return format!("{} KB", (n + 512) / 1024);
    }
    let n = n as u128;
    if n < 10 * MB {
        let tenths = (n * 10 + MB / 2) / MB; // round-half-up exacto, como `toFixed(1)`
        format!("{},{} MB", tenths / 10, tenths % 10)
    } else {
        format!("{} MB", (n + MB / 2) / MB)
    }
}

pub fn is_chat_image(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPart {
    pub text: String,
    pub href: Option<String>,
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
/// `\s` de JavaScript (difiere de `char::is_whitespace` en U+0085 y U+FEFF).
fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// Parte el texto en trozos y enlaces http(s); el resto queda como texto.
pub fn link_parts(text: &str) -> Vec<LinkPart> {
    let mut parts = Vec::new();
    let mut last = 0usize;
    let mut at = 0usize;
    let lower = text.to_ascii_lowercase(); // misma longitud en bytes: los índices valen para `text`
    while at < text.len() {
        let rest = &lower[at..];
        let scheme = if rest.starts_with("https://") { 8 } else if rest.starts_with("http://") { 7 } else { 0 };
        let boundary = text[..at].chars().next_back().is_none_or(|p| !word_char(p));
        if scheme == 0 || !boundary || at + scheme >= text.len() {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let body = &text[at + scheme..];
        let stop = body.find(|c: char| js_space(c) || matches!(c, '<' | '>' | '"')).unwrap_or(body.len());
        if stop == 0 {
            // `[^\s<>"]+` exige al menos un carácter tras `://`.
            at += scheme;
            continue;
        }
        let end = at + scheme + stop;
        let mut url = &text[at..end];
        let count = |u: &str, c: char| u.chars().filter(|&x| x == c).count();
        while let Some(l) = url.chars().next_back() {
            let punct = matches!(l, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '»');
            if !punct || (l == ')' && count(url, '(') >= count(url, ')')) {
                break;
            }
            url = &url[..url.len() - l.len_utf8()];
        }
        let href = url::Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| u.to_string());
        if let Some(href) = href {
            if at > last {
                parts.push(LinkPart { text: text[last..at].into(), href: None });
            }
            parts.push(LinkPart { text: url.into(), href: Some(href) });
            last = at + url.len();
        }
        at = end; // la búsqueda sigue tras la coincidencia completa, no tras el enlace recortado
    }
    if last < text.len() {
        parts.push(LinkPart { text: text[last..].into(), href: None });
    }
    parts
}
