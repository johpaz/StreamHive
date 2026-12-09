//! StreamHive Studio (GPUI nativo). Fase 2: pantallas sin medios. Por ahora: inicio de sesión y destinos.
mod audio_bus;
mod audio_out;
mod capture;
mod compositor;
mod effects;
mod chat;
mod launcher;
mod live;
mod media_play;
mod settings;
mod slate_art;
mod slates;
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
    focus::focus_after,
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
    focus: bool,
    focus_prev: Option<String>,
    focus_dismissed: Option<String>,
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
        Self { client: None, _backend: None, screen: Screen::Connecting, busy: false, error: None, password, name, url, key, section: Section::Studio, format: OutputFormat::Landscape, focus: false, focus_prev: None, focus_dismissed: None, snapshot: None, offline: false, scene_name, win: window.window_handle(), live: None, images: Default::default(), media_error: None, cam: None, mic: None, media_busy: false, bus: Default::default(), compositor: None, compositor_status: Default::default(), idle_ticks: 0, last_frame: Default::default(), cam_choice: None, effect: Arc::new(std::sync::Mutex::new(effects::Effect::Off)), effect_choice: "off".into(), mic_choice: None, livekit_port: None, chat: Default::default(), slate_form, settings: Default::default(), profile_name, profile_studio, profile_title, rec_path, chat_input, chat_scroll: ScrollHandle::new(), seen: HashSet::new(), seen_ready: false, chimed: HashSet::new(), recordings: vec![], invitations: vec![], new_link: None, rows: vec![], presets: vec![], max: 5, platform: "custom".into() }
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
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
                let alive = this
                    .update(cx, |t, cx| {
                        let Some(live) = &t.live else { return };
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
                        for (id, f) in fresh {
                            t.last_frame.insert(id.clone(), std::time::Instant::now());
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
        // Sesión en marcha (directo o grabación) para decidir el modo foco.
        let session = s.broadcast.as_ref().filter(|b| b.ended.is_none()).map(|b| b.id.clone());
        self.focus = focus_after(self.focus, self.focus_prev.as_deref(), session.as_deref(), self.focus_dismissed.as_deref());
        self.focus_prev = session;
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
        let Some(mut p) = self.program() else { return };
        edit(&mut p);
        let (c, format) = (self.c(), self.format);
        self.call(cx, async move { c.set_program(format, &p).await }, |_, _, _| {});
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
            t.new_link = Some(inv.url);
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
            .map(|a| a.iter().map(|p| Preset { id: text(p, "id"), name: text(p, "name"), needs_url: p["needs_url"].as_bool().unwrap_or(false) }).collect())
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

    fn scenes_view(&self, cx: &mut Context<Self>) -> Div {
        let scenes = self.snapshot.as_ref().map(|s| s.scenes.clone()).unwrap_or_default();
        let list = scenes.iter().fold(v_flex().gap_2(), |col, sc| {
            let (a, u, d) = (sc.id.clone(), sc.id.clone(), sc.id.clone());
            col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(format!("{} · {}", sc.name, if sc.format == OutputFormat::Portrait { "vertical" } else { "horizontal" })))
                    .child(Button::new(SharedString::from(format!("act-{}", sc.id))).primary().small().label("Activar").on_click(cx.listener(move |t, _, _, cx| t.scene_op(a.clone(), SceneOp::Activate, cx))))
                    .child(Button::new(SharedString::from(format!("upd-{}", sc.id))).outline().small().label("Actualizar").on_click(cx.listener(move |t, _, _, cx| t.scene_op(u.clone(), SceneOp::Update, cx))))
                    .child(Button::new(SharedString::from(format!("rm-{}", sc.id))).danger().small().label("Quitar").on_click(cx.listener(move |t, _, _, cx| t.scene_op(d.clone(), SceneOp::Delete, cx)))),
            )
        });
        v_flex()
            .gap_4()
            .w(px(640.))
            .child(div().text_xl().font_semibold().child("Escenas"))
            .child(if scenes.is_empty() { div().child("Aún no hay escenas guardadas.") } else { div().child(list) })
            .child(div().font_semibold().child("Guardar el programa actual"))
            .child(Input::new(&self.scene_name))
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("save-h").primary().label("Guardar horizontal").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.save_scene(OutputFormat::Landscape, w, cx))))
                    .child(Button::new("save-v").outline().label("Guardar vertical").disabled(self.busy).on_click(cx.listener(|t, _, w, cx| t.save_scene(OutputFormat::Portrait, w, cx)))),
            )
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

    fn stage_view(&self) -> Div {
        let Some(p) = self.program() else { return div() };
        let (w, h) = if self.format == OutputFormat::Portrait { (200., 356.) } else { (480., 270.) };
        let c = hex_to_rgb(&p.background);
        let bg = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        let mut stage = div().relative().w(px(w)).h(px(h)).bg(rgb(bg)).border_1().border_color(rgb(0x3a4654)).rounded_md().overflow_hidden();
        for t in stage::tiles(&p, self.format) {
            let (label, fill) = match &t.kind {
                TileKind::Camera(id) => (self.name_of(id), 0x2b6cb0),
                TileKind::Content => ("Contenido".to_string(), 0x4a5568),
            };
            let r = t.rect;
            let stale = match &t.kind {
                TileKind::Camera(id) => self.last_frame.get(id).is_some_and(|at| at.elapsed() > std::time::Duration::from_secs(3)),
                TileKind::Content => false,
            };
            let video = match &t.kind {
                TileKind::Camera(id) => self.images.get(id).cloned(),
                TileKind::Content => None,
            };
            stage = stage.child(
                div()
                    .absolute()
                    .left(px((r.left / 100.0 * w as f64) as f32))
                    .top(px((r.top / 100.0 * h as f64) as f32))
                    .w(px((r.width / 100.0 * w as f64) as f32))
                    .h(px((r.height / 100.0 * h as f64) as f32))
                    .bg(rgb(fill))
                    .rounded_sm()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(gpui::white())
                    .children(video.clone().map(|i| gpui::img(i).absolute().size_full().object_fit(ObjectFit::Cover)))
                    .children(stale.then(|| div().absolute().size_full().bg(rgba(0x000000aa)).flex().items_center().justify_center().child("Sin señal")))
                    .child(if video.is_some() { div().absolute().bottom_1().left_2().px_1().bg(rgba(0x00000099)).rounded_sm().child(label) } else { div().child(label) }),
            );
        }
        if p.identities.is_empty() && p.layout != Layout::Screen {
            stage = stage.flex().items_center().justify_center().text_color(rgb(0x8a97a6)).child("Sin personas en pantalla");
        }
        v_flex().gap_1().child(stage).child(div().text_xs().opacity(0.6).child(match (&self.live, &self.media_error) {
            (Some(_), Some(e)) => format!("Medios: {e}"),
            (Some(_), None) => "Video en vivo de los participantes".to_string(),
            (None, Some(e)) => format!("Sin video: {e}"),
            (None, None) => "Conectando los medios…".to_string(),
        }))
    }

    fn studio_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(p) = self.program() else { return v_flex().child("Cargando…") };
        let snap = self.snapshot.as_ref().unwrap();
        // Emisión
        let session = snap.broadcast.as_ref().filter(|b| b.ended.is_none());
        let status = match session {
            None => "Fuera del aire".to_string(),
            Some(b) => format!("{}{}{}", b.status, if b.live { " · en directo" } else { "" }, if b.recording { " · grabando" } else { "" }),
        };
        let btn = |id: &'static str, label: &'static str, what: Broadcast, primary: bool, cx: &mut Context<Self>| {
            let b = Button::new(id).label(label).disabled(self.busy);
            (if primary { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.broadcast(what, cx)))
        };
        let controls = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(div().font_semibold().child(status))
            .child(div().flex_1())
            .child(btn("go-live", "Iniciar directo", Broadcast::Live, true, cx))
            .child(btn("go-rec", "Grabar", Broadcast::Record, false, cx))
            .child(btn("go-stop", "Terminar", Broadcast::Stop, false, cx))
            .child(Button::new("cam").outline().label(if self.cam.is_some() { "Apagar cámara" } else { "Encender cámara" }).disabled(self.live.is_none() || self.media_busy).on_click(cx.listener(|t, _, _, cx| t.toggle_camera(cx))))
            .child(Button::new("mic").outline().label(match &self.mic { Some(m) => format!("Apagar micrófono · {}%", m.level.load(std::sync::atomic::Ordering::Relaxed) / 10), None => "Encender micrófono".into() }).disabled(self.live.is_none() || self.media_busy).on_click(cx.listener(|t, _, _, cx| t.toggle_mic(cx))))
            .child(Button::new("focus").outline().label(if self.focus { "Salir del foco" } else { "Modo foco" }).on_click(cx.listener(|t, _, _, cx| {
                t.focus = !t.focus;
                t.focus_dismissed = if t.focus { None } else { t.focus_prev.clone() };
                cx.notify();
            })));
        // Composición y formato
        let layouts = [(Layout::Grid, "Cuadrícula"), (Layout::Spotlight, "Protagonista"), (Layout::Featured, "Con acompañantes"), (Layout::Screen, "Contenido")];
        let layout_row = layouts.into_iter().enumerate().fold(h_flex().gap_2().flex_wrap(), |row, (i, (layout, label))| {
            let b = Button::new(SharedString::from(format!("lay-{i}"))).small().label(label);
            let b = if p.layout == layout { b.primary() } else { b.outline() };
            row.child(b.on_click(cx.listener(move |t, _, _, cx| t.edit_program(cx, |p| p.layout = layout.clone()))))
        });
        let modes = [(ContentMode::Side, "Al lado"), (ContentMode::Pip, "Imagen en imagen"), (ContentMode::Full, "Solo contenido")];
        let mode_row = modes.into_iter().enumerate().fold(h_flex().gap_2().flex_wrap(), |row, (i, (mode, label))| {
            let b = Button::new(SharedString::from(format!("mode-{i}"))).small().label(label);
            let b = if p.content_mode == mode { b.primary() } else { b.outline() };
            row.child(b.on_click(cx.listener(move |t, _, _, cx| t.edit_program(cx, |p| p.content_mode = mode.clone()))))
        });
        let formats = h_flex().gap_2().children([(OutputFormat::Landscape, "Horizontal"), (OutputFormat::Portrait, "Vertical")].map(|(f, label)| {
            let b = Button::new(SharedString::from(format!("fmt-{label}"))).small().label(label);
            let b = if self.format == f { b.primary() } else { b.outline() };
            b.on_click(cx.listener(move |t, _, _, cx| {
                t.format = f;
                cx.notify();
            }))
        }));
        // Participantes: el anfitrión y quienes entraron por invitación.
        let mut people: Vec<(String, String, String)> = vec![("host".into(), self.name_of("host"), "admitted".into())];
        people.extend(snap.participants.iter().map(|q| (q.id.clone(), self.name_of(&q.id), q.status.clone())));
        let rows = people.into_iter().fold(v_flex().gap_2(), |col, (id, name, status)| {
            let on = p.identities.contains(&id);
            let (a, b, c2, d, lead) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
            let is_lead = p.spotlight.as_deref() == Some(id.as_str());
            let mut row = h_flex().gap_2().items_center().child(div().flex_1().child(format!("{name}{}", if status == "waiting" { " · en espera" } else { "" })));
            if status == "waiting" {
                row = row.child(Button::new(SharedString::from(format!("adm-{id}"))).primary().small().label("Admitir").on_click(cx.listener(move |t, _, _, cx| t.participant(a.clone(), ParticipantAction::Admit, cx))));
            } else {
                row = row.child(Button::new(SharedString::from(format!("scr-{id}"))).small().label(if on { "Quitar de pantalla" } else { "Poner en pantalla" }).outline().on_click(cx.listener(move |t, _, _, cx| t.toggle_on_screen(b.clone(), cx))));
                row = row.child(Button::new(SharedString::from(format!("lead-{id}"))).small().ghost().label(if is_lead { "Protagonista ✓" } else { "Protagonista" }).on_click(cx.listener(move |t, _, _, cx| t.make_lead(lead.clone(), cx))));
                if id != "host" {
                    row = row.child(Button::new(SharedString::from(format!("wt-{id}"))).small().ghost().label("A espera").on_click(cx.listener(move |t, _, _, cx| t.participant(c2.clone(), ParticipantAction::Wait, cx))));
                }
            }
            if id != "host" {
                row = row.child(Button::new(SharedString::from(format!("rm-p-{id}"))).small().danger().label("Retirar").on_click(cx.listener(move |t, _, _, cx| t.participant(d.clone(), ParticipantAction::Remove, cx))));
            }
            col.child(row)
        });
        // Pantallas de inicio, pausa y fin
        let air = snap.active_slate.as_ref().map(|a| slate_name(a.kind));
        let slates = h_flex()
            .gap_2()
            .items_center()
            .children([SlateKind::Start, SlateKind::Pause, SlateKind::End].map(|k| {
                let b = Button::new(SharedString::from(format!("sl-{}", slate_name(k)))).small().label(slate_name(k));
                (if air == Some(slate_name(k)) { b.primary() } else { b.outline() }).on_click(cx.listener(move |t, _, _, cx| t.slate(Some(k), cx)))
            }))
            .child(Button::new("sl-hide").small().ghost().label("Ocultar").disabled(air.is_none()).on_click(cx.listener(|t, _, _, cx| t.slate(None, cx))));
        let quick: Vec<_> = snap.scenes.iter().filter(|sc| sc.format == self.format).collect();
        let scenes_row = quick.iter().fold(h_flex().gap_2().flex_wrap(), |row, sc| {
            let id = sc.id.clone();
            row.child(Button::new(SharedString::from(format!("qs-{}", sc.id))).small().outline().label(sc.name.clone()).on_click(cx.listener(move |t, _, _, cx| t.scene_op(id.clone(), SceneOp::Activate, cx))))
        });
        v_flex()
            .gap_4()
            .w_full()
            .max_w(px(860.))
            .child(controls)
            .children((!quick.is_empty()).then(|| v_flex().gap_2().child(div().font_semibold().child("Escenas")).child(scenes_row)))
            .child(h_flex().gap_6().flex_wrap().items_start().child(self.stage_view()).child(v_flex().gap_3().w(px(320.)).child(div().font_semibold().child("Formato")).child(formats).child(div().font_semibold().child("Composición")).child(layout_row).child(div().font_semibold().child("Contenido")).child(mode_row).child(div().font_semibold().child("Pantallas")).child(slates)))
            .child(div().font_semibold().child("Personas"))
            .child(rows)
    }

    fn recordings_view(&self, cx: &mut Context<Self>) -> Div {
        let list = self.recordings.iter().fold(v_flex().gap_2(), |col, r| {
            let id = r["id"].as_str().unwrap_or_default().to_owned();
            let detail = format!("{} · {} · {}", format_bytes(r["bytes"].as_u64().unwrap_or(0)), format_countdown(r["duration"].as_f64().unwrap_or(0.0)), r["status"].as_str().unwrap_or(""));
            col.child(
                h_flex().gap_2().items_center().child(
                    v_flex().flex_1().child(r["filename"].as_str().unwrap_or("").to_owned()).child(div().text_sm().opacity(0.7).child(detail)).child(div().text_sm().opacity(0.7).child(r["location"].as_str().unwrap_or("").to_owned())),
                )
                .child(Button::new(SharedString::from(format!("rec-{id}"))).danger().small().label("Quitar").on_click(cx.listener(move |t, _, _, cx| t.delete_recording(id.clone(), cx)))),
            )
        });
        v_flex().gap_4().w(px(640.)).child(div().text_xl().font_semibold().child("Grabaciones")).child(if self.recordings.is_empty() { div().child("Aún no hay grabaciones.") } else { div().child(list) })
    }

    fn invitations_view(&self, cx: &mut Context<Self>) -> Div {
        let list = self.invitations.iter().fold(v_flex().gap_2(), |col, i| {
            let id = i.id.clone();
            let state = if i.revoked { "revocada" } else { "vigente" };
            col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(format!("Invitación {} · {state}", &i.id[..i.id.len().min(8)])))
                    .child(Button::new(SharedString::from(format!("inv-{}", i.id))).danger().small().label("Revocar").disabled(i.revoked).on_click(cx.listener(move |t, _, _, cx| t.revoke_invitation(id.clone(), cx)))),
            )
        });
        let link = self.new_link.clone().map(|url| {
            let copy = url.clone();
            v_flex()
                .gap_2()
                .child(div().font_semibold().child("Enlace nuevo (cópialo ahora: no volverá a mostrarse)"))
                .child(div().text_sm().child(url))
                .child(Button::new("copy-link").outline().small().label("Copiar enlace").on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
        });
        v_flex()
            .gap_4()
            .w(px(640.))
            .child(div().text_xl().font_semibold().child("Invitaciones"))
            .child(Button::new("new-invite").primary().label("Crear enlace de invitación").disabled(self.busy).on_click(cx.listener(|t, _, _, cx| t.create_invitation(cx))))
            .children(link)
            .child(if self.invitations.is_empty() { div().child("Aún no hay invitaciones.") } else { div().child(list) })
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, label: &'static str, section: Section, cx: &mut Context<Self>| {
            let b = Button::new(id).label(label).w_full();
            let b = if self.section == section { b.primary() } else { b.ghost() };
            b.on_click(cx.listener(move |t, _, _, cx| {
                t.section = section;
                t.error = None;
                cx.notify();
            }))
        };
        v_flex()
            .w(px(180.))
            .h_full()
            .p_3()
            .gap_1()
            .child(div().font_semibold().pb_2().child("StreamHive"))
            .child(item("nav-studio", "Estudio", Section::Studio, cx))
            .child(item("nav-dest", "Destinos", Section::Destinations, cx))
            .child(item("nav-scenes", "Escenas", Section::Scenes, cx))
            .child(item("nav-rec", "Grabaciones", Section::Recordings, cx))
            .child(item("nav-inv", "Invitaciones", Section::Invitations, cx))
            .child(item("nav-chat", "Chat", Section::Chat, cx))
            .child({
                let b = Button::new("nav-slates").label("Pantallas").w_full();
                (if self.section == Section::Slates { b.primary() } else { b.ghost() }).on_click(cx.listener(|t, _, w, cx| t.open_slate(t.slate_form.kind, w, cx)))
            })
            .child({
                let b = Button::new("nav-settings").label("Ajustes").w_full();
                (if self.section == Section::Settings { b.primary() } else { b.ghost() }).on_click(cx.listener(|t, _, w, cx| t.open_settings(w, cx)))
            })
            .child(div().flex_1())
            .children(self.offline.then(|| div().text_sm().text_color(gpui::red()).child("Sin conexión: los datos pueden estar desactualizados")))
    }

    fn destinations_view(&self, cx: &mut Context<Self>) -> Div {
        let list = self.rows.iter().fold(v_flex().gap_2(), |col, r| {
            let (id, id2, on) = (r.id.clone(), r.id.clone(), r.enabled);
            col.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_1().child(format!("{} · {} · {}", r.name, r.platform, if r.format == "portrait" { "vertical" } else { "horizontal" })))
                    .child(Switch::new(SharedString::from(format!("on-{}", r.id))).checked(on).on_click(cx.listener(move |t, v: &bool, _, cx| t.toggle(id.clone(), *v, cx))))
                    .child(Button::new(SharedString::from(format!("del-{}", r.id))).danger().small().label("Quitar").on_click(cx.listener(move |t, _, _, cx| t.remove(id2.clone(), cx)))),
            )
        });
        let needs_url = self.presets.iter().find(|p| p.id == self.platform).is_none_or(|p| p.needs_url);
        let presets = self.presets.iter().chain(std::iter::once(&Preset { id: "custom".into(), name: "Personalizado".into(), needs_url: true })).fold(h_flex().gap_2().flex_wrap(), |row, p| {
            let id = p.id.clone();
            let b = Button::new(SharedString::from(format!("p-{}", p.id))).small().label(p.name.clone());
            let b = if self.platform == p.id { b.primary() } else { b.outline() };
            row.child(b.on_click(cx.listener(move |t, _, _, cx| {
                t.platform = id.clone();
                cx.notify();
            })))
        });
        let full = self.rows.len() >= self.max;
        v_flex()
            .gap_4()
            .w(px(640.))
            .child(div().text_xl().font_semibold().child("Destinos de transmisión"))
            .child(if self.rows.is_empty() { div().child("Aún no hay destinos.") } else { div().child(list) })
            .child(div().font_semibold().child("Añadir destino"))
            .child(presets)
            .child(Input::new(&self.name))
            .children(needs_url.then(|| Input::new(&self.url)))
            .child(Input::new(&self.key))
            .child(Button::new("add").primary().label(if full { "Máximo de destinos alcanzado" } else { "Añadir" }).disabled(full || self.busy).on_click(cx.listener(|t, _, w, cx| t.add(w, cx))))
    }
}

