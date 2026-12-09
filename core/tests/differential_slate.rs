//! Pruebas diferenciales de scene-summary, slate, color y foco contra el TypeScript original
//! (`bun core/tests/gen_slate_fixture.ts`).
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use streamhive_core::color::{hex_to_rgb, mix, shift_hue};
use streamhive_core::focus::focus_after;
use streamhive_core::model::{ActiveSlate, Asset, Layout, Program, Slate, SlateKind, Slates};
use streamhive_core::scene_summary::{describe_scene, same_look};
use streamhive_core::slate::*;

#[derive(Deserialize)]
struct Out {
    layout: String,
    cameras: String,
    content: Option<String>,
    empty: bool,
}
#[derive(Deserialize)]
struct Describe {
    layout: String,
    identities: Vec<String>,
    screen: Option<String>,
    media_asset: Option<String>,
    names: usize,
    assets: usize,
    out: Out,
}
#[derive(Deserialize)]
struct Same {
    field: String,
    value: Value,
    same: bool,
}
#[derive(Deserialize)]
struct SlateProg {
    show_logo: bool,
    logo_position: String,
    logo_asset: Option<String>,
    #[serde(rename = "programLogo")]
    program_logo: Option<String>,
    out: Value,
}
#[derive(Deserialize)]
struct Shown {
    #[serde(rename = "hasSlates")]
    has_slates: bool,
    kind: Option<String>,
    ends: Option<u64>,
    out: Option<Value>,
}
#[derive(Deserialize)]
struct Countdown {
    s: f64,
    out: String,
}
#[derive(Deserialize)]
struct Remaining {
    ends: f64,
    now: f64,
    offset: f64,
    out: u64,
}
#[derive(Deserialize)]
struct Fitted {
    text: String,
    base: f64,
    out: f64,
}
#[derive(Deserialize)]
struct Ink {
    b: String,
    out: String,
}
#[derive(Deserialize)]
struct Hex {
    h: String,
    out: [i32; 3],
}
#[derive(Deserialize)]
struct Mix {
    a: [i32; 3],
    b: [i32; 3],
    t: f64,
    out: [i32; 3],
}
#[derive(Deserialize)]
struct Hue {
    c: [i32; 3],
    d: f64,
    out: [i32; 3],
}
#[derive(Deserialize)]
struct Focus {
    current: bool,
    prev: Option<String>,
    session: Option<String>,
    dismissed: Option<String>,
    out: bool,
}
#[derive(Deserialize)]
struct Fixture {
    describe: Vec<Describe>,
    same: Vec<Same>,
    #[serde(rename = "slateProgram")]
    slate_program: Vec<SlateProg>,
    shown: Vec<Shown>,
    countdown: Vec<Countdown>,
    remaining: Vec<Remaining>,
    fitted: Vec<Fitted>,
    ink: Vec<Ink>,
    hex: Vec<Hex>,
    mixes: Vec<Mix>,
    hues: Vec<Hue>,
    #[serde(rename = "focusCases")]
    focus_cases: Vec<Focus>,
}
fn fx() -> Fixture {
    serde_json::from_str(include_str!("fixtures/slate.json")).expect("fixture")
}
fn layout(s: &str) -> Layout {
    match s {
        "spotlight" => Layout::Spotlight,
        "featured" => Layout::Featured,
        "screen" => Layout::Screen,
        _ => Layout::Grid,
    }
}
fn kind(s: &str) -> SlateKind {
    match s {
        "pause" => SlateKind::Pause,
        "end" => SlateKind::End,
        _ => SlateKind::Start,
    }
}
fn base_program() -> Program {
    Program { revision: 3, logo: Some("logo.png".into()), ..Program::default() }
}
fn slate_json(extra: Value) -> Slate {
    let mut v = json!({"style":"colmena","accent":"#b9ee79","brand_line":"","logo_position":"corner","logo_asset":null,"title":"Volvemos",
        "subtitle":"","timer_seconds":60,"timer_label":"","done_label":"","background":"#112233","background_asset":"wall","show_logo":false,
        "music_asset":null,"music_volume":0.5,"auto_on_timer_end":false,"show_on_go_live":false});
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).expect("Slate")
}

#[test]
fn scene_descriptions_match_typescript() {
    let names: [HashMap<String, String>; 3] = [
        HashMap::from([("host".into(), "Anfitrión".into()), ("ana".into(), "Ana".into())]),
        HashMap::from([("host".into(), "".into()), ("ana".into(), "Ana".into())]),
        HashMap::new(),
    ];
    let asset = |name: &str| Asset { id: "a1".into(), name: name.into(), filename: "f".into(), mime: "m".into(), kind: "video".into(), bytes: 1, created: 1 };
    let assets: [Vec<Asset>; 3] = [vec![], vec![asset("Intro")], vec![asset("")]];
    let f = fx();
    assert!(f.describe.len() > 1000);
    for c in &f.describe {
        let p = Program { layout: layout(&c.layout), identities: c.identities.clone(), screen: c.screen.clone(), media_asset: c.media_asset.clone(), ..base_program() };
        let got = describe_scene(&p, &names[c.names], &assets[c.assets]);
        let ctx = format!("{} {:?} screen={:?} media={:?} names={} assets={}", c.layout, c.identities, c.screen, c.media_asset, c.names, c.assets);
        assert_eq!(got.layout, c.out.layout, "{ctx}");
        assert_eq!(got.cameras, c.out.cameras, "{ctx}");
        assert_eq!(got.content, c.out.content, "{ctx}");
        assert_eq!(got.empty, c.out.empty, "{ctx}");
    }
}

