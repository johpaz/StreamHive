//! Pruebas diferenciales: el fixture lo genera el código TypeScript ORIGINAL del frontend
//! (`bun core/tests/gen_composition_fixture.ts`) y el port en Rust debe dar exactamente lo mismo.
use serde::Deserialize;
use streamhive_core::composition::*;
use streamhive_core::model::{ContentMode, Layout, OutputFormat, Playback, Program};

#[derive(Deserialize)]
struct R {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}
#[derive(Deserialize)]
struct Rects {
    format: String,
    count: usize,
    rects: Vec<R>,
}
#[derive(Deserialize)]
struct ProgramCase {
    layout: String,
    content_mode: String,
    identities: Vec<String>,
    spotlight: Option<String>,
    screen: Option<String>,
    media_asset: Option<String>,
    screen_audio: bool,
    microphones_enabled: bool,
    visible: Vec<String>,
    lead: Option<String>,
    allowed: String,
}
#[derive(Deserialize)]
struct Pb {
    playing: bool,
    position: f64,
    started_at_ms: Option<u64>,
    looped: bool,
}
#[derive(Deserialize)]
struct PlaybackCase {
    pb: Pb,
    now: f64,
    duration: Option<f64>,
    time: f64,
    finished: bool,
}
#[derive(Deserialize)]
struct Asset {
    id: String,
    token: Option<String>,
    url: String,
}
#[derive(Deserialize)]
struct Dim {
    width: u32,
    height: u32,
}
#[derive(Deserialize)]
struct Layer {
    w: f64,
    h: f64,
    out: Dim,
}
#[derive(Deserialize)]
struct Fixture {
    camera: Vec<Rects>,
    featured: Vec<Rects>,
    ids: Vec<String>,
    sources: Vec<String>,
    programs: Vec<ProgramCase>,
    playback: Vec<PlaybackCase>,
    assets: Vec<Asset>,
    layers: Vec<Layer>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/composition.json")).expect("fixture")
}
fn format(s: &str) -> OutputFormat {
    if s == "portrait" { OutputFormat::Portrait } else { OutputFormat::Landscape }
}
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}
fn check_rects(name: &str, cases: &[Rects], f: fn(usize, OutputFormat) -> Vec<Rect>) {
    assert!(!cases.is_empty());
    for c in cases {
        let got = f(c.count, format(&c.format));
        assert_eq!(got.len(), c.rects.len(), "{name} {} {}", c.format, c.count);
        for (g, e) in got.iter().zip(&c.rects) {
            assert!(same(g.left, e.left) && same(g.top, e.top) && same(g.width, e.width) && same(g.height, e.height), "{name} {} con {}: {g:?} != ({}, {}, {}, {})", c.format, c.count, e.left, e.top, e.width, e.height);
        }
    }
}

#[test]
fn camera_grid_matches_typescript() {
    check_rects("camera", &fixture().camera, camera_positions);
}
#[test]
fn featured_layout_matches_typescript() {
    check_rects("featured", &fixture().featured, featured_positions);
}

#[test]
fn visibility_and_track_rules_match_typescript() {
    let fx = fixture();
    assert!(fx.programs.len() > 1000, "el fixture debe cubrir muchas combinaciones");
    let (mut allowed_true, mut allowed_false) = (0, 0);
    for c in &fx.programs {
        let mut p = Program::default();
        p.layout = match c.layout.as_str() {
            "spotlight" => Layout::Spotlight,
            "featured" => Layout::Featured,
            "screen" => Layout::Screen,
            _ => Layout::Grid,
        };
        p.content_mode = match c.content_mode.as_str() {
            "pip" => ContentMode::Pip,
            "full" => ContentMode::Full,
            _ => ContentMode::Side,
        };
        p.identities = c.identities.clone();
        p.spotlight = c.spotlight.clone();
        p.screen = c.screen.clone();
        p.media_asset = c.media_asset.clone();
        p.screen_audio = c.screen_audio;
        p.microphones_enabled = c.microphones_enabled;
        let ctx = format!("{} {} {:?} spot={:?} screen={:?} media={:?} audio={} mics={}", c.layout, c.content_mode, c.identities, c.spotlight, c.screen, c.media_asset, c.screen_audio, c.microphones_enabled);
        assert_eq!(visible_identities(&p), c.visible, "visibles: {ctx}");
        assert_eq!(lead_identity(&p).map(str::to_owned), c.lead, "protagonista: {ctx}");
        let mut k = 0;
        for id in &fx.ids {
            for src in &fx.sources {
                let want = c.allowed.as_bytes()[k] == b'1';
                assert_eq!(allowed_track(&p, id, TrackSource::parse(src)), want, "{id}/{src}: {ctx}");
                if want { allowed_true += 1 } else { allowed_false += 1 }
                k += 1;
            }
        }
    }
    // Que el fixture no sea trivial: hay respuestas de ambos signos.
    assert!(allowed_true > 500 && allowed_false > 500, "{allowed_true} sí / {allowed_false} no");
}

#[test]
fn playback_matches_typescript() {
    let fx = fixture();
    assert!(fx.playback.len() > 400);
    for c in &fx.playback {
        let pb = Playback { playing: c.pb.playing, position: c.pb.position, started_at_ms: c.pb.started_at_ms, volume: 1.0, looped: c.pb.looped };
        let duration = c.duration.unwrap_or(f64::INFINITY);
        let t = playback_time(&pb, c.now, duration);
        assert!(same(t, c.time), "tiempo: pos={} start={:?} play={} loop={} now={} dur={:?}: {t} != {}", c.pb.position, c.pb.started_at_ms, c.pb.playing, c.pb.looped, c.now, c.duration, c.time);
        assert_eq!(playback_finished(&pb, c.now, duration), c.finished, "fin: pos={} start={:?} play={} loop={} now={} dur={:?}", c.pb.position, c.pb.started_at_ms, c.pb.playing, c.pb.looped, c.now, c.duration);
    }
}

#[test]
fn asset_urls_and_layer_sizes_match_typescript() {
    let fx = fixture();
    for a in &fx.assets {
        assert_eq!(asset_url(&a.id, a.token.as_deref()), a.url, "id={:?} token={:?}", a.id, a.token);
    }
    for l in &fx.layers {
        assert_eq!(layer_dimensions(l.w, l.h), (l.out.width, l.out.height), "{}x{}", l.w, l.h);
    }
}
