//! Mirage Prism housing domain library: catalog, SQLite estate DB, editor kernel,
//! settings, keybinds, localization and housing scene assembly (CPU only; zero Win32/egui).

// Keep historical `crate::{assets, diag, logging, scene}` paths resolvable without churn.
use diagnostics as logging;
use ffxiv_assets as assets;
use ffxiv_assets::diag;
use ffxiv_scene as scene;

pub mod app_config;
pub mod catalog;
pub mod db;
pub mod diagnostics;
pub mod editor;
pub mod housing_assets;
pub mod housing_scene;
pub mod i18n;
pub mod model;
#[cfg(any(test, feature = "test-hooks"))]
pub mod test_fixtures;

pub use app_config::{ffxiv_cfg, game_path, keybinds, settings, ui_prefs};

#[cfg(test)]
mod tests;