#[test]
fn same_look_matches_typescript() {
    for c in &fx().same {
        let a = Program { identities: vec!["a".into(), "b".into()], ..base_program() };
        let mut b = if c.field == "(igual)" { base_program() } else { a.clone() };
        let (v, s) = (&c.value, |v: &Value| v.as_str().map(str::to_owned));
        match c.field.as_str() {
            "layout" => b.layout = layout(v.as_str().unwrap()),
            "identities" => b.identities = v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect(),
            "spotlight" => b.spotlight = s(v),
            "screen" => b.screen = s(v),
            "screen_audio" => b.screen_audio = v.as_bool().unwrap(),
            "names" => b.names = v.as_bool().unwrap(),
            "logo" => b.logo = s(v),
            "media_asset" => b.media_asset = s(v),
            "content_mode" => b.content_mode = streamhive_core::model::ContentMode::Pip,
            "pip_position" => b.pip_position = s(v).unwrap(),
            "microphones_enabled" => b.microphones_enabled = v.as_bool().unwrap(),
            "background" => b.background = s(v).unwrap(),
            "background_asset" => b.background_asset = s(v),
            "revision" => b.revision = 99,
            "playback" => {
                b.playback.position = 42.0;
                b.playback.playing = true;
            }
            "(igual)" => {}
            other => panic!("campo sin traducir en el test: {other}"),
        }
        let base = if c.field == "(igual)" { base_program() } else { a };
        assert_eq!(same_look(&base, &b), c.same, "campo {}", c.field);
    }
}

#[test]
fn slate_program_matches_typescript() {
    for c in &fx().slate_program {
        let program = Program { layout: Layout::Screen, identities: vec!["host".into(), "ana".into()], spotlight: Some("ana".into()), screen: Some("ana".into()), screen_audio: true, media_asset: Some("m".into()), logo: c.program_logo.clone(), revision: 3, ..Program::default() };
        let s = slate_json(json!({"show_logo": c.show_logo, "logo_position": c.logo_position, "logo_asset": c.logo_asset}));
        let got = slate_program(&program, &s);
        let ctx = format!("show={} pos={} own={:?} program_logo={:?}", c.show_logo, c.logo_position, c.logo_asset, c.program_logo);
        let o = &c.out;
        assert_eq!(layout(o["layout"].as_str().unwrap()), got.layout, "{ctx}");
        assert!(got.identities.is_empty() && o["identities"].as_array().unwrap().is_empty(), "{ctx}");
        assert_eq!(got.spotlight, None);
        assert_eq!(got.screen, None);
        assert_eq!(got.screen_audio, o["screen_audio"].as_bool().unwrap());
        assert_eq!(got.media_asset, None);
        assert_eq!(got.microphones_enabled, o["microphones_enabled"].as_bool().unwrap());
        assert_eq!(got.names, o["names"].as_bool().unwrap());
        assert_eq!(got.background, o["background"].as_str().unwrap());
        assert_eq!(got.background_asset.as_deref(), o["background_asset"].as_str());
        assert_eq!(got.logo.as_deref(), o["logo"].as_str(), "logo: {ctx}");
        assert_eq!(got.revision, o["revision"].as_u64().unwrap());
    }
}

#[test]
fn shown_slate_matches_typescript() {
    let titled = |t: &str| slate_json(json!({ "title": t }));
    let slates = Slates { start: titled("S"), pause: titled("P"), end: titled("E") };
    for c in &fx().shown {
        let active = c.kind.as_deref().map(|k| ActiveSlate { kind: kind(k), started_at_ms: 1, ends_at_ms: c.ends });
        let got = shown_slate(c.has_slates.then_some(&slates), active.as_ref());
        match (&c.out, got) {
            (None, None) => {}
            (Some(e), Some(g)) => {
                assert_eq!(g.slate.title, e["title"].as_str().unwrap());
                assert_eq!(g.ends_at_ms, e["endsAtMs"].as_u64());
            }
            (e, g) => panic!("{:?} {:?}: esperado {e:?}, obtenido {}", c.kind, c.ends, g.is_some()),
        }
    }
}

#[test]
fn countdown_remaining_fitted_and_ink_match_typescript() {
    let f = fx();
    for c in &f.countdown {
        assert_eq!(format_countdown(c.s), c.out, "cuenta atrás de {}", c.s);
    }
    for c in &f.remaining {
        assert_eq!(remaining_seconds(c.ends, c.now, c.offset), c.out, "restante: ends={} now={} offset={}", c.ends, c.now, c.offset);
    }
    for c in &f.fitted {
        assert!((fitted_size(&c.text, c.base) - c.out).abs() < 1e-12, "tamaño de {:?} con base {}", c.text, c.base);
    }
    for c in &f.ink {
        assert_eq!(ink_for(&c.b), c.out, "tinta sobre {:?}", c.b);
    }
}

#[test]
fn colours_match_typescript() {
    let f = fx();
    for c in &f.hex {
        assert_eq!(hex_to_rgb(&c.h), c.out, "hexToRgb({:?})", c.h);
    }
    for c in &f.mixes {
        assert_eq!(mix(c.a, c.b, c.t), c.out, "mix({:?}, {:?}, {})", c.a, c.b, c.t);
    }
    assert!(f.hues.len() > 900);
    for c in &f.hues {
        assert_eq!(shift_hue(c.c, c.d), c.out, "shiftHue({:?}, {})", c.c, c.d);
    }
}

#[test]
fn focus_decisions_match_typescript() {
    let f = fx();
    assert_eq!(f.focus_cases.len(), 54);
    for c in &f.focus_cases {
        assert_eq!(focus_after(c.current, c.prev.as_deref(), c.session.as_deref(), c.dismissed.as_deref()), c.out, "foco: {:?}/{:?}/{:?}/{:?}", c.current, c.prev, c.session, c.dismissed);
    }
}
