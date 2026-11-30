use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DEFAULT_GAME_DIR: &str = r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game";

/// SHA-256 fingerprint of the retail 7.58 `common/graphics/common_shader_param.spm`.
pub const COMMON_SPM_758_SHA256: &str =
    "aeeb81fb268e95b5262724f06fef5e537abca52b0d93ebac3ba25b161ca55a5f";

/// Installed game directory (`MIRAGE_GAME_DIR`, or the default retail location).
pub fn game_dir() -> &'static Path {
    static GAME: OnceLock<PathBuf> = OnceLock::new();
    GAME.get_or_init(|| {
        std::env::var_os("MIRAGE_GAME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_GAME_DIR))
    })
    .as_path()
}
