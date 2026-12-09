//! Publicador nativo: recibe frames I420, los codifica a VP8 (Rust puro) y los envía al SFU.
use std::net::UdpSocket;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::crypto::from_feature_flags;
use str0m::format::Codec;
use str0m::media::{Direction, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use vp8_encoder::{Encoder, EncoderConfig, Picture};
use opus_pure::{Application, OpusEncoder, MAX_PACKET_BYTES};

/// Frame I420 planar (Y, U, V contiguos) listo para codificar.
pub struct I420Frame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Publica los frames recibidos por el canal. Termina cuando el canal se cierra.
/// `bitrate_bps` es el objetivo del codificador; `fps` solo sirve para el control de tasa.
///
/// `audio` (opcional): PCM f32 mono a 48 kHz en bloques de cualquier tamaño; se codifica a Opus
/// en paquetes de 20 ms (960 muestras).
pub fn spawn(sfu_addr: String, frames: mpsc::Receiver<I420Frame>, audio: Option<mpsc::Receiver<Vec<f32>>>, bitrate_bps: u32, fps: u32) {
    std::thread::spawn(move || {
        if let Err(e) = run(&sfu_addr, frames, audio, bitrate_bps, fps) {
            eprintln!("sfu-publish: terminó con error: {e}");
        }
    });
}

fn run(sfu: &str, frames: mpsc::Receiver<I420Frame>, audio: Option<mpsc::Receiver<Vec<f32>>>, bitrate: u32, fps: u32) -> Result<(), Box<dyn std::error::Error>> {
    from_feature_flags().install_process_default();
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let local = socket.local_addr()?;
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp")?).ok_or("candidato local rechazado")?;

    let mut change = rtc.sdp_api();
    change.add_channel("offer/answer".into());
    let (offer, pending) = change.apply().ok_or("sin oferta")?;
    let answer: SdpAnswer = serde_json::from_slice(&crate::post(sfu, &serde_json::to_vec(&offer)?)?)?;
    rtc.sdp_api().accept_answer(pending, answer)?;
    eprintln!("sfu-publish: conectando a {sfu} desde {local}");

    let mut chan: Option<ChannelId> = None;
    let mut pending_media: Option<(SdpPendingOffer, Mid, Option<Mid>)> = None;
    let mut mid: Option<Mid> = None;
    let mut amid: Option<Mid> = None;
    let mut aenc = match &audio {
        Some(_) => {
            let mut e = OpusEncoder::new(48_000, 1, Application::Voip)?;
            e.bitrate_bps = 32_000;
            Some(e)
        }
        None => None,
    };
    let (mut apcm, mut aticks, mut asent, mut abytes): (Vec<f32>, u64, u32, u64) = (Vec::new(), 0, 0, 0);
    let mut encoder: Option<Encoder> = None;
    let mut force_key = true;
    let (start, mut buf) = (Instant::now(), vec![0u8; 2000]);
    let (mut sent, mut keys, mut bytes, mut t0, mut enc_time) = (0u32, 0u32, 0u64, Instant::now(), Duration::ZERO);

    while rtc.is_alive() {
        let timeout = loop {
            match rtc.poll_output()? {
                Output::Transmit(t) => {
                    socket.send_to(&t.contents, t.destination)?;
                }
                Output::Timeout(t) => break t,
                Output::Event(e) => match e {
                    Event::ChannelOpen(id, _) => {
                        chan = Some(id);
                        // Renegociar una pista de video saliente (igual que startCam() en el navegador).
                        let mut change = rtc.sdp_api();
                        let m = change.add_media(MediaKind::Video, Direction::SendOnly, Some("native".into()), None, None);
                        let a = audio.as_ref().map(|_| change.add_media(MediaKind::Audio, Direction::SendOnly, Some("native".into()), None, None));
                        let (offer, pending) = change.apply().ok_or("sin oferta de medios")?;
                        rtc.channel(id).ok_or("canal")?.write(false, serde_json::to_string(&offer)?.as_bytes())?;
                        pending_media = Some((pending, m, a));
                    }
                    Event::ChannelData(d) => {
                        if let Ok(answer) = serde_json::from_slice::<SdpAnswer>(&d.data) {
                            if let Some((pending, m, a)) = pending_media.take() {
                                rtc.sdp_api().accept_answer(pending, answer)?;
                                (mid, amid) = (Some(m), a);
                                eprintln!("sfu-publish: pistas negociadas (video {m:?}, audio {a:?})");
                            }
                        } else if let Ok(offer) = serde_json::from_slice::<SdpOffer>(&d.data) {
                            let answer = rtc.sdp_api().accept_offer(offer)?;
                            if let Some(mut c) = chan.and_then(|id| rtc.channel(id)) {
                                c.write(false, serde_json::to_string(&answer)?.as_bytes())?;
                            }
                        }
                    }
                    Event::KeyframeRequest(_) => force_key = true,
                    _ => {}
                },
            }
        };

        // Codificar y enviar el frame más reciente (descarta los atrasados: nunca se acumula latencia).
        if let Some(m) = mid {
            let latest = std::iter::from_fn(|| frames.try_recv().ok()).last();
            if let Some(f) = latest {
                let enc = match &mut encoder {
                    Some(e) => e,
                    None => encoder.insert(Encoder::new(EncoderConfig::new(f.width, f.height, fps, bitrate))?),
                };
                let pic = Picture::from_i420(&f.data, f.width, f.height).ok_or("frame I420 incompleto")?;
                let t = Instant::now();
                if let Some(out) = enc.encode(&pic, std::mem::take(&mut force_key))? {
                    enc_time += t.elapsed();
                    if let Some(w) = rtc.writer(m) {
                        let pt = w.payload_params().find(|p| p.spec().codec == Codec::Vp8).map(|p| p.pt());
                        if let Some(pt) = pt {
                            let ts = (start.elapsed().as_secs_f64() * 90_000.0) as u64;
                            w.write(pt, Instant::now(), MediaTime::from_90khz(ts), out.data.clone())?;
                            sent += 1;
                            bytes += out.data.len() as u64;
                            keys += out.keyframe as u32;
                        }
                    }
                }
            } else if matches!(frames.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
                return Ok(());
            }
        }
        // Audio: acumula PCM y emite un paquete Opus por cada 20 ms completos.
        if let (Some(m), Some(rx), Some(enc)) = (amid, &audio, &mut aenc) {
            while let Ok(chunk) = rx.try_recv() {
                apcm.extend_from_slice(&chunk);
            }
            while apcm.len() >= 960 {
                let mut packet = vec![0u8; MAX_PACKET_BYTES];
                let n = enc.encode(&apcm[..960], 960, &mut packet)?;
                apcm.drain(..960);
                if let Some(w) = rtc.writer(m) {
                    let pt = w.payload_params().find(|p| p.spec().codec == Codec::Opus).map(|p| p.pt());
                    if let Some(pt) = pt {
                        w.write(pt, Instant::now(), MediaTime::new(aticks, str0m::media::Frequency::FORTY_EIGHT_KHZ), packet[..n].to_vec())?;
                        asent += 1;
                        abytes += n as u64;
                    }
                }
                aticks += 960;
            }
            // Si el productor se atrasa mucho, se descarta lo viejo en lugar de acumular latencia.
            if apcm.len() > 48_000 / 5 {
                apcm.drain(..apcm.len() - 960);
            }
        }
        if t0.elapsed() >= Duration::from_secs(2) {
            let s = t0.elapsed().as_secs_f32();
            eprintln!("sfu-publish: {:.1} fps enviados, {:.0} kbps, {} keyframes, {:.2} ms/frame de codificación", sent as f32 / s, bytes as f32 * 8.0 / s / 1000.0, keys, enc_time.as_secs_f64() * 1000.0 / sent.max(1) as f64);
            if asent > 0 {
                eprintln!("sfu-publish: audio {:.0} paquetes/s, {:.0} kbps", asent as f32 / s, abytes as f32 * 8.0 / s / 1000.0);
            }
            (sent, keys, bytes, enc_time, t0, asent, abytes) = (0, 0, 0, Duration::ZERO, Instant::now(), 0, 0);
        }

        // Con una fuente de video activa se despierta al menos cada 4 ms para no perder frames.
        let wait = (timeout - Instant::now()).max(Duration::from_millis(1)).min(Duration::from_millis(4));
        socket.set_read_timeout(Some(wait))?;
        buf.resize(2000, 0);
        if let Ok((len, source)) = socket.recv_from(&mut buf) {
            buf.truncate(len);
            if let Ok(contents) = buf.as_slice().try_into() {
                let _ = rtc.handle_input(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents }));
            }
        }
        let _ = rtc.handle_input(Input::Timeout(Instant::now()));
    }
    Ok(())
}
