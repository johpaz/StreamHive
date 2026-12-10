//! Lista de fuentes del programa (lo que alimenta el escenario): personas, pantallas compartidas y
//! archivos de la biblioteca. Lógica pura para poder probarla sin interfaz.
use streamhive_client::ParticipantView;
use streamhive_core::model::{Asset, Layout, Program};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Persona (el anfitrión es `host`).
    Person,
    /// Pantalla compartida por esa persona.
    Screen,
    /// Archivo de la biblioteca (`kind`: image, video o audio).
    Asset(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Identidad de la persona, o id del archivo.
    pub id: String,
    pub kind: SourceKind,
    pub name: String,
    /// Está dentro del programa (visible a los espectadores).
    pub on_screen: bool,
    /// Protagonista (solo personas).
    pub lead: bool,
    /// En la sala de espera: aún no puede mostrarse.
    pub waiting: bool,
}

/// Fuentes en el orden en que se leen: personas en pantalla (en el orden del programa), el resto de
/// admitidos, quienes esperan, pantallas compartidas y, al final, archivos de la biblioteca.
/// `host_name` es el nombre del anfitrión; `sharing` las identidades con una pantalla compartida disponible.
pub fn sources_for(program: &Program, participants: &[ParticipantView], host_name: &str, sharing: &[String], assets: &[Asset], name_of: &dyn Fn(&str) -> String) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let person = |id: &str, name: String, waiting: bool| Source { id: id.into(), kind: SourceKind::Person, name, on_screen: program.identities.iter().any(|x| x == id), lead: program.spotlight.as_deref() == Some(id), waiting };
    let mut people: Vec<Source> = vec![person("host", host_name.to_string(), false)];
    people.extend(participants.iter().map(|p| person(&p.id, name_of(&p.id), p.status == "waiting")));
    // En pantalla primero (en su orden del programa), luego admitidos fuera, luego en espera.
    let rank = |s: &Source| -> (u8, usize) {
        if s.waiting {
            (2, 0)
        } else if s.on_screen {
            (0, program.identities.iter().position(|x| *x == s.id).unwrap_or(usize::MAX))
        } else {
            (1, 0)
        }
    };
    people.sort_by_key(|s| rank(s));
    out.extend(people);
    for id in sharing {
        out.push(Source { id: id.clone(), kind: SourceKind::Screen, name: format!("Pantalla de {}", if id == "host" { host_name.to_string() } else { name_of(id) }), on_screen: program.layout == Layout::Screen && program.screen.as_deref() == Some(id.as_str()), lead: false, waiting: false });
    }
    for a in assets {
        out.push(Source { id: a.id.clone(), kind: SourceKind::Asset(a.kind.clone()), name: a.name.clone(), on_screen: program.layout == Layout::Screen && program.media_asset.as_deref() == Some(a.id.as_str()), lead: false, waiting: false });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: &str, status: &str) -> ParticipantView {
        ParticipantView { id: id.into(), name: id.to_uppercase(), status: status.into(), connected: true }
    }
    fn asset(id: &str, kind: &str) -> Asset {
        Asset { id: id.into(), name: format!("{id}.x"), filename: id.into(), mime: String::new(), kind: kind.into(), bytes: 1, created: 0 }
    }
    fn names(id: &str) -> String {
        id.to_uppercase()
    }

    #[test]
    fn people_are_ordered_on_screen_first_then_admitted_then_waiting() {
        let mut p = Program::default();
        p.identities = vec!["b".into(), "host".into()];
        let people = [part("a", "admitted"), part("b", "admitted"), part("w", "waiting")];
        let s = sources_for(&p, &people, "Yo", &[], &[], &names);
        let ids: Vec<&str> = s.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["b", "host", "a", "w"], "orden del programa, luego fuera, luego en espera");
        assert!(s[0].on_screen && s[1].on_screen && !s[2].on_screen);
        assert!(s[3].waiting && !s[3].on_screen);
        assert_eq!(s[1].name, "Yo");
    }

    #[test]
    fn the_lead_is_marked_and_only_one_person() {
        let mut p = Program::default();
        p.identities = vec!["a".into()];
        p.spotlight = Some("a".into());
        let s = sources_for(&p, &[part("a", "admitted")], "Yo", &[], &[], &names);
        assert_eq!(s.iter().filter(|x| x.lead).count(), 1);
        assert!(s.iter().find(|x| x.id == "a").unwrap().lead);
    }

    #[test]
    fn screens_and_files_follow_the_people_and_show_whether_they_are_on_air() {
        let mut p = Program::default();
        p.layout = Layout::Screen;
        p.screen = Some("a".into());
        let s = sources_for(&p, &[part("a", "admitted")], "Yo", &["a".into(), "host".into()], &[asset("v", "video"), asset("i", "image")], &names);
        let kinds: Vec<_> = s.iter().map(|x| x.kind.clone()).collect();
        assert_eq!(kinds, [SourceKind::Person, SourceKind::Person, SourceKind::Screen, SourceKind::Screen, SourceKind::Asset("video".into()), SourceKind::Asset("image".into())]);
        let screens: Vec<_> = s.iter().filter(|x| x.kind == SourceKind::Screen).collect();
        assert!(screens[0].on_screen && !screens[1].on_screen, "solo la pantalla elegida está al aire");
        assert_eq!(screens[1].name, "Pantalla de Yo");
        assert!(s.iter().filter(|x| matches!(x.kind, SourceKind::Asset(_))).all(|x| !x.on_screen));
    }

    #[test]
    fn a_library_file_is_on_air_only_in_the_content_layout() {
        let mut p = Program::default();
        p.media_asset = Some("v".into());
        p.layout = Layout::Grid;
        let off = sources_for(&p, &[], "Yo", &[], &[asset("v", "video")], &names);
        assert!(!off.last().unwrap().on_screen, "con otra composición el archivo no se ve");
        p.layout = Layout::Screen;
        let on = sources_for(&p, &[], "Yo", &[], &[asset("v", "video")], &names);
        assert!(on.last().unwrap().on_screen);
    }
}
