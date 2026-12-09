//! Cliente del backend de StreamHive (REST + eventos por WebSocket) para clientes nativos.
//!
//! Contrato (ver `backend/src/main.rs`): `POST /api/v1/login` deja una cookie de sesión;
//! `GET /api/v1/studio` devuelve la instantánea completa; `GET /api/v1/events` es un WebSocket que
//! solo *avisa* ("refresh") de que hay cambios y cada cliente pide la instantánea; el programa lleva
//! una revisión monotónica y el servidor responde 409 si el cambio no es válido.
mod events;
mod ops;
pub use ops::*;
/// Mezcla de mensajes de chat (ver `streamhive_core::chat::merge_messages`).
pub use streamhive_core::chat::{ChatMessage, ChatPage, merge_messages as merge_chat};
mod types;

pub use events::{Event, EventStream};
pub use streamhive_model as model;
pub use types::*;

use reqwest::{StatusCode, cookie::Jar, header};
use std::sync::Arc;
use streamhive_model::{OutputFormat, Program};
use url::Url;

/// Errores del cliente. `Api` conserva el estado HTTP y el mensaje del servidor (en español).
#[derive(Debug)]
pub enum Error {
    /// El servidor respondió con un error: estado y mensaje.
    Api { status: u16, message: String },
    /// El servidor rechazó el cambio por no ser válido (HTTP 409), p. ej. un programa inconsistente.
    Conflict(String),
    /// No hay sesión o expiró (HTTP 401/403): hay que volver a iniciar sesión.
    Unauthorized,
    Transport(reqwest::Error),
    Url(url::ParseError),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Api { status, message } => write!(f, "{message} (HTTP {status})"),
            Error::Conflict(m) => write!(f, "{m}"),
            Error::Unauthorized => write!(f, "Sesión no válida o expirada"),
            Error::Transport(e) => write!(f, "No se pudo contactar con el servidor: {e}"),
            Error::Url(e) => write!(f, "URL inválida: {e}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Transport(e)
    }
}
impl From<url::ParseError> for Error {
    fn from(e: url::ParseError) -> Self {
        Error::Url(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

/// Cliente autenticado. Es barato de clonar y comparte la sesión (cookie) entre clones.
#[derive(Clone)]
pub struct Client {
    base: Url,
    http: reqwest::Client,
    jar: Arc<Jar>,
}

impl Client {
    /// `base` es el origen del servidor, p. ej. `http://127.0.0.1:8080`. Debe coincidir con el
    /// `PUBLIC_ORIGIN` del backend: este valida la cabecera `Origin` como defensa contra CSRF.
    pub fn new(base: &str) -> Result<Self> {
        let base = Url::parse(base)?;
        let jar = Arc::new(Jar::default());
        let mut origin = base.origin().ascii_serialization();
        if origin == "null" {
            origin = base.as_str().trim_end_matches('/').to_owned();
        }
        let mut headers = header::HeaderMap::new();
        headers.insert(header::ORIGIN, origin.parse().map_err(|_| url::ParseError::InvalidDomainCharacter)?);
        let http = reqwest::Client::builder()
            .cookie_provider(jar.clone())
            .default_headers(headers)
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(20)) // el backend usa 20 s en sus llamadas externas
            .build()?;
        Ok(Self { base, http, jar })
    }

    pub(crate) fn url(&self, path: &str) -> Result<Url> {
        Ok(self.base.join(path.trim_start_matches('/'))?)
    }
    pub(crate) fn cookie_header(&self) -> Option<header::HeaderValue> {
        use reqwest::cookie::CookieStore;
        self.jar.cookies(&self.base)
    }
    pub(crate) fn base(&self) -> &Url {
        &self.base
    }

    async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        // Los errores del backend son {"error": "mensaje"}.
        let message = resp
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
            .unwrap_or_else(|| "No se pudo completar la operación".into());
        Err(match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Error::Unauthorized,
            StatusCode::CONFLICT => Error::Conflict(message),
            s => Error::Api { status: s.as_u16(), message },
        })
    }

    /// Inicia sesión como administrador. Deja la cookie en el cliente.
    pub async fn login(&self, password: &str) -> Result<()> {
        let r = self.http.post(self.url("/api/v1/login")?).json(&serde_json::json!({ "password": password })).send().await?;
        Self::check(r).await.map(|_| ())
    }

    /// Identidad de la sesión actual y URL de LiveKit.
    pub async fn me(&self) -> Result<Me> {
        let r = self.http.get(self.url("/api/v1/me")?).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    /// Instantánea completa del estudio. Es lo que hay que pedir al recibir [`Event::Refresh`].
    pub async fn studio(&self) -> Result<Studio> {
        let r = self.http.get(self.url("/api/v1/studio")?).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    /// Estado del servidor (disco, LiveKit, base de datos). Solo administrador.
    pub async fn status(&self) -> Result<ServerStatus> {
        let r = self.http.get(self.url("/api/v1/status")?).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    /// Reemplaza el programa del formato indicado. El servidor sube la `revision`; devuelve el
    /// programa tal como quedó guardado. Un programa inválido produce [`Error::Conflict`].
    pub async fn set_program(&self, format: OutputFormat, program: &Program) -> Result<Program> {
        let r = self.http.put(self.url("/api/v1/program")?).query(&[("format", format.name())]).json(program).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    /// Eventos del servidor con reconexión automática. Ver [`EventStream`].
    pub fn events(&self) -> EventStream {
        events::spawn(self.clone())
    }
}
