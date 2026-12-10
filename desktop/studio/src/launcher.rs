//! Arranque del backend local (lo que hace `desktop/electron/main.js`): secretos persistentes,
//! puerto libre, backend como proceso hijo con un token de entrada nuevo en cada arranque, y cierre
//! del hijo al salir. LiveKit y el motor de medios llegan con la Fase 3.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::{Child, Command};

#[derive(Serialize, Deserialize, Clone)]
pub struct Secrets {
    pub admin_password: String,
    pub session_secret: String,
    pub master_key: String,
    pub livekit_key: String,
    pub livekit_secret: String,
}

fn random(bytes: usize) -> Vec<u8> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).expect("sin fuente de aleatoriedad del sistema");
    b
}
fn hex(bytes: usize) -> String {
    random(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Lee los secretos de `dir/secrets.json` o los crea (solo lectura/escritura del dueño).
/// Se conservan entre arranques: la clave maestra cifra las claves de transmisión guardadas.
pub fn secrets(dir: &Path) -> std::io::Result<Secrets> {
    let file = dir.join("secrets.json");
    if let Ok(text) = std::fs::read_to_string(&file) {
        if let Ok(s) = serde_json::from_str::<Secrets>(&text) {
            return Ok(s);
        }
    }
    use base64::Engine;
    let s = Secrets {
        admin_password: hex(10),
        session_secret: hex(32),
        master_key: base64::engine::general_purpose::STANDARD.encode(random(32)),
        livekit_key: format!("sh{}", hex(6)),
        livekit_secret: hex(32),
    };
    std::fs::create_dir_all(dir)?;
    write_private(&file, serde_json::to_string(&s).expect("serializar").as_bytes())?;
    Ok(s)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)?.write_all(bytes)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}
/// Carpeta de datos de la app (base de datos, secretos, archivos).
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("STREAMHIVE_DATA") {
        return d.into();
    }
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home).join("StreamHive")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/StreamHive")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("streamhive")
    }
}
/// Carpeta predeterminada de las grabaciones.
pub fn recordings_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("STREAMHIVE_RECORDINGS") {
        return d.into();
    }
    home().join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" }).join("StreamHive")
}

/// El binario del backend: `STREAMHIVE_BACKEND_BIN`, o `streamhive` junto a este ejecutable.
pub fn backend_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("STREAMHIVE_BACKEND_BIN") {
        return p.into();
    }
    let name = if cfg!(windows) { "streamhive.exe" } else { "streamhive" };
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name))).unwrap_or_else(|| name.into())
}

/// Busca `rel` junto al ejecutable o en las carpetas de arriba (hasta 5 niveles), como `livekit_bin`.
fn near_exe(rels: &[&str], want_dir: bool) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    for _ in 0..5 {
        let d = dir?;
        for rel in rels {
            let c = d.join(rel);
            if if want_dir { c.is_dir() } else { c.is_file() } {
                return Some(c);
            }
        }
        dir = d.parent();
    }
    None
}

/// Carpeta con la web que ven los invitados (enlace de invitación): `STREAMHIVE_WEB`, o `web` junto al
/// ejecutable (paquete) o `frontend/dist` (árbol de desarrollo). Sin ella el backend no sirve la página de invitados.
pub fn web_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("STREAMHIVE_WEB") {
        return Some(p.into());
    }
    near_exe(&["web", "frontend/dist"], true)
}

/// ffmpeg para el compositor y la reproducción de medios: `FFMPEG_BIN`, `ffmpeg` junto al ejecutable
/// (paquete), o el del sistema.
pub fn ffmpeg_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("FFMPEG_BIN") {
        return p.into();
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    near_exe(&[name, &format!("bin/{name}")], false).unwrap_or_else(|| name.into())
}

/// Backend en marcha. Al soltarlo (o al cerrar la app) el proceso hijo se termina.
pub struct Backend {
    pub base: String,
    /// Token de entrada sin clave; solo vale para este arranque.
    pub token: String,
    /// Puerto de señalización de LiveKit, si se pudo lanzar (sin él no hay medios en vivo).
    pub livekit_port: Option<u16>,
    /// Dirección HTTPS para invitados de la red local, si ese modo está activo.
    pub lan_origin: Option<String>,
    _child: Child,
    _livekit: Option<Child>,
}

