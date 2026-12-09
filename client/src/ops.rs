//! Operaciones del estudio (equivalen a las llamadas de `api()` en `frontend/src`).
//! Todas exigen sesión de administrador, salvo que se indique otra cosa.
use crate::{Client, Error, Result};
use reqwest::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::path::Path;
use streamhive_core::chat::{ChatAttachment, ChatMessage, ChatPage, CHAT_FILE_MAX};
use streamhive_model::{ActiveSlate, Asset, OutputFormat, Profile, Scene, Slate, SlateKind};

/// Qué compositor debe abrirse para la emisión activa (`/desktop/renderer`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RendererTarget {
    /// `landscape` o `portrait`.
    pub format: String,
    /// Ruta `/render?render_token=…&ingest=1&format=…`; de ahí sale el token del compositor.
    pub url: String,
}
impl RendererTarget {
    pub fn render_token(&self) -> Option<String> {
        url::Url::parse(&format!("http://localhost{}", self.url)).ok()?.query_pairs().find(|(k, _)| k == "render_token").map(|(_, v)| v.into_owned())
    }
}
#[derive(Deserialize)]
struct RenderersReply {
    #[serde(default)]
    renderers: Vec<RendererTarget>,
}

/// Lo que el compositor necesita para pintar un cuadro (`/renderer/state`).
#[derive(Clone, Debug, Deserialize)]
pub struct RenderState {
    pub program: streamhive_model::Program,
    #[serde(default)]
    pub assets: Vec<streamhive_model::Asset>,
    pub server_time_ms: u64,
    #[serde(default)]
    pub slates: streamhive_model::Slates,
    #[serde(default)]
    pub active_slate: Option<streamhive_model::ActiveSlate>,
    #[serde(default)]
    pub names: std::collections::BTreeMap<String, String>,
}

/// Permiso para entrar a la sala de medios (LiveKit).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RoomToken {
    pub token: String,
    /// URL de señalización que ve el cliente del navegador (`/lk` en el origen del estudio).
    pub url: String,
}
/// Invitación creada: `url` solo se ve en este momento (el servidor guarda únicamente su hash).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct NewInvitation {
    pub id: String,
    pub url: String,
    pub expires: u64,
    #[serde(default)]
    pub ca_url: Option<String>,
}
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct InvitationItem {
    pub id: String,
    pub expires: u64,
    pub revoked: bool,
}
/// Acciones sobre un participante.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticipantAction {
    Admit,
    Wait,
    Remove,
    Mute,
}
impl ParticipantAction {
    fn name(self) -> &'static str {
        match self {
            Self::Admit => "admit",
            Self::Wait => "wait",
            Self::Remove => "remove",
            Self::Mute => "mute",
        }
    }
}
/// Destino nuevo. Con una plataforma conocida basta `platform` y `key`; `url` solo hace falta en
/// las que no tienen servidor fijo y en `custom`.
#[derive(Clone, Debug, Serialize, Default)]
pub struct NewDestination {
    pub platform: String,
    pub key: String,
    pub format: OutputFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct DestinationPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<OutputFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}
/// Búsqueda en el historial del chat. Sin `session_id` el servidor usa la conversación vigente.
#[derive(Clone, Debug, Serialize, Default)]
pub struct ChatQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
}

