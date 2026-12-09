//! Puente entre GPUI y el cliente de red (tokio): la red corre en su propio runtime y la UI
//! espera el resultado con `cx.spawn`, sin bloquear nunca el hilo de la interfaz.
use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::Runtime;

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("runtime de red"))
}

/// Ejecuta `fut` en el runtime de red. Si la tarea se cancela o entra en pánico devuelve `None`.
pub async fn run<T: Send + 'static>(fut: impl Future<Output = T> + Send + 'static) -> Option<T> {
    runtime().spawn(fut).await.ok()
}

/// Tarea de fondo que se aborta al soltarla.
pub struct Background(tokio::task::JoinHandle<()>);
impl Drop for Background {
    fn drop(&mut self) {
        self.0.abort();
    }
}
/// Lanza `fut` en el runtime de red; vive hasta soltar el valor devuelto. Debe llamarse desde un hilo cualquiera.
pub fn spawn_background(fut: impl Future<Output = ()> + Send + 'static) -> Background {
    Background(runtime().spawn(fut))
}
