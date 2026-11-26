use crate::cli::{DEFAULT_DB_PATH, DEFAULT_GAME_DIR};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) static NATIVE_WINDOW_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn fixture_path(slot: &'static OnceLock<PathBuf>, name: &str, default: &str) -> &'static Path {
    slot.get_or_init(|| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(default))
    })
    .as_path()
}
pub(crate) fn game_dir() -> &'static Path {
    static GAME: OnceLock<PathBuf> = OnceLock::new();
    fixture_path(&GAME, "MIRAGE_GAME_DIR", DEFAULT_GAME_DIR)
}
pub(crate) fn db_path() -> &'static Path {
    static DB: OnceLock<PathBuf> = OnceLock::new();
    fixture_path(&DB, "MIRAGE_DB_PATH", DEFAULT_DB_PATH)
}
