use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DEFAULT_GAME_DIR: &str =
    r"C:\Program Files (x86)\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game";

/// SHA-256 fingerprint of the retail 7.58 `common/graphics/common_shader_param.spm`.
pub const COMMON_SPM_758_SHA256: &str =
    "aeeb81fb268e95b5262724f06fef5e537abca52b0d93ebac3ba25b161ca55a5f";

/// Installed game directory (`MIRAGE_GAME_DIR`, or the default retail location).
pub fn game_dir() -> &'static Path {
    static GAME: OnceLock<PathBuf> = OnceLock::new();
    GAME.get_or_init(|| {
        if let Some(env_path) = std::env::var_os("MIRAGE_GAME_DIR") {
            return PathBuf::from(env_path);
        }
        for drive in ['C', 'D', 'E', 'F', 'G'] {
            for suffix in [
                r"Program Files (x86)\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
                r"SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
            ] {
                let candidate = PathBuf::from(format!(r"{drive}:\{suffix}"));
                if candidate.join("sqpack").is_dir() {
                    return candidate;
                }
            }
        }
        PathBuf::from(DEFAULT_GAME_DIR)
    })
    .as_path()
}
