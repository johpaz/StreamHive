//! Lógica pura de la interfaz de StreamHive: sin UI, sin red, sin reloj propio. Es la traducción
//! fiel de `frontend/src/{composition,media}.ts`; los tests replican los de `frontend/*.test.ts`.
pub mod arrival;
pub mod chat;
pub mod color;
pub mod composition;
pub mod focus;
pub mod scene_summary;
pub mod slate;
pub use streamhive_model as model;