impl Client {
    async fn call<T: DeserializeOwned>(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<T> {
        let mut r = self.http.request(method, self.url(path)?).query(query);
        if let Some(b) = body {
            r = r.json(b);
        }
        Ok(Self::check(r.send().await?).await?.json().await?)
    }
    async fn post_ok(&self, path: &str, query: &[(&str, String)]) -> Result<()> {
        self.call::<Value>(Method::POST, path, query, None).await.map(|_| ())
    }

    // --- Emisión y grabación ---
    /// Inicia el directo (y la grabación si `record`). Devuelve la respuesta del servidor tal cual.
    pub async fn start_broadcast(&self, record: bool) -> Result<Value> {
        self.call(Method::POST, "/api/v1/broadcast/start", &[("record", record.to_string())], None).await
    }
    /// Termina el directo; con `all` también la grabación y el resto de servicios de la sesión.
    pub async fn stop_broadcast(&self, all: bool) -> Result<()> {
        self.post_ok("/api/v1/broadcast/stop", &[("all", all.to_string())]).await
    }
    /// Reintenta los destinos caídos, o solo uno.
    pub async fn retry_broadcast(&self, destination_id: Option<&str>) -> Result<()> {
        let q: Vec<_> = destination_id.map(|d| ("destination_id", d.to_string())).into_iter().collect();
        self.post_ok("/api/v1/broadcast/retry", &q).await
    }
    pub async fn start_recording(&self) -> Result<Value> {
        self.call(Method::POST, "/api/v1/recording/start", &[], None).await
    }
    pub async fn stop_recording(&self) -> Result<()> {
        self.post_ok("/api/v1/recording/stop", &[]).await
    }
    /// Lista las grabaciones (más recientes primero). Sin tipo propio: cada elemento trae `location`.
    pub async fn recordings(&self) -> Result<Vec<Value>> {
        self.call(Method::GET, "/api/v1/recordings", &[], None).await
    }
    pub async fn delete_recording(&self, id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/v1/recordings/{}", enc(id)), &[], None).await.map(|_| ())
    }

    // --- Escenas ---
    pub async fn save_scene(&self, name: &str, format: OutputFormat) -> Result<Scene> {
        self.call(Method::POST, "/api/v1/scenes", &[], Some(&json!({ "name": name, "format": format }))).await
    }
    /// Sustituye el contenido de la escena por el programa actual de su formato.
    pub async fn update_scene(&self, id: &str) -> Result<Scene> {
        self.call(Method::PUT, &format!("/api/v1/scenes/{}", enc(id)), &[], None).await
    }
    pub async fn activate_scene(&self, id: &str) -> Result<Value> {
        self.call(Method::POST, &format!("/api/v1/scenes/{}/activate", enc(id)), &[], None).await
    }
    pub async fn delete_scene(&self, id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/v1/scenes/{}", enc(id)), &[], None).await.map(|_| ())
    }

    // --- Destinos ---
    /// Lista completa con los presets de plataforma. Se deja como JSON: la UI lo lee por campos.
    pub async fn destinations(&self) -> Result<Value> {
        self.call(Method::GET, "/api/v1/destinations", &[], None).await
    }
    pub async fn add_destination(&self, d: &NewDestination) -> Result<Value> {
        self.call(Method::POST, "/api/v1/destinations", &[], Some(&json!(d))).await
    }
    pub async fn update_destination(&self, id: &str, patch: &DestinationPatch) -> Result<Value> {
        self.call(Method::PATCH, &format!("/api/v1/destinations/{}", enc(id)), &[], Some(&json!(patch))).await
    }
    pub async fn delete_destination(&self, id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/v1/destinations/{}", enc(id)), &[], None).await.map(|_| ())
    }

    // --- Invitaciones y participantes ---
    pub async fn create_invitation(&self) -> Result<NewInvitation> {
        self.call(Method::POST, "/api/v1/invitations", &[], None).await
    }
    pub async fn invitations(&self) -> Result<Vec<InvitationItem>> {
        self.call(Method::GET, "/api/v1/invitations", &[], None).await
    }
    pub async fn revoke_invitation(&self, id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/v1/invitations/{}", enc(id)), &[], None).await.map(|_| ())
    }
    pub async fn participant_action(&self, id: &str, action: ParticipantAction) -> Result<Value> {
        self.call(Method::POST, &format!("/api/v1/participants/{}", enc(id)), &[], Some(&json!({ "action": action.name() }))).await
    }
    /// Retira a todos los invitados.
    pub async fn clear_participants(&self) -> Result<()> {
        self.post_ok("/api/v1/participants/clear", &[]).await
    }
    /// Cupos: personas en pantalla (1–6) e invitados admitidos.
    pub async fn set_limits(&self, on_screen: u32, admitted: u32) -> Result<Value> {
        self.call(Method::PUT, "/api/v1/settings/limits", &[], Some(&json!({ "on_screen": on_screen, "admitted": admitted }))).await
    }

    // --- Pantallas (inicio, pausa, fin) ---
    pub async fn update_slate(&self, kind: SlateKind, slate: &Slate) -> Result<Slate> {
        self.call(Method::PUT, &format!("/api/v1/slates/{}", slate_name(kind)), &[], Some(&json!(slate))).await
    }
    pub async fn show_slate(&self, kind: SlateKind) -> Result<ActiveSlate> {
        self.call(Method::POST, &format!("/api/v1/slates/{}/show", slate_name(kind)), &[], None).await
    }
    pub async fn hide_slate(&self) -> Result<()> {
        self.post_ok("/api/v1/slates/hide", &[]).await
    }

    // --- Chat ---
    pub async fn chat_history(&self, q: &ChatQuery) -> Result<ChatPage> {
        let mut query = Vec::new();
        if let Some(s) = &q.session_id {
            query.push(("session_id", s.clone()));
        }
        if let Some(a) = q.after {
            query.push(("after", a.to_string()));
        }
        if let Some(b) = q.before {
            query.push(("before", b.to_string()));
        }
        self.call(Method::GET, "/api/v1/chat/messages", &query, None).await
    }
    /// `client_message_id` debe ser un UUID, único por mensaje: reenviar el mismo devuelve el mensaje
    /// ya guardado en vez de duplicarlo (así un reintento tras un corte de red es seguro).
    pub async fn send_chat(&self, session_id: &str, client_message_id: &str, text: &str, attachment_id: Option<&str>) -> Result<ChatMessage> {
        let mut body = json!({ "session_id": session_id, "client_message_id": client_message_id, "text": text });
        if let Some(a) = attachment_id {
            body["attachment_id"] = json!(a);
        }
        self.call(Method::POST, "/api/v1/chat/messages", &[], Some(&body)).await
    }
    pub async fn delete_chat_message(&self, id: &str, session_id: &str) -> Result<Value> {
        self.call(Method::DELETE, &format!("/api/v1/chat/messages/{}", enc(id)), &[("session_id", session_id.to_string())], None).await
    }
    /// Cierra la conversación vigente y abre otra.
    pub async fn rotate_chat(&self, session_id: &str) -> Result<Value> {
        self.call(Method::POST, "/api/v1/chat/conversation", &[], Some(&json!({ "session_id": session_id }))).await
    }

    /// Sube un archivo al chat (hasta 25 MB). El adjunto se envía luego con [`Client::send_chat`].
    pub async fn upload_chat_file(&self, session_id: &str, name: &str, bytes: Vec<u8>) -> Result<ChatAttachment> {
        if bytes.is_empty() {
            return Err(Error::Api { status: 400, message: "El archivo está vacío".into() });
        }
        if bytes.len() as u64 > CHAT_FILE_MAX {
            return Err(Error::Api { status: 413, message: "Cada archivo puede pesar hasta 25 MB".into() });
        }
        let r = self
            .http
            .post(self.url("/api/v1/chat/files")?)
            .query(&[("session_id", session_id)])
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .header("X-File-Name", b64(name))
            .body(bytes)
            .send()
            .await?;
        Ok(Self::check(r).await?.json().await?)
    }
    /// Descarga un adjunto del chat.
    pub async fn download_chat_file(&self, id: &str, session_id: &str) -> Result<Vec<u8>> {
        let r = self.http.get(self.url(&format!("/api/v1/chat/files/{}", enc(id)))?).query(&[("session_id", session_id)]).send().await?;
        Ok(Self::check(r).await?.bytes().await?.to_vec())
    }

    // --- Biblioteca de archivos ---
    pub async fn assets(&self) -> Result<Vec<Asset>> {
        self.call(Method::GET, "/api/v1/assets", &[], None).await
    }
    /// Sube una imagen, video o audio a la biblioteca leyéndolo del disco por partes (no entra
    /// entero en memoria). `mime` debe ser uno de los que admite el servidor.
    pub async fn upload_asset(&self, path: &Path, mime: &str) -> Result<Asset> {
        use futures_util::stream;
        use tokio::io::AsyncReadExt;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| Error::Api { status: 400, message: "Nombre de archivo inválido".into() })?;
        let file = tokio::fs::File::open(path).await.map_err(io)?;
        let len = file.metadata().await.map_err(io)?.len();
        let body = reqwest::Body::wrap_stream(stream::unfold(file, |mut f| async move {
            let mut buf = vec![0u8; 64 * 1024];
            match f.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok::<_, std::io::Error>(buf), f))
                }
                Err(e) => Some((Err(e), f)),
            }
        }));
        let r = self
            .http
            .post(self.url("/api/v1/assets")?)
            .header(reqwest::header::CONTENT_TYPE, mime)
            .header(reqwest::header::CONTENT_LENGTH, len)
            .header("X-File-Name", b64(name))
            .timeout(std::time::Duration::from_secs(3600)) // un video de 500 MB no cabe en los 20 s generales
            .body(body)
            .send()
            .await?;
        Ok(Self::check(r).await?.json().await?)
    }
    pub async fn download_asset(&self, id: &str) -> Result<Vec<u8>> {
        let r = self.http.get(self.url(&format!("/api/v1/assets/{}", enc(id)))?).timeout(std::time::Duration::from_secs(600)).send().await?;
        Ok(Self::check(r).await?.bytes().await?.to_vec())
    }
    pub async fn delete_asset(&self, id: &str) -> Result<()> {
        self.call::<Value>(Method::DELETE, &format!("/api/v1/assets/{}", enc(id)), &[], None).await.map(|_| ())
    }

    // --- Ajustes ---
    /// Nombre, estudio y cargo con los que se presenta el anfitrión. Devuelve el perfil ya normalizado.
    pub async fn update_profile(&self, profile: &Profile) -> Result<Profile> {
        self.call(Method::PUT, "/api/v1/profile", &[], Some(&json!(profile))).await
    }
    /// Uso de CPU/memoria/codificador. `{"ready": false}` mientras no hay muestra.
    pub async fn resources(&self) -> Result<Value> {
        self.call(Method::GET, "/api/v1/resources", &[], None).await
    }
    pub async fn recordings_location(&self) -> Result<Value> {
        self.call(Method::GET, "/api/v1/settings/recordings", &[], None).await
    }
    /// `None` vuelve a la carpeta predeterminada.
    pub async fn set_recordings_location(&self, path: Option<&str>) -> Result<Value> {
        self.call(Method::PUT, "/api/v1/settings/recordings", &[], Some(&json!({ "path": path }))).await
    }

    // --- Compositor ---
    /// Compositores que debe abrir el shell para la emisión activa (vacío si no hay ninguna).
    pub async fn renderers(&self) -> Result<Vec<RendererTarget>> {
        Ok(self.call::<RenderersReply>(Method::GET, "/api/v1/desktop/renderer", &[], None).await?.renderers)
    }
    pub async fn render_state(&self, token: &str, format: &str) -> Result<RenderState> {
        self.call(Method::GET, "/api/v1/renderer/state", &[("render_token", token.to_string()), ("format", format.to_string())], None).await
    }
    /// Confirma que el compositor ya pinta la revisión `revision` del programa.
    pub async fn render_ack(&self, token: &str, revision: u64, format: &str) -> Result<()> {
        let r = self.http.post(self.url("/api/v1/renderer/ack")?).bearer_auth(token).json(&json!({"revision": revision, "format": format, "screen_missing": false})).send().await?;
        Self::check(r).await.map(|_| ())
    }
    /// URL (ws) y cabeceras para enviar el WebM del programa a `/ingest`.
    pub fn ingest_url(&self, token: &str, format: &str) -> Result<url::Url> {
        let mut u = self.url("/api/v1/ingest")?;
        let scheme = if u.scheme() == "https" { "wss" } else { "ws" };
        let _ = u.set_scheme(scheme); // http(s) → ws(s) siempre es válido
        u.query_pairs_mut().append_pair("render_token", token).append_pair("format", format);
        Ok(u)
    }

    // --- Medios ---
    /// Token de sala para esta sesión: el administrador entra como `host`, un invitado admitido con
    /// su identidad. El invitado no admitido recibe 403.
    pub async fn room_token(&self) -> Result<RoomToken> {
        self.call(Method::POST, "/api/v1/token", &[], None).await
    }

    // --- Cuenta ---
    /// Entrada de la app de escritorio sin clave: canjea el token aleatorio (≥ 32 caracteres) que
    /// el proceso principal entregó al backend que lanzó (`DESKTOP_AUTOLOGIN_TOKEN`). El servidor
    /// la rechaza si no hay token configurado (modo servidor, Docker o LAN).
    pub async fn desktop_enter(&self, token: &str) -> Result<()> {
        let r = self.http.get(self.url("/api/v1/desktop/enter")?).query(&[("token", token)]).send().await?;
        Self::check(r).await.map(|_| ())
    }

    pub async fn logout(&self) -> Result<()> {
        self.post_ok("/api/v1/logout", &[]).await
    }
}

fn slate_name(kind: SlateKind) -> &'static str {
    match kind {
        SlateKind::Start => "start",
        SlateKind::Pause => "pause",
        SlateKind::End => "end",
    }
}
/// Escapa un id para ponerlo en un segmento de ruta.
fn enc(s: &str) -> String {
    streamhive_core::composition::encode_uri_component(s)
}

fn b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}
fn io(e: std::io::Error) -> Error {
    Error::Api { status: 0, message: format!("No se pudo leer el archivo: {e}") }
}
