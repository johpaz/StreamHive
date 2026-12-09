//! Alerta de llegada a la sala de espera (`arrivals` de `frontend/src/ArrivalAlert.tsx`).
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub name: String,
}

/// Quién es nuevo respecto a los ya vistos (los que estaban al abrir la app no avisan).
pub fn arrivals<'a>(seen: &HashSet<String>, waiting: &'a [Waiting]) -> Vec<&'a Waiting> {
    waiting.iter().filter(|p| !seen.contains(&p.id)).collect()
}
