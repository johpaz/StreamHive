mod video;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::{Arc as StdArc, Mutex};

use gpui::{
    div, img, prelude::*, px, rgb, size, App, Application, Bounds, Context, ObjectFit, RenderImage,
    Window, WindowBounds, WindowOptions,
};
use std::{sync::Arc, time::Duration};

struct Spike {
    frame: Option<Arc<RenderImage>>,
    status: String,
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.frame {
            Some(f) => div().size_full().child(img(f.clone()).size_full().object_fit(ObjectFit::Contain)),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap_2()
                .child(div().text_xl().text_color(rgb(0xf5c542)).child("StreamHive · GPUI spike"))
                .child(div().text_sm().text_color(rgb(0x9aa4b2)).child(self.status.clone())),
        };
        div().size_full().bg(rgb(0x101418)).child(body)
    }
}

/// Reproduce el audio mono de 48 kHz del SFU por la salida predeterminada. Mantiene ~60 ms de
/// búfer: si se acumula más (el hilo de audio va rápido), descarta lo más viejo para no acumular
/// latencia; si se vacía, reproduce silencio.
fn play_audio(rx: std::sync::mpsc::Receiver<Vec<f32>>) {
    let queue: StdArc<Mutex<VecDeque<f32>>> = StdArc::new(Mutex::new(VecDeque::new()));
    let q = queue.clone();
    std::thread::spawn(move || {
        while let Ok(chunk) = rx.recv() {
            let mut q = q.lock().unwrap();
            q.extend(chunk);
            let max = 48_000 / 10; // 100 ms
            if q.len() > max {
                let drop = q.len() - 2_880; // vuelve a ~60 ms
                q.drain(..drop);
            }
        }
    });
    let Some(dev) = cpal::default_host().default_output_device() else {
        return eprintln!("audio: sin dispositivo de salida");
    };
    let cfg = match dev.default_output_config() {
        Ok(c) => c,
        Err(e) => return eprintln!("audio: {e}"),
    };
    if cfg.sample_rate() != 48_000 {
        return eprintln!("audio: la salida va a {} Hz; falta remuestrear (solo 48 kHz por ahora)", cfg.sample_rate());
    }
    let ch = cfg.channels() as usize;
    let (played, underruns) = (StdArc::new(std::sync::atomic::AtomicU64::new(0)), StdArc::new(std::sync::atomic::AtomicU64::new(0)));
    let (p2, u2) = (played.clone(), underruns.clone());
    let stream = dev.build_output_stream(
        cfg.config(),
        move |out: &mut [f32], _| {
            let mut q = queue.lock().unwrap();
            for frame in out.chunks_mut(ch) {
                let s = match q.pop_front() {
                    Some(s) => { p2.fetch_add(1, std::sync::atomic::Ordering::Relaxed); s }
                    None => { u2.fetch_add(1, std::sync::atomic::Ordering::Relaxed); 0.0 }
                };
                frame.fill(s);
            }
        },
        |e| eprintln!("audio: {e}"),
        None,
    );
    match stream {
        Ok(st) => {
            let _ = st.play();
            std::thread::spawn(move || {
                let _keep = st; // el stream de cpal debe seguir vivo
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    eprintln!("audio: {} muestras reproducidas, {} de silencio por falta de datos", played.swap(0, std::sync::atomic::Ordering::Relaxed), underruns.swap(0, std::sync::atomic::Ordering::Relaxed));
                }
            });
        }
        Err(e) => eprintln!("audio: no se pudo abrir la salida: {e}"),
    }
}

fn main() {
    // Fuente de video: SFU propio (SFU_URL=host:puerto) o LiveKit (LIVEKIT_URL + LIVEKIT_TOKEN).
    // Sin ninguna, la ventana abre igual, solo sin video. Ambas entregan (ancho, alto, BGRA).
    type Next = Box<dyn FnMut() -> Option<(u32, u32, Vec<u8>)> + Send>;
    let (next, status): (Option<Next>, &str) = if let Ok(addr) = std::env::var("SFU_URL") {
        let (rx, audio) = streamhive_sfu_client::spawn_av(addr, Some(Duration::from_secs(2)));
        play_audio(audio);
        let f: Next = Box::new(move || {
            std::iter::from_fn(|| rx.try_recv().ok()).last().map(|f| (f.width, f.height, f.bgra))
        });
        (Some(f), "Conectando al SFU de StreamHive…")
    } else if let (Ok(url), Ok(token)) = (std::env::var("LIVEKIT_URL"), std::env::var("LIVEKIT_TOKEN")) {
        let rx = video::spawn_receiver(url, token);
        let f: Next = Box::new(move || {
            std::iter::from_fn(|| rx.try_recv().ok()).last().map(|f| (f.width, f.height, f.data))
        });
        (Some(f), "Conectando a LiveKit…")
    } else {
        (None, "Define SFU_URL, o LIVEKIT_URL y LIVEKIT_TOKEN, para recibir video")
    };
    let status = status.to_string();
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(960.), px(540.)), cx);
        let mut handle = None;
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| {
                let view = cx.new(|_| Spike { frame: None, status });
                handle = Some(view.clone());
                view
            },
        )
        .expect("no se pudo abrir la ventana");
        if let (Some(mut next), Some(view)) = (next, handle) {
            cx.spawn(async move |cx| loop {
                cx.background_executor().timer(Duration::from_millis(8)).await;
                // Se queda con el frame más reciente.
                let Some((w, h, data)) = next() else { continue };
                let Some(buf) = image::RgbaImage::from_raw(w, h, data) else { continue };
                let render = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
                if view.update(cx, |s, cx| { s.frame = Some(render); cx.notify(); }).is_err() {
                    break;
                }
            })
            .detach();
        }
        cx.activate(true);
    });
}
