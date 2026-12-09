//! Modo foco (`frontend/src/useFocusMode.ts`): la decisión pura, sin estado de UI.

/// Decide el foco cuando cambia la sesión (id de la sesión en marcha, o `None`).
/// Entra en cada sesión nueva salvo que ya se hubiera salido de ella; sale al terminar.
pub fn focus_after(current: bool, previous: Option<&str>, session: Option<&str>, dismissed: Option<&str>) -> bool {
    if session == previous {
        return current;
    }
    match session {
        None => false,
        Some(s) => Some(s) != dismissed,
    }
}
