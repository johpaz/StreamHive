//! Pruebas diferenciales de chat y alerta de llegada contra el TypeScript original
//! (`bun core/tests/gen_chat_fixture.ts`).
use serde::Deserialize;
use std::collections::HashSet;
use streamhive_core::arrival::{Waiting, arrivals};
use streamhive_core::chat::*;

#[derive(Deserialize)]
struct Scenario {
    previous: Vec<ChatMessage>,
    incoming: Vec<ChatMessage>,
    out: Vec<ChatMessage>,
}
#[derive(Deserialize)]
struct Part {
    text: String,
    href: Option<String>,
}
#[derive(Deserialize)]
struct Link {
    text: String,
    out: Vec<Part>,
}
#[derive(Deserialize)]
struct Bytes {
    n: u64,
    out: String,
}
#[derive(Deserialize)]
struct Mime {
    mime: String,
    out: bool,
}
#[derive(Deserialize)]
struct File {
    id: String,
    conv: String,
    out: String,
}
#[derive(Deserialize)]
struct W {
    id: String,
    name: String,
}
#[derive(Deserialize)]
struct Arr {
    seen: Vec<String>,
    waiting: Vec<W>,
    out: Vec<W>,
}
#[derive(Deserialize)]
struct Fixture {
    accept: String,
    max: u64,
    scenarios: Vec<Scenario>,
    links: Vec<Link>,
    bytes: Vec<Bytes>,
    mimes: Vec<Mime>,
    files: Vec<File>,
    arr: Vec<Arr>,
}
fn fx() -> Fixture {
    serde_json::from_str(include_str!("fixtures/chat.json")).expect("fixture")
}

#[test]
fn merging_messages_matches_typescript() {
    for (i, s) in fx().scenarios.iter().enumerate() {
        assert_eq!(merge_messages(&s.previous, &s.incoming), s.out, "escenario {i}");
    }
}

#[test]
fn links_match_typescript() {
    let f = fx();
    assert!(f.links.len() > 50);
    for c in &f.links {
        let got: Vec<(String, Option<String>)> = link_parts(&c.text).into_iter().map(|p| (p.text, p.href)).collect();
        let want: Vec<(String, Option<String>)> = c.out.iter().map(|p| (p.text.clone(), p.href.clone())).collect();
        assert_eq!(got, want, "texto {:?}", c.text);
    }
}

#[test]
fn sizes_images_and_urls_match_typescript() {
    let f = fx();
    assert_eq!((CHAT_FILE_ACCEPT, CHAT_FILE_MAX), (f.accept.as_str(), f.max));
    assert!(f.bytes.len() > 100);
    for c in &f.bytes {
        assert_eq!(format_bytes(c.n), c.out, "{} bytes", c.n);
    }
    for c in &f.mimes {
        assert_eq!(is_chat_image(&c.mime), c.out, "{:?}", c.mime);
    }
    for c in &f.files {
        assert_eq!(chat_file_path(&c.id, &c.conv), c.out, "{:?} {:?}", c.id, c.conv);
    }
}

#[test]
fn arrivals_match_typescript() {
    for c in &fx().arr {
        let seen: HashSet<String> = c.seen.iter().cloned().collect();
        let waiting: Vec<Waiting> = c.waiting.iter().map(|w| Waiting { id: w.id.clone(), name: w.name.clone() }).collect();
        let got: Vec<(&str, &str)> = arrivals(&seen, &waiting).iter().map(|w| (w.id.as_str(), w.name.as_str())).collect();
        let want: Vec<(&str, &str)> = c.out.iter().map(|w| (w.id.as_str(), w.name.as_str())).collect();
        assert_eq!(got, want, "seen={:?}", c.seen);
    }
}