impl Render for Studio {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let page = v_flex()
            .id("page")
            .overflow_y_scroll()
            .flex_1()
            .h_full()
            .p_8()
            .gap_4()
            .items_center()
            .child(content)
            .children(self.error.clone().map(|e| div().text_color(gpui::red()).child(e)));
        let main = if self.screen == Screen::Main && !self.focus { h_flex().flex_1().min_h_0().child(self.sidebar(cx)).child(page) } else { h_flex().flex_1().min_h_0().child(page) };
        // La alerta de llegada se ve en todas las secciones y también en modo foco.
        let alerts = if self.screen == Screen::Main { self.arrivals() } else { vec![] };
        let banner = alerts.into_iter().fold(v_flex(), |col, w| {
            let (a, d) = (w.id.clone(), w.id.clone());
            col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_2()
                    .bg(rgb(0xfff4d6))
                    .text_color(rgb(0x3d2f00))
                    .child(div().flex_1().child(format!("{} espera para entrar", w.name)))
                    .child(Button::new(SharedString::from(format!("al-adm-{}", w.id))).primary().small().label("Admitir").on_click(cx.listener(move |t, _, _, cx| {
                        t.participant(a.clone(), ParticipantAction::Admit, cx);
                        t.dismiss_arrival(a.clone(), cx);
                    })))
                    .child(Button::new(SharedString::from(format!("al-ok-{}", w.id))).ghost().small().label("Descartar").on_click(cx.listener(move |t, _, _, cx| t.dismiss_arrival(d.clone(), cx)))),
            )
        });
        v_flex().size_full().child(banner).child(main)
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
    Application::new().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("StreamHive Studio".into()), ..Default::default() }),
                ..Default::default()
            },
            |window, cx| {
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
