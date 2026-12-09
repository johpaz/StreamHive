//! Pruebas contra el backend REAL (no contra un doble). Ignoradas por defecto porque necesitan el
//! binario: `STREAMHIVE_BIN=target/debug/streamhive cargo test -p streamhive-client -- --ignored`.
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use streamhive_client::{Client, Error, Event, model::OutputFormat};

const PASSWORD: &str = "Una-clave-de-prueba-1234";
const DESKTOP_TOKEN: &str = "token-de-escritorio-solo-para-pruebas-0123456789";

struct Server {
    child: Option<Child>,
    dir: std::path::PathBuf,
    port: u16,
}
impl Server {
    fn start(dir: &std::path::Path, port: u16) -> Self {
        let mut s = Server { child: None, dir: dir.to_path_buf(), port };
        s.spawn();
        s
    }
    fn spawn(&mut self) {
        let bin = std::env::var("STREAMHIVE_BIN").expect("STREAMHIVE_BIN con la ruta del binario del backend");
        let origin = format!("http://127.0.0.1:{}", self.port);
        self.child = Some(
            Command::new(bin)
                .env("ENGINE", "ffmpeg")
                .env("ADMIN_PASSWORD", PASSWORD)
                // Secretos fijos: tras reiniciar, la cookie de sesión sigue siendo válida.
                .env("SESSION_SECRET", "secreto-de-sesion-solo-para-pruebas-0123456789abcdef")
                .env("MASTER_KEY", "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=")
                .env("DATA_DIR", self.dir.join("data"))
                .env("RECORDINGS_DIR", self.dir.join("rec"))
                .env("DESKTOP_AUTOLOGIN_TOKEN", DESKTOP_TOKEN)
                .env("PUBLIC_ORIGIN", &origin)
                .env("LISTEN_ADDR", format!("127.0.0.1:{}", self.port))
                .env("RENDERER_URL", format!("{origin}/render"))
                .env("LIVEKIT_INTERNAL_URL", "http://127.0.0.1:1")
                .env("LIVEKIT_PUBLIC_URL", "ws://127.0.0.1:1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("arrancar el backend"),
        );
    }
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop()
    }
}

