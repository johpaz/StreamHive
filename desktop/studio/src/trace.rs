//! Diagnóstico opcional: con `STREAMHIVE_TRACE=1` escribe en `/tmp/streamhive-trace.log` los clics que llegan
//! a la ventana, lo que tardan las acciones lentas y los bloqueos del hilo de la interfaz.
use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("STREAMHIVE_TRACE").is_some())
}

pub fn log(msg: impl AsRef<str>) {
    if !enabled() {
        return;
    }
    let t = START.get_or_init(Instant::now).elapsed().as_millis();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("/tmp/streamhive-trace.log") {
        let _ = writeln!(f, "[{t:>7} ms] {}", msg.as_ref());
    }
}
