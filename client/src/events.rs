//! Canal de eventos (`GET /api/v1/events`, WebSocket) con reconexión automática.
//!
//! El servidor solo avisa de que *algo cambió* (`refresh`) o emite eventos de chat en JSON; el cliente
//! pide la instantánea con [`crate::Client::studio`]. Mientras no hay conexión, la interfaz debe
//! sondear como respaldo (el frontend web hace lo mismo).
use crate::Client;
use futures_util::StreamExt;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{self, Message, client::IntoClientRequest, http::header};

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// El canal está conectado. Tras (re)conectar conviene pedir la instantánea: pudo haber cambios.
    Connected,
    /// Hay cambios en el estudio: pedir `studio()`.
    Refresh,
    /// Evento en JSON (p. ej. `{"type":"chat.sync"}`).
    Json(serde_json::Value),
    /// El canal se cayó; se reintentará solo.
    Disconnected,
}

/// Receptor de eventos. Al soltarlo termina la tarea de fondo.
pub struct EventStream {
    rx: mpsc::UnboundedReceiver<Event>,
}
impl EventStream {
    pub async fn next(&mut self) -> Option<Event> {
        self.rx.recv().await
    }
}

pub(crate) fn spawn(client: Client) -> EventStream {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(1);
        loop {
            match connect(&client).await {
                Ok(mut ws) => {
                    backoff = Duration::from_secs(1);
                    if tx.send(Event::Connected).is_err() {
                        return;
                    }
                    while let Some(msg) = ws.next().await {
                        let event = match msg {
                            Ok(Message::Text(t)) if t.as_str() == "refresh" => Some(Event::Refresh),
                            Ok(Message::Text(t)) => serde_json::from_str(t.as_str()).ok().map(Event::Json),
                            Ok(Message::Close(_)) | Err(_) => break,
                            Ok(_) => None, // ping/pong los atiende tungstenite
                        };
                        if let Some(e) = event && tx.send(e).is_err() {
                            return;
                        }
                    }
                    if tx.send(Event::Disconnected).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    if tx.is_closed() {
                        return;
                    }
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    });
    EventStream { rx }
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(client: &Client) -> Result<Ws, tungstenite::Error> {
    let mut url = client.url("/api/v1/events").map_err(|_| tungstenite::Error::Url(tungstenite::error::UrlError::NoPathOrQuery))?;
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme).map_err(|_| tungstenite::Error::Url(tungstenite::error::UrlError::UnsupportedUrlScheme))?;
    let mut req = url.as_str().into_client_request()?;
    // El backend exige Origin igual a PUBLIC_ORIGIN y la cookie de sesión en el handshake.
    let origin = client.base().origin().ascii_serialization();
    req.headers_mut().insert(header::ORIGIN, origin.parse().map_err(tungstenite::http::Error::from)?);
    if let Some(cookie) = client.cookie_header() {
        req.headers_mut().insert(header::COOKIE, cookie);
    }
    let (ws, _) = tokio_tungstenite::connect_async(req).await?;
    Ok(ws)
}
