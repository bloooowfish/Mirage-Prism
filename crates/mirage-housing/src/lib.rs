//! Mirage Prism housing domain library: catalog, SQLite estate DB, editor kernel,
//! settings, keybinds, localization and housing scene assembly (CPU only; zero Win32/egui).

// Keep historical `crate::{assets, diag, logging, scene}` paths resolvable without churn.
use diagnostics as logging;
use ffxiv_assets as assets;
use ffxiv_assets::diag;
use ffxiv_scene as scene;

pub mod catalog;
pub mod db;
pub mod diagnostics;
pub mod editor;
pub mod ffxiv_cfg;
pub mod game_path;
pub mod housing_assets;
pub mod housing_scene;
pub mod i18n;
pub mod icon_loader;
pub mod keybinds;
pub mod settings;
#[cfg(any(test, feature = "test-hooks"))]
pub mod test_fixtures;
pub mod ui_prefs;

#[cfg(test)]
mod tests;
