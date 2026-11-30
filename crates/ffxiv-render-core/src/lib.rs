//! Standalone FFXIV 7.58 rendering core: SqPack asset parsing (`assets`), CPU scene
//! evaluation (`scene`) and Direct3D 11 submission (`renderer`).
//!
//! The crate has no dependency on the housing application layers (editor, catalog,
//! database, window, UI, `egui`, SQLite or debug comparison tooling).

pub mod assets;
pub mod diag;
pub mod renderer;
pub mod scene;

/// Installed-game fixture locations shared by core and downstream test suites.
#[cfg(any(test, feature = "test-hooks"))]
pub mod test_fixtures;

#[cfg(test)]
mod tests;
