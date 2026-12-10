//! Diagnóstico ligero (activo por defecto; `STREAMHIVE_TRACE=0` lo apaga): escribe en `/tmp/streamhive-trace.log` los clics que llegan
//! a la ventana, lo que tardan las acciones lentas y los bloqueos del hilo de la interfaz.
use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("STREAMHIVE_TRACE").map(|v| v != "0").unwrap_or(true);
        if on {
            // Cada arranque empieza un registro nuevo.
            let _ = std::fs::write("/tmp/streamhive-trace.log", "");
        }
        on
    })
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
