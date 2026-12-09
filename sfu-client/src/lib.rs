//! Suscriptor nativo del SFU: str0m para el transporte y `vp8-decoder` (Rust puro) para el video.
//! `spawn` corre en un hilo propio y entrega el último frame decodificado en BGRA por un canal.
pub mod publish;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::ChannelId;
use str0m::crypto::from_feature_flags;
use str0m::media::{KeyframeRequestKind, MediaKind, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

/// Frame de video listo para pintar: BGRA, 4 bytes por píxel.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// POST HTTP/1.1 mínimo, sin dependencias: devuelve el cuerpo de la respuesta.
pub(crate) fn post(addr: &str, body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut s = TcpStream::connect_timeout(&addr.parse().map_err(std::io::Error::other)?, Duration::from_secs(5))?;
    write!(s, "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp)?;
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| std::io::Error::other("respuesta HTTP inválida"))? + 4;
    Ok(resp[split..].to_vec())
}

/// I420 (BT.601 limitado) -> BGRA con aritmética entera de 8 bits de fracción.
fn i420_to_bgra(i420: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (cw, ch) = ((w + 1) / 2, (h + 1) / 2);
    let (y, rest) = i420.split_at(w * h);
    let (u, v) = rest.split_at(cw * ch);
    let mut out = vec![255u8; w * h * 4];
    for row in 0..h {
        let (yr, ur, vr) = (&y[row * w..(row + 1) * w], &u[(row / 2) * cw..], &v[(row / 2) * cw..]);
        let orow = &mut out[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let c = 298 * (yr[col] as i32 - 16);
            let (d, e) = (ur[col / 2] as i32 - 128, vr[col / 2] as i32 - 128);
            let px = &mut orow[col * 4..col * 4 + 4];
            px[0] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8; // B
            px[1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8; // G
            px[2] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8; // R
        }
    }
    out
}

/// Conecta al SFU (`host:puerto` HTTP) y devuelve los frames decodificados. Cada `stats_every`
/// imprime en stderr fps, tamaño y coste de decodificación + conversión.
pub fn spawn(sfu_addr: String, stats_every: Option<Duration>) -> mpsc::Receiver<Frame> {
    spawn_av(sfu_addr, stats_every).0
}

/// Como [`spawn`], pero también entrega el audio: bloques PCM f32 mono a 48 kHz, decodificados
/// de Opus. Los bloques llegan en orden; si el consumidor no los lee, se descartan los más nuevos.
pub fn spawn_av(sfu_addr: String, stats_every: Option<Duration>) -> (mpsc::Receiver<Frame>, mpsc::Receiver<Vec<f32>>) {
    let (tx, rx) = mpsc::sync_channel(2);
    let (atx, arx) = mpsc::sync_channel(64);
    std::thread::spawn(move || {
        if let Err(e) = run(&sfu_addr, tx, atx, stats_every) {
            eprintln!("sfu-client: terminó con error: {e}");
        }
    });
    (rx, arx)
}

fn run(sfu: &str, tx: mpsc::SyncSender<Frame>, atx: mpsc::SyncSender<Vec<f32>>, stats_every: Option<Duration>) -> Result<(), Box<dyn std::error::Error>> {
    from_feature_flags().install_process_default();
    let socket = UdpSocket::bind("127.0.0.1:0")?;
    let local = socket.local_addr()?;
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp")?).ok_or("candidato local rechazado")?;

    let mut change = rtc.sdp_api();
    change.add_channel("offer/answer".into());
    let (offer, pending) = change.apply().ok_or("sin oferta")?;
    let answer: SdpAnswer = serde_json::from_slice(&post(sfu, &serde_json::to_vec(&offer)?)?)?;
    rtc.sdp_api().accept_answer(pending, answer)?;
    eprintln!("sfu-client: conectando a {sfu} desde {local}");

    let mut kinds: HashMap<Mid, MediaKind> = HashMap::new();
    let mut decoders: HashMap<Mid, vp8_decoder::Decoder> = HashMap::new();
    let mut last_pli: HashMap<Mid, Instant> = HashMap::new();
    let mut opus: HashMap<Mid, opus_pure::OpusDecoder> = HashMap::new();
    let (mut apk, mut asq, mut asn) = (0u32, 0f64, 0u64);
    let mut chan: Option<ChannelId> = None;
    let mut buf = vec![0u8; 2000];
    let (mut n, mut size, mut work, mut t0) = (0u32, (0u32, 0u32), Duration::ZERO, Instant::now());

    while rtc.is_alive() {
        let timeout = loop {
            match rtc.poll_output()? {
                Output::Transmit(t) => {
                    socket.send_to(&t.contents, t.destination)?;
                }
                Output::Timeout(t) => break t,
                Output::Event(e) => match e {
                    Event::ChannelOpen(id, _) => chan = Some(id),
                    Event::ChannelData(d) => {
                        if let Ok(offer) = serde_json::from_slice::<SdpOffer>(&d.data) {
                            let answer = rtc.sdp_api().accept_offer(offer)?;
                            if let Some(mut c) = chan.and_then(|id| rtc.channel(id)) {
                                c.write(false, serde_json::to_string(&answer)?.as_bytes())?;
                            }
                        }
                    }
                    Event::MediaAdded(m) => {
                        kinds.insert(m.mid, m.kind);
                    }
                    Event::MediaData(d) if kinds.get(&d.mid) == Some(&MediaKind::Audio) => {
                        let dec = match opus.entry(d.mid) {
                            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                            std::collections::hash_map::Entry::Vacant(e) => e.insert(opus_pure::OpusDecoder::new(48_000, 1)?),
                        };
                        let mut pcm = vec![0f32; opus_pure::MAX_PACKET_SAMPLES];
                        // Un paquete corrupto no debe tumbar la llamada: se descarta.
                        if let Ok(n) = dec.decode(&d.data, opus_pure::MAX_PACKET_SAMPLES, &mut pcm) {
                            pcm.truncate(n);
                            apk += 1;
                            asn += n as u64;
                            asq += pcm.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>();
                            let _ = atx.try_send(pcm);
                        }
                    }
                    Event::MediaData(d) if kinds.get(&d.mid) == Some(&MediaKind::Video) => {
                        let started = Instant::now();
                        let dec = decoders.entry(d.mid).or_insert_with(vp8_decoder::Decoder::new);
                        let mut need_key = !d.contiguous;
                        match dec.decode(&d.data) {
                            Ok(Some(pic)) => {
                                let (w, h) = (pic.width, pic.height);
                                let bgra = i420_to_bgra(&pic.to_i420(), w as usize, h as usize);
                                work += started.elapsed();
                                (n, size) = (n + 1, (w, h));
                                // Si la UI va atrasada se descarta: nunca se acumula latencia.
                                if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Frame { width: w, height: h, bgra }) {
                                    return Ok(()); // la ventana se cerró
                                }
                            }
                            Ok(None) => {}
                            Err(_) => need_key = true,
                        }
                        if need_key && last_pli.get(&d.mid).map(|x| x.elapsed() > Duration::from_secs(1)).unwrap_or(true) {
                            if let Some(mut w) = rtc.writer(d.mid) {
                                let _ = w.request_keyframe(d.rid, KeyframeRequestKind::Pli);
                            }
                            last_pli.insert(d.mid, Instant::now());
                        }
                    }
                    _ => {}
                },
            }
        };
        if let Some(every) = stats_every {
            if t0.elapsed() >= every {
                let s = t0.elapsed().as_secs_f32();
                eprintln!("sfu-client: {:.1} fps decodificados, {}x{}, {:.2} ms/frame (decodificar + convertir)", n as f32 / s, size.0, size.1, work.as_secs_f64() * 1000.0 / n.max(1) as f64);
                if apk > 0 {
                    eprintln!("sfu-client: audio {:.0} paquetes/s, RMS {:.4}", apk as f32 / s, (asq / asn.max(1) as f64).sqrt());
                }
                (n, work, t0, apk, asq, asn) = (0, Duration::ZERO, Instant::now(), 0, 0.0, 0);
            }
        }
        socket.set_read_timeout(Some((timeout - Instant::now()).max(Duration::from_millis(1))))?;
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
