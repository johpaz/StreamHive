//! Publica al SFU de StreamHive desde Rust: cámara (nokhwa) o patrón sintético (SYNTH=1),
//! codificada a VP8 con `vp8-encoder`. Sin navegador, sin libwebrtc.
//! Uso: SFU_URL=127.0.0.1:3000 [SYNTH=1] [W=1280 H=720 FPS=30 BITRATE_KBPS=2000] native-pub
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
use nokhwa::Camera;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use streamhive_sfu_client::publish::{self, I420Frame};

fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// RGB24 -> I420 planar contiguo (BT.601 limitado).
fn rgb_to_i420(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (cw, ch) = ((w + 1) / 2, (h + 1) / 2);
    let mut out = vec![0u8; w * h + 2 * cw * ch];
    let (y, rest) = out.split_at_mut(w * h);
    let (u, v) = rest.split_at_mut(cw * ch);
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * 3;
            let (r, g, b) = (rgb[i] as i32, rgb[i + 1] as i32, rgb[i + 2] as i32);
            y[row * w + col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if row % 2 == 0 && col % 2 == 0 {
                let o = (row / 2) * cw + col / 2;
                u[o] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                v[o] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    }
    out
}

/// Barras de color que se desplazan: movimiento real para que el codificador tenga trabajo.
fn synthetic(w: usize, h: usize, t_ms: u128) -> Vec<u8> {
    let (cw, ch) = ((w + 1) / 2, (h + 1) / 2);
    let mut out = vec![128u8; w * h + 2 * cw * ch];
    let shift = (t_ms / 8) as usize;
    let (y, rest) = out.split_at_mut(w * h);
    let (u, v) = rest.split_at_mut(cw * ch);
    for row in 0..h {
        for col in 0..w {
            let bar = ((col + shift) / 40) % 8;
            y[row * w + col] = (40 + bar * 25 + (row * 40 / h)) as u8;
        }
    }
    for row in 0..ch {
        for col in 0..cw {
            let bar = ((col * 2 + shift) / 40) % 8;
            u[row * cw + col] = (60 + bar * 20) as u8;
            v[row * cw + col] = (220 - bar * 25) as u8;
        }
    }
    out
}

fn main() {
    let sfu = std::env::var("SFU_URL").unwrap_or_else(|_| "127.0.0.1:3000".into());
    let (w, h, fps, kbps): (u32, u32, u32, u32) = (env("W", 1280), env("H", 720), env("FPS", 30), env("BITRATE_KBPS", 2000));
    let (tx, rx) = mpsc::sync_channel::<I420Frame>(2);
    publish::spawn(sfu, rx, kbps * 1000, fps);

    if std::env::var("SYNTH").is_ok() {
        eprintln!("native-pub: patrón sintético {w}x{h}@{fps}");
        let start = Instant::now();
        loop {
            let data = synthetic(w as usize, h as usize, start.elapsed().as_millis());
            if tx.send(I420Frame { width: w, height: h, data }).is_err() { return; }
            std::thread::sleep(Duration::from_millis(1000 / fps as u64));
        }
    }

    let fmt = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(CameraFormat::new(Resolution::new(w, h), FrameFormat::MJPEG, fps)));
    let mut cam = Camera::new(CameraIndex::Index(env("CAMERA_INDEX", 0)), fmt).expect("abrir cámara");
    cam.open_stream().expect("iniciar cámara");
    let f = cam.camera_format();
    eprintln!("native-pub: cámara {}x{}@{} {:?}", f.width(), f.height(), f.frame_rate(), f.format());
    loop {
        let Ok(frame) = cam.frame() else { continue };
        let Ok(rgb) = frame.decode_image::<RgbFormat>() else { continue };
        let data = rgb_to_i420(rgb.as_raw(), f.width() as usize, f.height() as usize);
        if tx.try_send(I420Frame { width: f.width(), height: f.height(), data }).is_err() && false { return; }
    }
}
