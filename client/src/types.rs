//! Tipos de *vista*: lo que el servidor expone, que no siempre coincide con lo que guarda.
//! Por ejemplo `/studio` quita `renderer_hash` de la difusión, así que no sirve `model::Broadcast`.
use serde::Deserialize;
use std::collections::BTreeMap;
use streamhive_model::{ActiveSlate, Asset, Profile, Program, Scene, Slates};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Me {
    pub id: String,
    pub role: String,
    #[serde(default)]
    pub livekit_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ServerStatus {
    pub free_bytes: u64,
    pub disk_warning: bool,
    pub livekit: bool,
    pub database: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ParticipantView {
    pub id: String,
    pub name: String,
    pub status: String,
    pub connected: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DestinationView {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub enabled: bool,
    pub format: String,
    pub status: String,
}

/// Difusión tal como la publica `/studio` (sin `renderer_hash`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct BroadcastView {
    pub id: String,
    pub status: String,
    pub created: u64,
    #[serde(default)]
    pub ended: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub recording: bool,
    #[serde(default)]
    pub destination_statuses: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Limits {
    pub on_screen: usize,
    pub admitted: usize,
    pub max_admitted: usize,
}

/// Instantánea del estudio (`GET /api/v1/studio`).
#[derive(Clone, Debug, Deserialize)]
pub struct Studio {
    pub program: Program,
    #[serde(default)]
    pub portrait_program: Program,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub participants: Vec<ParticipantView>,
    #[serde(default)]
    pub broadcast: Option<BroadcastView>,
    #[serde(default)]
    pub destination_configured: bool,
    #[serde(default)]
    pub destinations: Vec<DestinationView>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    /// Reloj del servidor, para compensar la diferencia con el reloj local (ver `Playback`).
    pub server_time_ms: u64,
    #[serde(default)]
    pub slates: Slates,
    #[serde(default)]
    pub active_slate: Option<ActiveSlate>,
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub limits: Option<Limits>,
    #[serde(default)]
    pub independent_services: bool,
    /// `"device"`: el enlace de invitación solo abre en este equipo; `"network"`: vale en LAN/internet.
    #[serde(default)]
    pub invite_scope: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use streamhive_model::Broadcast;

    /// `/studio` publica la difusión sin `renderer_hash`: el tipo almacenado no podría leerla, la vista sí.
    #[test]
    fn broadcast_view_reads_what_studio_publishes() {
        let stored: Broadcast = serde_json::from_value(json!({
            "id": "b1", "egress_id": null, "status": "live", "created": 1700000000u64,
            "ended": null, "error": null, "renderer_hash": "secreto", "renderer_revision": null,
            "destination_statuses": {"yt": "connected"}
        }))
        .expect("el tipo almacenado lee su propio formato");
        let mut published = serde_json::to_value(&stored).unwrap();
        published.as_object_mut().unwrap().remove("renderer_hash"); // lo que hace `studio()` en el backend
        assert!(serde_json::from_value::<Broadcast>(published.clone()).is_err(), "el tipo almacenado exige renderer_hash");
        let view: BroadcastView = serde_json::from_value(published).expect("la vista no lo exige");
        assert_eq!(view.id, "b1");
        assert_eq!(view.status, "live");
        assert_eq!(view.destination_statuses["yt"], "connected");
    }
}
