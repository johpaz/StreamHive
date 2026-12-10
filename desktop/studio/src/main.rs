//! StreamHive Studio (GPUI nativo). Fase 2: pantallas sin medios. Por ahora: inicio de sesión y destinos.
mod assets;
mod audio_bus;
mod shell;
mod theme;
mod trace;
mod ui;
mod audio_out;
mod capture;
mod compositor;
mod effects;
mod chat;
mod destinations;
mod launcher;
mod live;
mod media_play;
mod sections;
mod settings;
mod slate_art;
mod slates;
mod studio;
mod sources;
mod net;
mod stage;
mod text;

use gpui::*;
use gpui_component::{
    Disableable, Root, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    v_flex,
};
use serde_json::Value;
use streamhive_client::{Client, DestinationPatch, Error, Event, NewDestination, InvitationItem, ParticipantAction, Studio as Snapshot, model::OutputFormat};
use streamhive_core::{
    chat::format_bytes,
    color::hex_to_rgb,
    model::{ContentMode, Layout, Program, SlateKind},
    slate::{format_countdown, slate_name},
};
use stage::TileKind;
use std::collections::HashSet;
use std::sync::Arc;
use streamhive_core::arrival::{Waiting, arrivals};

#[derive(Clone, PartialEq)]
enum Screen {
    /// Entrando solo con el token de escritorio; no hay nada que pedir al usuario.
    Connecting,
    /// No se pudo arrancar el backend local; el motivo está en `error`.
    Failed,
    /// Respaldo: servidor remoto o en LAN, donde sí hace falta la clave.
    Login,
    Main,
}
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Studio,
    Destinations,
    Scenes,
    Recordings,
    Invitations,
    Chat,
    Slates,
    Settings,
}
#[derive(Clone, Copy)]
enum Broadcast {
    Live,
    Record,
    Stop,
}
#[derive(Clone, Copy)]
enum SceneOp {
    Activate,
    Update,
    Delete,
}
#[derive(Clone)]
struct Row {
    id: String,
    name: String,
    platform: String,
    enabled: bool,
    format: String,
}
#[derive(Clone)]
struct Preset {
    id: String,
    name: String,
    needs_url: bool,
    help: String,
}

struct Studio {
    client: Option<Client>,
    /// Backend local lanzado por la app; al soltarlo se cierra.
    _backend: Option<launcher::Backend>,
    screen: Screen,
    busy: bool,
    error: Option<String>,
    password: Entity<InputState>,
    name: Entity<InputState>,
    url: Entity<InputState>,
    key: Entity<InputState>,
    section: Section,
    /// Formato del programa que se edita y se ve en el escenario.
    format: OutputFormat,
    /// Modo foco: oculta la barra lateral; entra solo en cada sesión nueva.
    /// Aviso breve de confirmación (por ejemplo, «Enlace copiado»).
    notice: Option<String>,
    /// Última instantánea del estudio (escenas, programa, participantes…).
    snapshot: Option<Snapshot>,
    /// El canal de eventos está caído: lo que se ve puede estar desactualizado.
    offline: bool,
    scene_name: Entity<InputState>,
    win: AnyWindowHandle,
    /// Sala de medios conectada (si hay LiveKit) y el último frame pintable por identidad.
    live: Option<live::Live>,
    images: std::collections::HashMap<String, Arc<RenderImage>>,
    media_error: Option<String>,
    cam: Option<capture::CameraPub>,
    mic: Option<capture::MicPub>,
    /// Una cámara o micrófono se está abriendo o cerrando.
    media_busy: bool,
    /// Audio del programa (micrófono propio y de los invitados) que toma el compositor.
    bus: Arc<audio_bus::Bus>,
    /// Compositor nativo (supervisor) y su último error.
    compositor: Option<net::Background>,
    compositor_status: Arc<std::sync::Mutex<Option<String>>>,
    idle_ticks: u32,
    /// Cuándo llegó el último frame de cada identidad (para marcar "sin señal").
    last_frame: std::collections::HashMap<String, std::time::Instant>,
    /// Dispositivos elegidos en Ajustes (`None` = el primero / el predeterminado).
    /// Efecto de fondo de la cámara, compartido con el hilo de captura (cambia sin reiniciar la cámara).
    effect: Arc<std::sync::Mutex<effects::Effect>>,
    effect_choice: String,
    cam_choice: Option<u32>,
    /// Modo estudio: lo que se edita va a `preview` y no sale al aire hasta pasarlo.
    studio_mode: bool,
    fake_tick: u32,
    /// Dirección HTTPS para invitados de la red local (modo activo en este arranque).
    lan_origin: Option<String>,
    program_inflight: bool,
    program_pending: Option<(OutputFormat, Program)>,
    settings_tab: usize,
    preview: Option<Program>,
    mic_choice: Option<String>,
    livekit_port: Option<u16>,
    chat: chat::ChatState,
    slate_form: slates::SlateForm,
    settings: settings::SettingsData,
    profile_name: Entity<InputState>,
    profile_studio: Entity<InputState>,
    profile_title: Entity<InputState>,
    rec_path: Entity<InputState>,
    chat_input: Entity<InputState>,
    chat_scroll: ScrollHandle,
    /// Quienes ya estaban esperando al abrir (o ya se avisó) no vuelven a generar alerta.
    seen: HashSet<String>,
    seen_ready: bool,
    /// Llegadas que ya sonaron (distinto de `seen`: la tarjeta sigue visible hasta descartarla).
    chimed: HashSet<String>,
    recordings: Vec<Value>,
    invitations: Vec<InvitationItem>,
    /// Enlace recién creado: el servidor solo lo muestra una vez.
    new_link: Option<String>,
    rows: Vec<Row>,
    presets: Vec<Preset>,
    max: usize,
    platform: String,
}