pub struct Options {
    pub bin: PathBuf,
    pub data: PathBuf,
    pub recordings: PathBuf,
    /// Binario de `livekit-server`; sin él el backend arranca pero no hay audio ni video.
    pub livekit: Option<PathBuf>,
    /// Invitados desde la red local (HTTPS con certificado propio).
    pub lan: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { bin: backend_bin(), data: data_dir(), recordings: recordings_dir(), livekit: livekit_bin(), lan: lan_enabled() }
    }
}

/// `STREAMHIVE_LIVEKIT_BIN`, `livekit-server` junto al ejecutable, o `runtime/bin/livekit-server`
/// subiendo desde el ejecutable (el árbol de desarrollo, donde lo instala `scripts/install-livekit.mjs`).
pub fn livekit_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("STREAMHIVE_LIVEKIT_BIN") {
        return Some(p.into());
    }
    let name = if cfg!(windows) { "livekit-server.exe" } else { "livekit-server" };
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    for _ in 0..5 {
        let d = dir?;
        for candidate in [d.join(name), d.join("runtime/bin").join(name)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        dir = d.parent();
    }
    None
}

/// Un puerto base `p` con `p` (TCP, señalización), `p + 1` (TCP, ICE) y `p + 2` (UDP, medios) libres.
fn media_port() -> Option<u16> {
    (0..50u16).map(|i| 17880 + i * 3).find(|&p| {
        std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() && std::net::TcpListener::bind(("127.0.0.1", p + 1)).is_ok() && std::net::UdpSocket::bind(("127.0.0.1", p + 2)).is_ok()
    })
}

/// Si la app muere sin poder limpiar (señal, fallo), el kernel termina también al proceso hijo.
/// Windows y macOS necesitan otro mecanismo (objeto de trabajo / vigilancia del padre): Fase 6.
pub fn die_with_parent(command: &mut Command, signal: i32) {
    #[cfg(target_os = "linux")]
    unsafe {
        command.pre_exec(move || {
            // SAFETY: solo llama a prctl, que es seguro entre fork y exec.
            if libc::prctl(libc::PR_SET_PDEATHSIG, signal) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (command, signal);
}

/// Puerto HTTPS de la red local.
pub const LAN_TLS_PORT: u16 = 8443;

fn lan_pref_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("streamhive-studio").join("lan"))
}
/// ¿Se eligió abrir la app a invitados de la red local? (`STREAMHIVE_LAN=1` lo fuerza.)
pub fn lan_enabled() -> bool {
    std::env::var("STREAMHIVE_LAN").is_ok_and(|v| v == "1") || lan_pref_path().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| s.trim() == "1")
}
pub fn set_lan_enabled(on: bool) -> std::io::Result<()> {
    let Some(p) = lan_pref_path() else { return Ok(()) };
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, if on { "1" } else { "0" })
}
/// IPv4 de este equipo en la red local (sin enviar nada: solo consulta la ruta de salida).
pub fn lan_ip() -> Option<std::net::Ipv4Addr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}
/// Dirección que verán los invitados (`https://IP:8443`) si el modo está activo y hay red.
pub fn lan_origin(on: bool, ip: Option<std::net::Ipv4Addr>) -> Option<String> {
    on.then_some(ip?).map(|ip| format!("https://{ip}:{LAN_TLS_PORT}"))
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

async fn healthy(port: u16) -> bool {
    http_ok(port, "/healthz").await
}
async fn http_ok(port: u16, path: &str) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(mut s) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else { return false };
    if s.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).await.is_err() {
        return false;
    }
    let mut body = String::new();
    s.read_to_string(&mut body).await.is_ok() && body.starts_with("HTTP/1.1 200")
}

