use crate::cli::DEFAULT_DB_PATH;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) use ffxiv_render_core::test_fixtures::game_dir;

pub(crate) static NATIVE_WINDOW_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn db_path() -> &'static Path {
    static DB: OnceLock<PathBuf> = OnceLock::new();
    DB.get_or_init(|| {
        std::env::var_os("MIRAGE_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DB_PATH))
    })
    .as_path()
}
