//! Cliente Rust (str0m) para el SFU del spike: se conecta, negocia por el data channel
//! "offer/answer" y cuenta los medios recibidos. Es la base del cliente nativo de GPUI.
//! Uso: SFU_URL=127.0.0.1:3000 SECS=20 client
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::ChannelId;
use str0m::crypto::from_feature_flags;
use str0m::media::{KeyframeRequestKind, MediaKind, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// POST HTTP/1.1 mínimo (sin dependencias): devuelve el cuerpo de la respuesta.
fn post(addr: &str, body: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).expect("conectar al SFU");
    write!(s, "POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
    s.write_all(body).unwrap();
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).unwrap();
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").expect("respuesta HTTP") + 4;
    resp[split..].to_vec()
}

/// I420 (BT.601 limitado) -> RGB24.
fn i420_to_rgb(i420: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (cw, ch) = ((w + 1) / 2, (h + 1) / 2);
    let (y, rest) = i420.split_at(w * h);
    let (u, v) = rest.split_at(cw * ch);
    let mut out = vec![0u8; w * h * 3];
    for row in 0..h {
        for col in 0..w {
            let c = y[row * w + col] as f32 - 16.0;
            let d = u[(row / 2) * cw + col / 2] as f32 - 128.0;
            let e = v[(row / 2) * cw + col / 2] as f32 - 128.0;
            let o = (row * w + col) * 3;
            out[o] = (1.164 * c + 1.596 * e).clamp(0.0, 255.0) as u8;
            out[o + 1] = (1.164 * c - 0.392 * d - 0.813 * e).clamp(0.0, 255.0) as u8;
            out[o + 2] = (1.164 * c + 2.017 * d).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[derive(Default)]
struct Track {
    decoded: u64,
    decode_errors: u64,
    decode_us: u128,
    size: (u32, u32),
    kind: Option<MediaKind>,
    frames: u64,
    bytes: u64,
    codec: String,
}

fn main() {
    from_feature_flags().install_process_default();
    let sfu = std::env::var("SFU_URL").unwrap_or_else(|_| "127.0.0.1:3000".into());
    let secs: u64 = std::env::var("SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20);

    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let local = socket.local_addr().unwrap();
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap()).unwrap();

    // Oferta inicial: solo el data channel (igual que el navegador); los medios llegan renegociados.
    let mut change = rtc.sdp_api();
    let _cid = change.add_channel("offer/answer".into());
    let (offer, pending) = change.apply().expect("oferta");
    let answer: SdpAnswer = serde_json::from_slice(&post(&sfu, &serde_json::to_vec(&offer).unwrap())).expect("respuesta SDP");
    rtc.sdp_api().accept_answer(pending, answer).expect("aceptar respuesta");
    eprintln!("cliente: UDP {local}, oferta/respuesta intercambiadas");

    let mut tracks: HashMap<Mid, Track> = HashMap::new();
    let mut decoders: HashMap<Mid, vp8_decoder::Decoder> = HashMap::new();
    let out_png = std::env::var("OUT_PNG").ok();
    let mut saved = false;
    let mut chan: Option<ChannelId> = None;
    let mut last_pli: HashMap<Mid, Instant> = HashMap::new();
    let (mut buf, deadline) = (vec![0u8; 2000], Instant::now() + Duration::from_secs(secs));
    let mut connected_at: Option<Instant> = None;

    while Instant::now() < deadline && rtc.is_alive() {
        let timeout = loop {
            match rtc.poll_output().expect("poll_output") {
                Output::Transmit(t) => { socket.send_to(&t.contents, t.destination).unwrap(); }
                Output::Timeout(t) => break t,
                Output::Event(e) => match e {
                    Event::IceConnectionStateChange(s) => {
                        eprintln!("cliente: ICE {s:?}");
                        if matches!(s, IceConnectionState::Connected | IceConnectionState::Completed) { connected_at.get_or_insert_with(Instant::now); }
                    }
                    Event::ChannelOpen(id, label) => { eprintln!("cliente: data channel abierto ({label})"); chan = Some(id); }
                    Event::ChannelData(d) => {
                        // El SFU renegocia por aquí: ofertas para añadir pistas; respondemos con la respuesta.
                        if let Ok(offer) = serde_json::from_slice::<SdpOffer>(&d.data) {
                            let answer = rtc.sdp_api().accept_offer(offer).expect("aceptar oferta del SFU");
                            let json = serde_json::to_string(&answer).unwrap();
                            rtc.channel(chan.expect("canal")).unwrap().write(false, json.as_bytes()).unwrap();
                            eprintln!("cliente: oferta del SFU aceptada");
                        }
                    }
                    Event::MediaAdded(m) => { eprintln!("cliente: pista nueva mid={:?} {:?}", m.mid, m.kind); tracks.entry(m.mid).or_default().kind = Some(m.kind); }
                    Event::MediaData(d) => {
                        let t = tracks.entry(d.mid).or_default();
                        t.bytes += d.data.len() as u64;
                        t.frames += 1;
                        if t.codec.is_empty() { t.codec = format!("{:?}", d.params.spec().codec); }
                        if t.kind == Some(MediaKind::Video) && t.codec.contains("Vp8") {
                            let dec = decoders.entry(d.mid).or_insert_with(vp8_decoder::Decoder::new);
                            let t0 = Instant::now();
                            match dec.decode(&d.data) {
                                Ok(Some(pic)) => {
                                    let (w, h) = (pic.width, pic.height);
                                    let i420 = pic.to_i420();
                                    t.decode_us += t0.elapsed().as_micros();
                                    t.decoded += 1;
                                    t.size = (w, h);
                                    if let (Some(path), false, true) = (&out_png, saved, t.decoded == 150) {
                                        let rgb = i420_to_rgb(&i420, w as usize, h as usize);
                                        image::save_buffer(path, &rgb, w, h, image::ColorType::Rgb8).unwrap();
                                        saved = true;
                                    }
                                }
                                Ok(None) => {}
                                Err(_) => {
                                    t.decode_errors += 1;
                                    if last_pli.get(&d.mid).map(|x| x.elapsed() > Duration::from_secs(1)).unwrap_or(true) {
                                        if let Some(mut w) = rtc.writer(d.mid) { let _ = w.request_keyframe(d.rid, KeyframeRequestKind::Pli); }
                                        last_pli.insert(d.mid, Instant::now());
                                    }
                                }
                            }
                        }
                        // Sin keyframe el decodificador no arranca: pedirlo cuando se corta la secuencia (máx. 1/s).
                        if !d.contiguous && last_pli.get(&d.mid).map(|x| x.elapsed() > Duration::from_secs(1)).unwrap_or(true) {
                            if let Some(mut w) = rtc.writer(d.mid) { let _ = w.request_keyframe(d.rid, KeyframeRequestKind::Pli); }
                            last_pli.insert(d.mid, Instant::now());
                        }
                    }
                    _ => {}
                },
            }
        };
        socket.set_read_timeout(Some((timeout - Instant::now()).max(Duration::from_millis(1)))).unwrap();
        buf.resize(2000, 0);
        if let Ok((n, source)) = socket.recv_from(&mut buf) {
            buf.truncate(n);
            if let Ok(contents) = buf.as_slice().try_into() {
                let _ = rtc.handle_input(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents }));
            }
        }
        let _ = rtc.handle_input(Input::Timeout(Instant::now()));
    }

    println!("== resumen tras {secs}s (conectado: {}) ==", connected_at.is_some());
    for (mid, t) in &tracks {
        println!("mid {:?} {:?} {}: {} frames/paquetes de medio, {} KB", mid, t.kind, t.codec, t.frames, t.bytes / 1024);
        if t.kind == Some(MediaKind::Video) {
            println!("  decodificados {} ({}x{}), errores {}, {:.2} ms/frame de decodificación", t.decoded, t.size.0, t.size.1, t.decode_errors, t.decode_us as f64 / t.decoded.max(1) as f64 / 1000.0);
        }
    }
    let video = tracks.values().filter(|t| t.kind == Some(MediaKind::Video)).map(|t| t.frames).sum::<u64>();
    println!("{}", if video > 0 { "RESULTADO: OK (el cliente Rust recibe video)" } else { "RESULTADO: FALLO (sin video)" });
    std::process::exit(if video > 0 { 0 } else { 1 });
}