/// Lanza el backend y espera (hasta 20 s) a que responda. Si el proceso muere antes, el error
/// dice cómo terminó.
pub async fn start(o: Options) -> Result<Backend, String> {
    std::fs::create_dir_all(&o.data).and_then(|_| std::fs::create_dir_all(&o.recordings)).map_err(|e| format!("No se pudieron crear las carpetas de datos: {e}"))?;
    let sec = secrets(&o.data).map_err(|e| format!("No se pudieron guardar los secretos: {e}"))?;
    let port = match std::env::var("STREAMHIVE_PORT").ok().and_then(|p| p.parse().ok()) {
        Some(p) => p,
        None => free_port().map_err(|e| format!("No hay puertos libres: {e}"))?,
    };
    let base = format!("http://localhost:{port}");
    let token = hex(32);
    let ip = lan_ip();
    let lan = lan_origin(o.lan, ip);
    // LiveKit primero: el backend le habla por HTTP en cuanto arranca.
    let (livekit, livekit_port) = match (&o.livekit, media_port()) {
        (Some(bin), Some(p)) if bin.is_file() => {
            let config = o.data.join("livekit.yaml");
            std::fs::write(&config, format!("port: {p}\nbind_addresses:\n  - 127.0.0.1\nrtc:\n  tcp_port: {}\n  udp_port: {}\n  use_external_ip: false\nkeys:\n  {}: {}\n", p + 1, p + 2, sec.livekit_key, sec.livekit_secret)).map_err(|e| format!("No se pudo escribir la configuración de LiveKit: {e}"))?;
            let mut lk = Command::new(bin);
            let node_ip = lan.as_ref().and(lan_ip()).map(|i| i.to_string()).unwrap_or_else(|| "127.0.0.1".into());
            lk.arg("--config").arg(&config).args(["--node-ip", &node_ip]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
            // LiveKit no guarda estado y espera a vaciar sus salas con SIGTERM: se le mata directamente.
            die_with_parent(&mut lk, 9 /* SIGKILL */);
            let child = lk.spawn().map_err(|e| format!("No se pudo lanzar LiveKit ({}): {e}", bin.display()))?;
            (Some(child), Some(p))
        }
        _ => (None, None),
    };
    let mut command = Command::new(&o.bin);
    command
        .env("ENGINE", "ffmpeg")
        .env("FFMPEG_BIN", ffmpeg_bin())
        .env("DATA_DIR", &o.data)
        .env("RECORDINGS_DIR", &o.recordings)
        .env("LISTEN_ADDR", format!("127.0.0.1:{port}"))
        .env("PUBLIC_ORIGIN", &base)
        .env("RENDERER_URL", format!("{base}/render"))
        .env("LIVEKIT_INTERNAL_URL", format!("http://127.0.0.1:{}", livekit_port.unwrap_or(1)))
        .env("LIVEKIT_PUBLIC_URL", "auto")
        .env("LIVEKIT_API_KEY", &sec.livekit_key)
        .env("LIVEKIT_API_SECRET", &sec.livekit_secret)
        .env("STREAMHIVE_APP_PID", std::process::id().to_string())
        .env("ADMIN_PASSWORD", &sec.admin_password)
        .env("SESSION_SECRET", &sec.session_secret)
        .env("MASTER_KEY", &sec.master_key)
        .env("DESKTOP_AUTOLOGIN_TOKEN", &token)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if let (Some(origin), Some(ip)) = (&lan, ip) {
        // Sin HTTPS los navegadores no dan cámara ni micrófono fuera de localhost.
        command.env("TLS_PORT", LAN_TLS_PORT.to_string()).env("TLS_NAMES", format!("{ip},localhost,127.0.0.1")).env("EXTRA_ORIGINS", origin).env("INVITE_ORIGIN", origin);
    }
    if let Some(web) = web_dir() {
        command.env("STATIC_DIR", web);
    }
    die_with_parent(&mut command, 15 /* SIGTERM */);
    let mut child = command
        .spawn()
        .map_err(|e| format!("No se pudo lanzar el backend ({}): {e}", o.bin.display()))?;
    for _ in 0..80 {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("El backend terminó al arrancar ({status})"));
        }
        if healthy(port).await {
            return Ok(Backend { base, token, livekit_port, lan_origin: lan, _child: child, _livekit: livekit });
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("El backend no respondió a tiempo".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ffmpeg_falls_back_to_the_system_one_and_the_web_dir_is_optional() {
        if std::env::var_os("FFMPEG_BIN").is_none() {
            let name = ffmpeg_bin();
            assert!(name.file_name().is_some_and(|n| n.to_string_lossy().starts_with("ffmpeg")), "{name:?}");
        }
        // Nunca entra en pánico aunque no haya carpeta web (entonces el backend simplemente no sirve invitados).
        let _ = web_dir();
    }

    use super::*;
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("streamhive-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn secrets_are_created_once_and_kept_between_runs() {
        let dir = temp("secrets");
        let a = secrets(&dir).unwrap();
        let b = secrets(&dir).unwrap();
        assert_eq!(a.master_key, b.master_key, "la clave maestra no puede cambiar: cifra los destinos guardados");
        assert_eq!(a.session_secret, b.session_secret);
        assert!(a.session_secret.len() >= 32, "el backend exige 32 caracteres como mínimo");
        use base64::Engine;
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(&a.master_key).unwrap().len(), 32);
        assert_ne!(a.session_secret, hex(32), "deben ser aleatorios");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_secrets_file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("perms");
        secrets(&dir).unwrap();
        let mode = std::fs::metadata(dir.join("secrets.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_secrets_file_is_replaced_not_trusted() {
        let dir = temp("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("secrets.json"), "{ roto").unwrap();
        assert!(secrets(&dir).unwrap().session_secret.len() >= 32);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_missing_backend_binary_is_a_clear_error() {
        let o = Options { bin: "/no/existe/streamhive".into(), data: temp("missing"), recordings: temp("missing-rec"), livekit: None , lan: false };
        let e = start(o).await.err().expect("debe fallar");
        assert!(e.contains("No se pudo lanzar el backend"), "{e}");
    }

    #[tokio::test]
    async fn a_backend_that_dies_at_startup_is_reported_not_waited_for() {
        // `false` termina al instante con código 1: no hay que esperar los 20 s.
        let o = Options { bin: "false".into(), data: temp("dies"), recordings: temp("dies-rec"), livekit: None , lan: false };
        let t = std::time::Instant::now();
        let e = start(o).await.err().expect("debe fallar");
        assert!(e.contains("terminó al arrancar"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    /// Con el backend real: `STREAMHIVE_BIN=$PWD/target/debug/streamhive cargo test -p streamhive-studio -- --ignored`.
    #[tokio::test]
    #[ignore = "necesita STREAMHIVE_BIN"]
    async fn the_real_backend_starts_and_accepts_its_token() {
        let o = Options { bin: std::env::var("STREAMHIVE_BIN").expect("STREAMHIVE_BIN").into(), data: temp("real"), recordings: temp("real-rec"), livekit: livekit_bin() , lan: false };
        let (data, rec) = (o.data.clone(), o.recordings.clone());
        let b = start(o).await.expect("arranque");
        let c = streamhive_client::Client::new(&b.base).unwrap();
        assert!(c.studio().await.is_err(), "sin entrar no hay sesión");
        c.desktop_enter(&b.token).await.expect("el token de este arranque entra");
        assert!(c.studio().await.is_ok());
        let port = b.base.rsplit(':').next().unwrap().parse::<u16>().unwrap();
        let lk = b.livekit_port;
        if livekit_bin().is_some() {
            let p = lk.expect("hay binario de LiveKit: debe haberse lanzado");
            let mut up = false;
            for _ in 0..40 {
                if http_ok(p, "/").await {
                    up = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(up, "LiveKit debe responder en su puerto");
        }
        drop(b);
        if let Some(p) = lk {
            let mut gone = false;
            for _ in 0..40 {
                if !http_ok(p, "/").await {
                    gone = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(gone, "LiveKit debe cerrarse con la app");
        }
        // Al soltar el Backend, el proceso hijo debe morir.
        let mut gone = false;
        for _ in 0..40 {
            if !healthy(port).await {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(gone, "el backend debe cerrarse con la app");
        let _ = std::fs::remove_dir_all(data);
        let _ = std::fs::remove_dir_all(rec);
    }
}

#[cfg(test)]
mod lan_tests {
    use super::*;
    #[test]
    fn lan_origin_needs_the_mode_on_and_a_network() {
        let ip: std::net::Ipv4Addr = "192.168.1.20".parse().unwrap();
        assert_eq!(lan_origin(true, Some(ip)).as_deref(), Some("https://192.168.1.20:8443"));
        assert_eq!(lan_origin(false, Some(ip)), None);
        assert_eq!(lan_origin(true, None), None);
    }
}