type All = (Value, Snapshot, Vec<Value>, Vec<InvitationItem>);
async fn fetch_all(c: &Client) -> Result<All, Error> {
    Ok((c.destinations().await?, c.studio().await?, c.recordings().await?, c.invitations().await?))
}

fn message(e: &Error) -> String {
    match e {
        Error::Unauthorized => "Clave incorrecta o sesión vencida".into(),
        Error::Api { message, .. } | Error::Conflict(message) => message.clone(),
        Error::Transport(_) => "No se pudo conectar con el servidor".into(),
        other => other.to_string(),
    }
}

impl Studio {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |window: &mut Window, cx: &mut Context<Self>, hint: &str, masked: bool| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint.to_owned()).masked(masked))
        };
        let password = input(window, cx, "Clave de administrador", true);
        let name = input(window, cx, "Nombre (opcional)", false);
        let url = input(window, cx, "rtmp://servidor/app", false);
        let key = input(window, cx, "Clave de transmisión", true);
        let scene_name = input(window, cx, "Nombre de la escena", false);
        let slate_form = slates::SlateForm::new(window, cx);
        let chat_input = input(window, cx, "Escribe un mensaje…", false);
        let profile_name = input(window, cx, "Tu nombre", false);
        let profile_studio = input(window, cx, "Nombre del estudio o canal (opcional)", false);
        let profile_title = input(window, cx, "Cargo (Anfitrión, Moderadora…)", false);
        let rec_path = input(window, cx, "Ruta de la carpeta de grabaciones", false);
        cx.subscribe_in(&chat_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.send_chat_text(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&password, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.login(cx);
            }
        })
        .detach();
        Self { client: None, _backend: None, screen: Screen::Connecting, busy: false, error: None, password, name, url, key, section: Section::Studio, format: OutputFormat::Landscape, notice: None, snapshot: None, offline: false, scene_name, win: window.window_handle(), live: None, images: Default::default(), media_error: None, cam: None, mic: None, media_busy: false, bus: Default::default(), compositor: None, compositor_status: Default::default(), idle_ticks: 0, last_frame: Default::default(), cam_choice: None, studio_mode: false, fake_tick: 0, lan_origin: None, program_inflight: false, program_pending: None, settings_tab: 0, preview: None, effect: Arc::new(std::sync::Mutex::new(effects::Effect::Off)), effect_choice: "off".into(), mic_choice: None, livekit_port: None, chat: Default::default(), slate_form, settings: Default::default(), profile_name, profile_studio, profile_title, rec_path, chat_input, chat_scroll: ScrollHandle::new(), seen: HashSet::new(), seen_ready: false, chimed: HashSet::new(), recordings: vec![], invitations: vec![], new_link: None, rows: vec![], presets: vec![], max: 5, platform: "custom".into() }
    }

    /// Ejecuta una llamada de red y, al terminar, aplica el resultado en la vista.
    fn call<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl std::future::Future<Output = Result<T, Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = net::run(work).await;
            this.update(cx, |t, cx| {
                t.busy = false;
                match result {
                    Some(Ok(v)) => done(t, v, cx),
                    Some(Err(e)) => t.error = Some(message(&e)),
                    None => t.error = Some("La operación se interrumpió".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn c(&self) -> Client {
        self.client.clone().expect("cliente aún sin conectar")
    }

    /// Modo escritorio: lanza el backend propio y entra con su token.
    fn start_local(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let started = net::run(launcher::start(launcher::Options::default())).await;
            this.update(cx, |t, cx| match started {
                Some(Ok(backend)) => match Client::new(&backend.base) {
                    Ok(client) => {
                        let token = backend.token.clone();
                        t.livekit_port = backend.livekit_port;
                        t.lan_origin = backend.lan_origin.clone();
                        t.client = Some(client);
                        t._backend = Some(backend);
                        t.enter(token, cx);
                    }
                    Err(e) => t.fail(e.to_string(), cx),
                },
                Some(Err(e)) => t.fail(e, cx),
                None => t.fail("El arranque se interrumpió".into(), cx),
            })
            .ok();
        })
        .detach();
    }

    fn fail(&mut self, message: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.screen = Screen::Failed;
        self.error = Some(message);
        cx.notify();
    }

    /// App de escritorio: canjea el token y entra; si falla, ofrece la clave.
    fn enter(&mut self, token: String, cx: &mut Context<Self>) {
        let c = self.c();
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = net::run(async move { c.desktop_enter(&token).await }).await;
            this.update(cx, |t, cx| match result {
                Some(Ok(())) => {
                    t.busy = false;
                    t.screen = Screen::Main;
                    t.refresh(cx);
                    t.listen(cx);
                    t.connect_media(cx);
                }
                _ => {
                    t.busy = false;
                    t.screen = Screen::Login;
                    t.error = Some("Este servidor no admite la entrada automática; escribe la clave".into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        let (c, pw) = (self.c(), self.password.read(cx).value().to_string());
        self.call(cx, async move { c.login(&pw).await }, |t, _, cx| {
            t.screen = Screen::Main;
            t.refresh(cx);
            t.listen(cx);
                    t.connect_media(cx);
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { fetch_all(&c).await }, |t, all, _| t.apply(all));
    }

    /// Recarga sin tocar `busy` ni `error`: la usan los eventos del servidor.
    fn reload_quietly(&mut self, cx: &mut Context<Self>) {
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let r = net::run(async move { fetch_all(&c).await }).await;
            this.update(cx, |t, cx| {
                if let Some(Ok(all)) = r {
                    t.apply(all);
                    // Si se abrió directo en el editor (atajo de desarrollo), cargarlo ya con datos.
                    if t.section == Section::Slates && t.slate_form.draft.is_none() {
                        let (win, kind) = (t.win, t.slate_form.kind);
                        let this = cx.entity();
                        cx.defer(move |cx| {
                            cx.update_window(win, |_, w, cx| this.update(cx, |t, cx| t.open_slate(kind, w, cx))).ok();
                        });
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Escucha los eventos del servidor: cualquier cambio (hecho aquí, en otra ventana o por un
    /// invitado) recarga la vista sin que el usuario haga nada.
    /// Entra a la sala de medios con el token del servidor y empieza a recibir video.
    fn connect_media(&mut self, cx: &mut Context<Self>) {
        let (c, port) = (self.c(), self.livekit_port);
        // Sin salida de audio el video funciona igual; solo no se oye.
        let bus = self.bus.clone();
        let player = audio_out::Player::start().map(Arc::new).map_err(|e| eprintln!("audio: {e}")).ok();
        if let (Some(p), true) = (player.clone(), std::env::var_os("STREAMHIVE_AUDIO_DEBUG").is_some()) {
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                eprintln!("audio: recibidas {} muestras, reproducidas {} ({} Hz)", p.pushed.load(std::sync::atomic::Ordering::Relaxed), p.played.load(std::sync::atomic::Ordering::Relaxed), p.rate);
            });
        }
        cx.spawn(async move |this, cx| {
            let r = net::run(async move {
                let t = c.room_token().await.map_err(|e| message(&e))?;
                // Con LiveKit propio se va directo a su puerto; si no, por la URL que da el servidor.
                let url = port.map(|p| format!("ws://127.0.0.1:{p}")).unwrap_or(t.url);
                live::connect(&url, &t.token, player, bus).await
            })
            .await;
            this.update(cx, |t, cx| {
                match r {
                    Some(Ok(l)) => {
                        t.compositor = t.client.clone().map(|c| net::spawn_background(compositor::supervise(c, l.frames.clone(), l.bus.clone(), t.compositor_status.clone())));
                        t.live = Some(l);
                        t.media_error = None;
                        t.pump_frames(cx);
                        // Atajo de desarrollo para pruebas sin hacer clic.
                        match std::env::var("STREAMHIVE_AUTOCAM").as_deref() {
                            Ok("mic") => t.toggle_mic(cx),
                            Ok(_) => t.toggle_camera(cx),
                            Err(_) => {}
                        }
                    }
                    Some(Err(e)) => t.media_error = Some(e),
                    None => t.media_error = Some("La conexión de medios se interrumpió".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Convierte ~30 veces por segundo los frames nuevos en imágenes pintables. Si la UI va
    /// atrasada solo cuenta el último frame de cada participante.
    /// Enciende o apaga la cámara del anfitrión (publica a la sala y se ve en el escenario).
    fn toggle_camera(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &self.live else { return };
        if self.media_busy {
            return;
        }
        self.media_busy = true;
        let began = std::time::Instant::now();
        trace::log(format!("cámara: {}", if self.cam.is_some() { "apagando" } else { "encendiendo" }));
        let (room, frames, current, choice, effect) = (live.room.clone(), live.frames.clone(), self.cam.take(), self.cam_choice, self.effect.clone());
        cx.spawn(async move |this, cx| {
            let r = net::run(async move {
                match current {
                    Some(c) => {
                        c.stop(&frames).await;
                        Ok(None)
                    }
                    None => {
                        // v4l2 expone varios nodos por cámara y algunos no capturan: se prueba cada uno.
                        let mut indexes: Vec<u32> = capture::cameras().into_iter().map(|c| c.0).collect();
                        indexes.sort();
                        if let Some(c) = choice {
                            indexes.retain(|i| *i != c);
                            indexes.insert(0, c);
                        }
                        let mut last = "No se encontró ninguna cámara".to_string();
                        let mut found = None;
                        for index in indexes {
                            match capture::CameraPub::start(room.local_participant(), index, frames.clone(), effect.clone()).await {
                                Ok(c) => {
                                    found = Some(c);
                                    break;
                                }
                                Err(e) => last = e,
                            }
                        }
                        found.map(Some).ok_or(last)
                    }
                }
            })
            .await;
            this.update(cx, |t, cx| {
                t.media_busy = false;
                trace::log(format!("cámara: terminó en {} ms (ok: {})", began.elapsed().as_millis(), matches!(r, Some(Ok(_)))));
                match r {
                    Some(Ok(c)) => t.cam = c,
                    Some(Err(e)) => t.media_error = Some(e),
                    None => t.media_error = Some("La cámara se interrumpió".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Enciende o apaga el micrófono del anfitrión.
    fn toggle_mic(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &self.live else { return };
        if self.media_busy {
            return;
        }
        self.media_busy = true;
        let (room, current, choice, bus) = (live.room.clone(), self.mic.take(), self.mic_choice.clone(), live.bus.clone());
        cx.spawn(async move |this, cx| {
            let r = net::run(async move {
                match current {
                    Some(m) => {
                        m.stop().await;
                        Ok(None)
                    }
                    None => capture::MicPub::start(room.local_participant(), choice, bus).await.map(Some),
                }
            })
            .await;
            this.update(cx, |t, cx| {
                t.media_busy = false;
                match r {
                    Some(Ok(m)) => {
                        t.mic = m;
                        t.meter(cx);
                    }
                    Some(Err(e)) => t.media_error = Some(e),
                    None => t.media_error = Some("El micrófono se interrumpió".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Repinta el medidor de nivel del micrófono mientras esté encendido.
    fn meter(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                if this.update(cx, |t, cx| {
                    if t.mic.is_some() {
                        cx.notify();
                    }
                    t.mic.is_some()
                }).unwrap_or(false) == false {
                    break;
                }
            }
        })
        .detach();
    }

    fn pump_frames(&mut self, cx: &mut Context<Self>) {
        if trace::enabled() {
            // Vigilante: si el hilo de la interfaz tarda mucho en atender un temporizador de 100 ms, estuvo bloqueado.
            cx.spawn(async move |this, cx| {
                let mut last = std::time::Instant::now();
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    let gap = last.elapsed().as_millis();
                    last = std::time::Instant::now();
                    if gap > 400 {
                        trace::log(format!("el hilo de la interfaz estuvo bloqueado {} ms", gap - 100));
                    }
                    if this.update(cx, |_, _| {}).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(66)).await;
                let alive = this
                    .update(cx, |t, cx| {
                        let Some(live) = &t.live else { return };
                        // Solo pruebas de rendimiento: imita una cámara de 1280x720 a 30 cuadros sin usar el hardware.
                        if std::env::var_os("STREAMHIVE_FAKE_CAMERA").is_some() {
                            t.fake_tick = t.fake_tick.wrapping_add(1);
                            let v = (t.fake_tick % 200) as u8;
                            let mut s = live.frames.lock().unwrap();
                            s.latest.insert("host".into(), Arc::new(live::Frame { width: 1280, height: 720, bgra: vec![v; 1280 * 720 * 4] }));
                            if !s.fresh.iter().any(|x| x == "host") {
                                s.fresh.push("host".into());
                            }
                        }
                        let (fresh, gone): (Vec<(String, Arc<live::Frame>)>, Vec<String>) = {
                            let mut s = live.frames.lock().unwrap();
                            let ids = std::mem::take(&mut s.fresh);
                            // El frame sigue en el mapa para el compositor; aquí solo se copia a imagen.
                            let fresh = ids.into_iter().filter_map(|id| s.latest.get(&id).cloned().map(|f| (id, f))).collect();
                            (fresh, std::mem::take(&mut s.gone))
                        };
                        if fresh.is_empty() && gone.is_empty() {
                            // Sin frames nuevos: cada segundo se repinta por si algún recuadro pasó a "sin señal".
                            t.idle_ticks += 1;
                            if t.idle_ticks % 30 == 0 && !t.images.is_empty() {
                                cx.notify();
                            }
                            return;
                        }
                        let mut old = Vec::new();
                        for id in gone {
                            old.extend(t.images.remove(&id));
                            t.last_frame.remove(&id);
                        }
                        // El vídeo solo se dibuja en Estudio: en otras secciones no se gasta CPU ni GPU en él.
                        let visible = t.section == Section::Studio && t.screen == Screen::Main;
                        for (id, f) in fresh {
                            t.last_frame.insert(id.clone(), std::time::Instant::now());
                            if !visible {
                                continue;
                            }
                            if let Some(buf) = image::RgbaImage::from_raw(f.width, f.height, f.bgra.clone()) {
                                let img = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
                                old.extend(t.images.insert(id, img));
                            }
                        }
                        // Sin soltarlas, GPUI conservaría en su caché cada frame viejo.
                        cx.update_window(t.win, |_, w, cx| {
                            for i in old {
                                w.drop_image(i).ok();
                                let _ = cx;
                            }
                        })
                        .ok();
                        if visible {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn listen(&mut self, cx: &mut Context<Self>) {
        self.poll_settings(cx);
        let c = self.c();
        cx.spawn(async move |this, cx| {
            // `events()` lanza una tarea de tokio: debe crearse dentro del runtime de red.
            let Some(mut events) = net::run(async move { c.events() }).await else { return };
            while let Some(e) = events.next().await {
                let alive = this
                    .update(cx, |t, cx| {
                        match e {
                            Event::Connected => {
                                t.offline = false;
                                t.reload_quietly(cx);
                                t.reload_chat(cx);
                            }
                            Event::Refresh => t.reload_quietly(cx),
                            Event::Disconnected => t.offline = true,
                            // Mensajes nuevos, borrados o conversación nueva: `{"type":"chat.*"}`.
                            Event::Json(v) => {
                                if v["type"].as_str().is_some_and(|k| k.starts_with("chat.")) {
                                    t.reload_chat(cx);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn save_scene(&mut self, format: OutputFormat, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.scene_name.read(cx).value().trim().to_owned();
        let (c, input) = (self.c(), self.scene_name.clone());
        let handle = window.window_handle();
        self.call(cx, async move { c.save_scene(&name, format).await }, move |_, _, cx| {
            cx.update_window(handle, |_, w, cx| input.update(cx, |s, cx| s.set_value("", w, cx))).ok();
        });
    }
    fn scene_op(&mut self, id: String, op: SceneOp, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(
            cx,
            async move {
                match op {
                    SceneOp::Activate => c.activate_scene(&id).await.map(|_| ()),
                    SceneOp::Update => c.update_scene(&id).await.map(|_| ()),
                    SceneOp::Delete => c.delete_scene(&id).await,
                }
            },
            |_, _, _| {},
        );
    }

    fn apply(&mut self, (d, s, recordings, invitations): All) {
        self.load(&d);
        let waiting: Vec<_> = s.participants.iter().filter(|p| p.status == "waiting").collect();
        if !self.seen_ready {
            self.seen = waiting.iter().map(|p| p.id.clone()).collect();
            self.chimed = self.seen.clone();
            self.seen_ready = true;
        } else if let Some(p) = waiting.iter().rev().find(|p| !self.chimed.contains(&p.id)) {
            // Llegada nueva: campanilla y aviso del sistema (los que ya esperaban al abrir no avisan).
            audio_out::play_chime();
            notify_system(&format!("{} quiere entrar", if p.name.is_empty() { "Invitado" } else { &p.name }));
        }
        self.chimed.extend(waiting.iter().map(|p| p.id.clone()));
        self.snapshot = Some(s);
        self.recordings = recordings;
        self.invitations = invitations;
    }

    fn program(&self) -> Option<Program> {
        let s = self.snapshot.as_ref()?;
        Some(if self.format == OutputFormat::Portrait { s.portrait_program.clone() } else { s.program.clone() })
    }
    /// Cambia el programa del formato actual. El servidor valida y sube la revisión; un conflicto
    /// (por ejemplo, más personas que el cupo) se muestra como error.
    fn edit_program(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Program)) {
        let Some(mut p) = self.working_program() else { return };
        edit(&mut p);
        if self.studio_mode {
            // Modo estudio: solo cambia la vista previa; el servidor no se entera hasta «Pasar al aire».
            self.preview = Some(p);
            cx.notify();
            return;
        }
        // Respuesta inmediata: se ve el cambio al instante y el servidor lo confirma después.
        self.set_local_program(self.format, p.clone());
        if self.program_inflight {
            // Ya hay un envío en curso: este se manda al terminar, con la revisión nueva (si no, chocaría).
            self.program_pending = Some((self.format, p));
            cx.notify();
            return;
        }
        self.send_program(self.format, p, cx);
    }

    fn set_local_program(&mut self, format: OutputFormat, p: Program) {
        if let Some(s) = self.snapshot.as_mut() {
            if format == OutputFormat::Portrait {
                s.portrait_program = p;
            } else {
                s.program = p;
            }
        }
    }

    fn send_program(&mut self, format: OutputFormat, p: Program, cx: &mut Context<Self>) {
        self.program_inflight = true;
        let c = self.c();
        cx.spawn(async move |this, cx| {
            let result = net::run(async move { c.set_program(format, &p).await }).await;
            this.update(cx, |t, cx| {
                t.program_inflight = false;
                match result {
                    Some(Ok(saved)) => {
                        // Si hay otro cambio esperando, sale ya con la revisión que acaba de dar el servidor.
                        if let Some((f, mut next)) = t.program_pending.take() {
                            next.revision = saved.revision;
                            t.set_local_program(f, next.clone());
                            t.send_program(f, next, cx);
                        } else {
                            t.set_local_program(format, saved);
                        }
                    }
                    other => {
                        t.program_pending = None;
                        t.error = Some(match other {
                            Some(Err(e)) => message(&e),
                            _ => "La operación se interrumpió".into(),
                        });
                        // El servidor manda: se recupera el estado real.
                        t.reload_quietly(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// Pone a alguien de protagonista (y en pantalla, si no lo estaba).
    fn make_lead(&mut self, id: String, cx: &mut Context<Self>) {
        self.edit_program(cx, |p| {
            if !p.identities.contains(&id) {
                p.identities.push(id.clone());
            }
            p.spotlight = Some(id);
        });
    }
    fn arrivals(&self) -> Vec<Waiting> {
        let waiting: Vec<Waiting> = self.snapshot.iter().flat_map(|s| s.participants.iter()).filter(|p| p.status == "waiting").map(|p| Waiting { id: p.id.clone(), name: if p.name.is_empty() { "Invitado".into() } else { p.name.clone() } }).collect();
        arrivals(&self.seen, &waiting).into_iter().cloned().collect()
    }
    fn dismiss_arrival(&mut self, id: String, cx: &mut Context<Self>) {
        self.seen.insert(id);
        cx.notify();
    }

    fn toggle_on_screen(&mut self, id: String, cx: &mut Context<Self>) {
        self.edit_program(cx, |p| {
            if let Some(i) = p.identities.iter().position(|x| *x == id) {
                p.identities.remove(i);
                if p.spotlight.as_deref() == Some(&id) {
                    p.spotlight = None;
                }
            } else {
                p.identities.push(id);
            }
        });
    }
    fn participant(&mut self, id: String, action: ParticipantAction, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.participant_action(&id, action).await.map(|_| ()) }, |_, _, _| {});
    }
    fn broadcast(&mut self, what: Broadcast, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(
            cx,
            async move {
                match what {
                    Broadcast::Live => c.start_broadcast(false).await.map(|_| ()),
                    Broadcast::Record => c.start_recording().await.map(|_| ()),
                    Broadcast::Stop => c.stop_broadcast(true).await,
                }
            },
            |_, _, _| {},
        );
    }
    fn slate(&mut self, kind: Option<SlateKind>, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(
            cx,
            async move {
                match kind {
                    Some(k) => c.show_slate(k).await.map(|_| ()),
                    None => c.hide_slate().await,
                }
            },
            |_, _, _| {},
        );
    }

    fn create_invitation(&mut self, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.create_invitation().await }, |t, inv, cx| {
            // Se copia sola al portapapeles: pegar y enviar por el medio que prefieras.
            cx.write_to_clipboard(ClipboardItem::new_string(inv.url.clone()));
            t.notice = Some("Enlace de invitación copiado: pégalo en un mensaje para tu invitado".into());
            t.new_link = Some(inv.url);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(6)).await;
                this.update(cx, |t, cx| {
                    t.notice = None;
                    cx.notify();
                })
                .ok();
            })
            .detach();
            t.refresh(cx);
        });
    }
    fn revoke_invitation(&mut self, id: String, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.revoke_invitation(&id).await }, |_, _, _| {});
    }
    fn delete_recording(&mut self, id: String, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.delete_recording(&id).await }, |_, _, _| {});
    }

    fn load(&mut self, v: &Value) {
        let text = |x: &Value, k: &str| x[k].as_str().unwrap_or_default().to_owned();
        self.rows = v["destinations"]
            .as_array()
            .map(|a| a.iter().map(|d| Row { id: text(d, "id"), name: text(d, "name"), platform: text(d, "platform"), enabled: d["enabled"].as_bool().unwrap_or(false), format: text(d, "format") }).collect())
            .unwrap_or_default();
        self.presets = v["presets"]
            .as_array()
            .map(|a| a.iter().map(|p| Preset { id: text(p, "id"), name: text(p, "name"), needs_url: p["needs_url"].as_bool().unwrap_or(false), help: text(p, "help") }).collect())
            .unwrap_or_default();
        self.max = v["max"].as_u64().unwrap_or(5) as usize;
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, url, key) = (self.name.read(cx).value().trim().to_owned(), self.url.read(cx).value().trim().to_owned(), self.key.read(cx).value().to_string());
        let d = NewDestination { platform: self.platform.clone(), key, name: (!name.is_empty()).then_some(name), url: (!url.is_empty()).then_some(url), ..Default::default() };
        let c = self.c();
        let (n, u, k) = (self.name.clone(), self.url.clone(), self.key.clone());
        let handle = window.window_handle();
        self.call(cx, async move { c.add_destination(&d).await }, move |t, _, cx| {
            // Limpia el formulario (la clave no debe quedar en pantalla) y recarga la lista.
            cx.update_window(handle, |_, window, cx| {
                for s in [&n, &u, &k] {
                    s.update(cx, |s, cx| s.set_value("", window, cx));
                }
            })
            .ok();
            t.refresh(cx);
        });
    }

    fn toggle(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.update_destination(&id, &DestinationPatch { enabled: Some(enabled), ..Default::default() }).await }, |t, _, cx| t.refresh(cx));
    }

    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let c = self.c();
        self.call(cx, async move { c.delete_destination(&id).await }, |t, _, cx| t.refresh(cx));
    }

    fn login_view(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_3()
            .w(px(360.))
            .child(div().text_xl().font_semibold().child("StreamHive Studio"))
            .child(Input::new(&self.password))
            .child(Button::new("login").primary().label("Entrar").loading(self.busy).on_click(cx.listener(|t, _, _, cx| t.login(cx))))
    }

    /// Atajos globales. Con un campo de texto enfocado las teclas sin Ctrl no se tocan.
    fn shortcut(&mut self, e: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.screen != Screen::Main {
            return;
        }
        let k = &e.keystroke;
        if !k.modifiers.control {
            return;
        }
        match (k.key.as_str(), k.modifiers.shift) {
            ("e", false) => self.toggle_studio_mode(cx),
            ("m", false) => self.toggle_mic(cx),
            ("r", false) if self.snapshot.as_ref().is_some_and(|s| s.broadcast.as_ref().is_none_or(|b| b.ended.is_some())) => self.broadcast(Broadcast::Record, cx),
            ("l", true) => {
                let live = self.snapshot.as_ref().and_then(|s| s.broadcast.as_ref()).is_some_and(|b| b.ended.is_none());
                self.broadcast(if live { Broadcast::Stop } else { Broadcast::Live }, cx)
            }
            ("enter", false) if self.studio_mode => self.take_to_air(cx),
            (d @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"), false) => {
                let n = d.parse::<usize>().unwrap_or(1) - 1;
                let id = self.snapshot.as_ref().and_then(|s| s.scenes.iter().filter(|sc| sc.format == self.format).nth(n).map(|sc| sc.id.clone()));
                if let Some(id) = id {
                    self.activate_scene(id, cx);
                }
            }
            _ => {}
        }
    }

    fn name_of(&self, id: &str) -> String {
        let s = self.snapshot.as_ref();
        if let Some(p) = s.and_then(|s| s.participants.iter().find(|p| p.id == id)).filter(|p| !p.name.is_empty()) {
            return p.name.clone();
        }
        if id == "host" {
            return s.and_then(|s| s.profile.as_ref()).map(|p| p.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Anfitrión".into());
        }
        "Invitado".into()
    }
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = std::time::Instant::now();
        let content = match self.screen {
            Screen::Connecting => v_flex().child("Conectando…"),
            Screen::Failed => v_flex().child(div().text_xl().child("No se pudo iniciar StreamHive")),
            Screen::Login => self.login_view(cx),
            Screen::Main => match self.section {
                Section::Studio => self.studio_view(cx),
                Section::Destinations => self.destinations_view(cx),
                Section::Scenes => self.scenes_view(cx),
                Section::Recordings => self.recordings_view(cx),
                Section::Invitations => self.invitations_view(cx),
                Section::Chat => self.chat_view(cx),
                Section::Settings => self.settings_view(cx),
                Section::Slates => self.slates_view(cx),
            },
        };
        if trace::enabled() && started.elapsed().as_millis() > 30 {
            trace::log(format!("vista de contenido lenta: {} ms", started.elapsed().as_millis()));
        }
        let t = theme::Tokens::get(cx);
        let page = v_flex().id("page").overflow_y_scroll().flex_1().h_full().p_8().gap_4().items_center().child(content);
        let chrome = self.screen == Screen::Main;
        let main = if chrome { h_flex().flex_1().min_h_0().child(self.rail(&t, cx)).child(page) } else { h_flex().flex_1().min_h_0().child(page) };
        v_flex()
            .size_full()
            .relative()
            .bg(t.bg)
            .text_color(t.text)
            .id("root")
            .capture_any_mouse_down(|e, _, _| trace::log(format!("clic ({:?}) en {:?}", e.button, e.position)))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| this.shortcut(e, cx)))
            .child(gpui_component::TitleBar::new().bg(t.surface).border_b_1().border_color(t.border).children(chrome.then(|| self.topbar(&t, cx))))
            .children((chrome && self.offline).then(|| div().px_3().py_1().bg(theme::Tokens::tint(t.warn, 0.18)).text_color(t.warn).text_sm().child("Sin conexión con el servidor: lo que ves puede estar desactualizado.")))
            .child(main)
            .children(chrome.then(|| self.statusbar(&t)))
            // Los avisos se ven en todas las secciones y también en modo foco.
            .child(self.toasts(&t, cx))
    }
}

/// Aviso del sistema. Linux: `notify-send` si existe; si falta o falla, queda la tarjeta y el sonido.
fn notify_system(body: &str) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("notify-send").args(["--app-name=StreamHive", "StreamHive", body]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|mut c| std::thread::spawn(move || c.wait()));
    #[cfg(not(target_os = "linux"))]
    let _ = body;
}

fn main() {
    // Con STREAMHIVE_URL se conecta a un servidor existente (remoto o en LAN); sin ella, la app
    // lanza su propio backend y entra sola.
    let remote = std::env::var("STREAMHIVE_URL").ok().map(|u| Client::new(&u).expect("STREAMHIVE_URL no es una URL válida"));
    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("StreamHive Studio".into()), ..gpui_component::TitleBar::title_bar_options() }),
                window_decorations: Some(gpui::WindowDecorations::Client),
                // Con este id el escritorio (GNOME/KDE) asocia la ventana con `streamhive.desktop` y su icono.
                app_id: Some("streamhive-studio".into()),
                ..Default::default()
            },
            |window, cx| {
                theme::follow_system(window, cx);
                let view = cx.new(|cx| {
                    let mut studio = Studio::new(window, cx);
                    match remote {
                        None => studio.start_local(cx),
                        Some(client) => {
                            studio.client = Some(client);
                            match std::env::var("STREAMHIVE_DESKTOP_TOKEN") {
                                Ok(token) => studio.enter(token, cx),
                                // Sin token (servidor remoto o LAN) se pide la clave.
                                Err(_) => studio.screen = Screen::Login,
                            }
                        }
                    }
                    if let Ok(name) = std::env::var("STREAMHIVE_SECTION") {
                        // Atajo para desarrollo y capturas.
                        studio.section = match name.as_str() {
                            "studio" => Section::Studio,
                            "scenes" => Section::Scenes,
                            "recordings" => Section::Recordings,
                            "invitations" => Section::Invitations,
                            "chat" => Section::Chat,
                            "settings" => Section::Settings,
                            "slates" => {
                                studio.slate_form.kind = match std::env::var("STREAMHIVE_SLATE").as_deref() {
                                    Ok("pause") => SlateKind::Pause,
                                    Ok("end") => SlateKind::End,
                                    _ => SlateKind::Start,
                                };
                                Section::Slates
                            }
                            _ => Section::Destinations,
                        };
                    }
                    studio
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("no se pudo abrir la ventana");
        cx.activate(true);
    });
}

#[cfg(test)]
mod ui_tests {
    use super::{theme, Program, Screen, Snapshot, Studio};
    use gpui::{TestAppContext, VisualTestContext};

    fn snapshot() -> Snapshot {
        let program = serde_json::to_value(Program::default()).unwrap();
        serde_json::from_value(serde_json::json!({"program": program, "server_time_ms": 0, "participants": []})).expect("snapshot de prueba")
    }

    /// Un clic real sobre el botón «Modo estudio» tiene que activar el modo estudio.
    #[gpui::test]
    fn clicking_the_studio_mode_button_toggles_studio_mode(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
        });
        let window = cx.add_window(|window, cx| {
            theme::follow_system(window, cx);
            let mut s = Studio::new(window, cx);
            s.screen = Screen::Main;
            s.snapshot = Some(snapshot());
            s
        });
        let view = window.root(cx).unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let bounds = vcx.debug_bounds("studio-mode-probe");
        assert!(bounds.is_some(), "el botón no está en pantalla");
        let center = bounds.unwrap().center();
        assert!(!view.read_with(&vcx, |s, _| s.studio_mode));
        vcx.simulate_click(center, gpui::Modifiers::none());
        assert!(view.read_with(&vcx, |s, _| s.studio_mode), "el clic no activó el modo estudio");
    }
}
