//! Agam desktop UI layer (Slint views and view-models).
//!
//! Concrete Slint windows, overlay pill, and settings UI will be added in Wave 2.

pub use agam_core;
pub use agam_engine;
pub use agam_models;
pub use agam_store;

/// Placeholder descriptor returned by the UI stub until Slint views are wired in Wave 2.
pub fn ui_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
