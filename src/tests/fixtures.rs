use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) use ffxiv_assets::test_fixtures::game_dir;

pub(crate) static NATIVE_WINDOW_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn db_path() -> &'static Path {
    static DB: OnceLock<PathBuf> = OnceLock::new();
    DB.get_or_init(|| {
        if let Some(env_path) = std::env::var_os("MIRAGE_DB_PATH") {
            return PathBuf::from(env_path);
        }
        let manifest_relative = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("Foundation")
            .join("world.db");
        if manifest_relative.is_file() {
            return manifest_relative;
        }
        PathBuf::from("world.db")
    })
    .as_path()
}