async fn wait_healthy(port: u16) {
    for _ in 0..80 {
        if let Ok(r) = reqwest_get(port).await && r {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("el backend no arrancó");
}
async fn reqwest_get(port: u16) -> Result<bool, ()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.map_err(|_| ())?;
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.map_err(|_| ())?;
    let mut b = String::new();
    s.read_to_string(&mut b).await.map_err(|_| ())?;
    Ok(b.contains("200"))
}
async fn next(events: &mut streamhive_client::EventStream, secs: u64) -> Option<Event> {
    tokio::time::timeout(Duration::from_secs(secs), events.next()).await.ok().flatten()
}

#[tokio::test]
#[ignore = "necesita STREAMHIVE_BIN"]
async fn against_the_real_backend() {
    let dir = std::env::temp_dir().join(format!("streamhive-client-test-{}", std::process::id()));
    let port = 18000 + (std::process::id() % 1000) as u16;
    let mut server = Server::start(&dir, port);
    wait_healthy(port).await;
    let client = Client::new(&format!("http://127.0.0.1:{port}")).unwrap();

    // Sin sesión y con clave incorrecta: se rechaza.
    assert!(matches!(client.studio().await, Err(Error::Unauthorized)), "studio sin sesión");
    assert!(matches!(client.login("mala").await, Err(Error::Unauthorized)), "login con clave incorrecta");

    // Login, identidad e instantánea tipada.
    client.login(PASSWORD).await.expect("login");
    let me = client.me().await.expect("me");
    assert_eq!(me.role, "admin");
    let studio = client.studio().await.expect("la instantánea real debe deserializar con los tipos del cliente");
    assert!(studio.server_time_ms > 1_600_000_000_000);
    let status = client.status().await.expect("status");
    assert!(status.database && !status.livekit, "LiveKit no está corriendo en esta prueba");

    // Eventos: Connected, y un cambio de programa produce Refresh.
    let mut events = client.events();
    assert_eq!(next(&mut events, 5).await, Some(Event::Connected));
    let before = studio.program.revision;
    let saved = client.set_program(OutputFormat::Landscape, &studio.program).await.expect("set_program");
    assert_eq!(saved.revision, before + 1, "el servidor sube la revisión");
    let mut refreshed = false;
    while let Some(e) = next(&mut events, 3).await {
        if e == Event::Refresh {
            refreshed = true;
            break;
        }
    }
    assert!(refreshed, "set_program debe provocar un Refresh");
    assert_eq!(client.studio().await.unwrap().program.revision, before + 1);

    // Un programa inválido (fondo inexistente) es un conflicto, no un error genérico.
    let mut bad = saved.clone();
    bad.background_asset = Some("no-existe".into());
    match client.set_program(OutputFormat::Landscape, &bad).await {
        Err(Error::Conflict(m)) => assert!(!m.is_empty()),
        other => panic!("se esperaba Conflict, llegó {other:?}"),
    }
    assert_eq!(client.studio().await.unwrap().program.revision, before + 1, "el rechazo no cambia la revisión");

    // Reconexión: el servidor cae y vuelve (mismos datos y secretos); el canal se recupera solo.
    server.stop();
    let mut saw_disconnect = false;
    while let Some(e) = next(&mut events, 5).await {
        if e == Event::Disconnected {
            saw_disconnect = true;
            break;
        }
    }
    assert!(saw_disconnect, "debe avisar de la desconexión");
    server.spawn();
    wait_healthy(port).await;
    let mut reconnected = false;
    while let Some(e) = next(&mut events, 15).await {
        if e == Event::Connected {
            reconnected = true;
            break;
        }
    }
    assert!(reconnected, "el canal debe reconectar solo");
    // La sesión sobrevive al reinicio y el programa persistió.
    assert_eq!(client.studio().await.expect("sesión tras reinicio").program.revision, before + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
#[ignore = "necesita STREAMHIVE_BIN"]
async fn studio_operations_against_the_real_backend() {
    use streamhive_client::{ChatQuery, DestinationPatch, NewDestination, ParticipantAction};
    use streamhive_client::model::SlateKind;
    let dir = std::env::temp_dir().join(format!("streamhive-client-ops-{}", std::process::id()));
    let port = 19000 + (std::process::id() % 1000) as u16;
    let _server = Server::start(&dir, port);
    wait_healthy(port).await;
    let c = Client::new(&format!("http://127.0.0.1:{port}")).unwrap();
    assert!(matches!(c.save_scene("x", OutputFormat::Landscape).await, Err(Error::Unauthorized)), "sin sesión no se guardan escenas");
    c.login(PASSWORD).await.unwrap();

    // Escenas: guardar, ver en la instantánea, actualizar, activar, borrar.
    let scene = c.save_scene("Apertura", OutputFormat::Landscape).await.expect("save_scene");
    assert_eq!(scene.name, "Apertura");
    assert!(c.studio().await.unwrap().scenes.iter().any(|s| s.id == scene.id));
    assert_eq!(c.update_scene(&scene.id).await.unwrap().id, scene.id);
    let rev = c.studio().await.unwrap().program.revision;
    c.activate_scene(&scene.id).await.expect("activate_scene");
    assert!(c.studio().await.unwrap().program.revision > rev, "activar una escena sube la revisión");
    c.delete_scene(&scene.id).await.expect("delete_scene");
    assert!(c.studio().await.unwrap().scenes.is_empty());
    assert!(matches!(c.delete_scene(&scene.id).await, Err(Error::Api { status: 400, .. })), "borrar dos veces es un error del servidor");
    assert!(matches!(c.save_scene("  ", OutputFormat::Landscape).await, Err(Error::Api { .. })), "nombre vacío");

    // Destinos: añadir uno personalizado, desactivarlo, borrarlo.
    let d = c.add_destination(&NewDestination { platform: "custom".into(), key: "clave".into(), name: Some("Mi RTMP".into()), url: Some("rtmp://127.0.0.1:1935/live".into()), ..Default::default() }).await.expect("add_destination");
    let id = d["id"].as_str().unwrap().to_owned();
    let list = c.destinations().await.unwrap();
    assert!(list["destinations"].as_array().unwrap().iter().any(|x| x["id"] == id.as_str()));
    c.update_destination(&id, &DestinationPatch { enabled: Some(false), ..Default::default() }).await.expect("update_destination");
    assert!(!c.studio().await.unwrap().destinations.iter().find(|x| x.id == id).unwrap().enabled);
    assert!(matches!(c.add_destination(&NewDestination { platform: "inventada".into(), key: "k".into(), ..Default::default() }).await, Err(Error::Api { .. })));
    c.delete_destination(&id).await.expect("delete_destination");
    assert!(c.studio().await.unwrap().destinations.is_empty());

    // Invitaciones.
    let inv = c.create_invitation().await.expect("create_invitation");
    assert!(inv.url.contains("/join/"));
    assert!(c.invitations().await.unwrap().iter().any(|i| i.id == inv.id && !i.revoked));
    c.revoke_invitation(&inv.id).await.unwrap();
    assert!(c.invitations().await.unwrap().iter().any(|i| i.id == inv.id && i.revoked));
    assert!(matches!(c.revoke_invitation("nope").await, Err(Error::Api { .. })));

    // Participantes: acciones sobre alguien que no existe fallan sin romper nada.
    assert!(c.participant_action("nadie", ParticipantAction::Admit).await.is_err());
    c.clear_participants().await.expect("clear_participants");

    // Cupos.
    c.set_limits(4, 3).await.expect("set_limits");
    let limits = c.studio().await.unwrap().limits.unwrap();
    assert_eq!((limits.on_screen, limits.admitted), (4, 3));
    assert!(matches!(c.set_limits(9, 3).await, Err(Error::Api { .. })), "máximo 6 en pantalla");

    // Pantallas: editar, mostrar, ocultar.
    let mut slate = c.studio().await.unwrap().slates.pause;
    slate.title = "Ya volvemos".into();
    assert_eq!(c.update_slate(SlateKind::Pause, &slate).await.unwrap().title, "Ya volvemos");
    let active = c.show_slate(SlateKind::Pause).await.expect("show_slate");
    assert_eq!(active.kind, SlateKind::Pause);
    assert_eq!(c.studio().await.unwrap().active_slate.map(|a| a.kind), Some(SlateKind::Pause));
    c.hide_slate().await.unwrap();
    assert!(c.studio().await.unwrap().active_slate.is_none());

    // Chat: enviar (idempotente por client_message_id), historial, borrar.
    let page = c.chat_history(&ChatQuery::default()).await.expect("chat_history");
    let conv = page.conversation_id.clone();
    let m1 = c.send_chat(&conv, "6f1c1c52-0a53-4c2e-9d37-0d8a3c8f1b11", "hola equipo", None).await.expect("send_chat");
    let again = c.send_chat(&conv, "6f1c1c52-0a53-4c2e-9d37-0d8a3c8f1b11", "hola equipo", None).await.unwrap();
    assert_eq!(m1.id, again.id, "reenviar el mismo client_message_id no duplica");
    let page = c.chat_history(&ChatQuery { session_id: Some(conv.clone()), ..Default::default() }).await.unwrap();
    assert_eq!(page.messages.iter().filter(|m| m.text == "hola equipo").count(), 1);
    c.delete_chat_message(&m1.id, &conv).await.expect("delete_chat_message");
    let page = c.chat_history(&ChatQuery { session_id: Some(conv.clone()), ..Default::default() }).await.unwrap();
    let merged = streamhive_client::merge_chat(&[m1.clone()], &page.messages);
    assert!(merged.iter().find(|m| m.id == m1.id).unwrap().deleted, "tras borrar, el mensaje queda marcado y sin texto");
    c.rotate_chat(&conv).await.expect("rotate_chat");
    assert_ne!(c.chat_history(&ChatQuery::default()).await.unwrap().conversation_id, conv, "otra conversación");

    // Emisión sin destinos activos: se rechaza con un mensaje; sin directo no hay nada que parar.
    assert!(matches!(c.start_broadcast(false).await, Err(Error::Api { .. })), "sin destinos no se emite");
    assert!(c.recordings().await.unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
#[ignore = "necesita STREAMHIVE_BIN"]
async fn files_profile_and_settings_against_the_real_backend() {
    use streamhive_client::{ChatQuery, model::Profile};
    let dir = std::env::temp_dir().join(format!("streamhive-client-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let port = 20000 + (std::process::id() % 1000) as u16;
    let _server = Server::start(&dir, port);
    wait_healthy(port).await;
    let c = Client::new(&format!("http://127.0.0.1:{port}")).unwrap();
    c.login(PASSWORD).await.unwrap();

    // Perfil: el servidor normaliza espacios y rechaza el nombre vacío.
    let p = c.update_profile(&Profile { name: "  Ana   Pérez ".into(), studio: "Mi  Canal".into(), title: "".into() }).await.expect("update_profile");
    assert_eq!((p.name.as_str(), p.studio.as_str()), ("Ana Pérez", "Mi Canal"));
    assert!(!p.title.is_empty(), "el cargo vacío vuelve al predeterminado");
    assert_eq!(c.studio().await.unwrap().profile.unwrap().name, "Ana Pérez");
    assert!(matches!(c.update_profile(&Profile { name: "".into(), studio: "".into(), title: "x".into() }).await, Err(Error::Api { .. })));

    // Biblioteca: subir un PNG real desde disco, listarlo, descargarlo idéntico y borrarlo.
    let png: Vec<u8> = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xff, 0xff, 0x3f, 0, 5, 0xfe, 2, 0xfe, 0xa7, 0x35, 0x81, 0x84, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let file = dir.join("logo ñ.png");
    std::fs::write(&file, &png).unwrap();
    let asset = c.upload_asset(&file, "image/png").await.expect("upload_asset");
    assert_eq!(asset.name, "logo ñ.png");
    assert_eq!(asset.bytes, png.len() as u64);
    assert!(c.assets().await.unwrap().iter().any(|a| a.id == asset.id));
    assert_eq!(c.download_asset(&asset.id).await.unwrap(), png, "los bytes descargados deben ser los subidos");
    assert!(c.studio().await.unwrap().assets.iter().any(|a| a.id == asset.id));
    // Un tipo no admitido se rechaza sin dejar rastro.
    let txt = dir.join("nota.txt");
    std::fs::write(&txt, b"hola").unwrap();
    assert!(matches!(c.upload_asset(&txt, "text/plain").await, Err(Error::Api { .. })));
    c.delete_asset(&asset.id).await.expect("delete_asset");
    assert!(c.assets().await.unwrap().is_empty());
    assert!(matches!(c.delete_asset(&asset.id).await, Err(Error::Api { .. })));

    // Chat con adjunto: subir, enviar con attachment_id, descargar.
    let conv = c.chat_history(&ChatQuery::default()).await.unwrap().conversation_id;
    let att = c.upload_chat_file(&conv, "guion ñ.txt", b"linea 1\nlinea 2\n".to_vec()).await.expect("upload_chat_file");
    assert_eq!((att.name.as_str(), att.size), ("guion ñ.txt", 16));
    let msg = c.send_chat(&conv, "0b6a9d0e-4d1e-4a39-9a55-3a2d3a6d1f22", "", Some(&att.id)).await.expect("mensaje solo con adjunto");
    assert_eq!(msg.attachment.as_ref().map(|a| a.id.as_str()), Some(att.id.as_str()));
    assert_eq!(c.download_chat_file(&att.id, &conv).await.unwrap(), b"linea 1\nlinea 2\n");
    assert!(matches!(c.upload_chat_file(&conv, "vacio.txt", vec![]).await, Err(Error::Api { .. })), "vacío se rechaza sin llamar al servidor");
    assert!(matches!(c.upload_chat_file(&conv, "raro.exe", b"MZ\x90\x00".to_vec()).await, Err(Error::Api { .. })), "tipo no admitido");

    // Ajustes: carpeta de grabaciones (cambiar y volver al predeterminado) y recursos.
    let before = c.recordings_location().await.unwrap();
    assert_eq!(before["is_default"], true);
    let custom = dir.join("mis grabaciones");
    let after = c.set_recordings_location(Some(custom.to_str().unwrap())).await.expect("set_recordings_location");
    assert_eq!(after["is_default"], false);
    assert!(custom.is_dir(), "el servidor crea la carpeta");
    assert_eq!(c.set_recordings_location(None).await.unwrap()["is_default"], true);
    assert!(c.resources().await.unwrap().get("ready").is_some() || c.resources().await.unwrap().get("cpu").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
#[ignore = "necesita STREAMHIVE_BIN"]
async fn desktop_app_enters_without_a_password() {
    let dir = std::env::temp_dir().join(format!("streamhive-client-desktop-{}", std::process::id()));
    let port = 21000 + (std::process::id() % 1000) as u16;
    let _server = Server::start(&dir, port);
    wait_healthy(port).await;
    let c = Client::new(&format!("http://127.0.0.1:{port}")).unwrap();
    assert!(matches!(c.studio().await, Err(Error::Unauthorized)));
    assert!(c.desktop_enter("token-equivocado-token-equivocado-0000").await.is_err(), "un token incorrecto no entra");
    assert!(matches!(c.studio().await, Err(Error::Unauthorized)), "y no deja sesión");
    c.desktop_enter(DESKTOP_TOKEN).await.expect("el token correcto entra");
    assert_eq!(c.me().await.unwrap().role, "admin");
    c.studio().await.expect("con la sesión del token se puede operar");
    let _ = std::fs::remove_dir_all(&dir);
}
