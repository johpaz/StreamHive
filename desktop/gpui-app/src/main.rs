mod video;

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

fn main() {
    // Sin LIVEKIT_URL/LIVEKIT_TOKEN la ventana abre igual, solo sin video.
    let rx = match (std::env::var("LIVEKIT_URL"), std::env::var("LIVEKIT_TOKEN")) {
        (Ok(url), Ok(token)) => Some(video::spawn_receiver(url, token)),
        _ => None,
    };
    let status = if rx.is_some() {
        "Conectando a LiveKit…".to_string()
    } else {
        "Define LIVEKIT_URL y LIVEKIT_TOKEN para recibir video".to_string()
    };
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
        if let (Some(rx), Some(view)) = (rx, handle) {
            cx.spawn(async move |cx| loop {
                cx.background_executor().timer(Duration::from_millis(8)).await;
                // Se queda con el frame más reciente.
                let Some(latest) = std::iter::from_fn(|| rx.try_recv().ok()).last() else { continue };
                let Some(buf) = image::RgbaImage::from_raw(latest.width, latest.height, latest.data) else { continue };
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
