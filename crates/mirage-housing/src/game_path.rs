use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use physis::resource::{Resource, SqPackResource};

use crate::assets::exd_fast::{ExhLang, detect_available_languages};
use crate::assets::{FastSqPack, SqPackReaderPool};

pub const DEFAULT_GAME_DIR: &str = r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameDirInfo {
    pub game_dir: PathBuf,
    pub version: Option<String>,
    pub languages: Vec<ExhLang>,
    pub is_dawntrail: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameDirError {
    MissingDirectory,
    MissingSqPack,
    PreDawntrail { version: Option<String> },
}

/// Normalizes a user-picked FFXIV folder (`FINAL FANTASY XIV ...`, `.../game`, or `.../game/sqpack`)
/// down to the `game/` directory containing `sqpack/`.
pub fn normalize_game_dir(raw: &Path) -> PathBuf {
    if raw.join("sqpack").is_dir() {
        return raw.to_path_buf();
    }
    let nested = raw.join("game");
    if nested.join("sqpack").is_dir() {
        return nested;
    }
    if raw
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("sqpack"))
        && let Some(parent) = raw.parent()
    {
        return parent.to_path_buf();
    }
    raw.to_path_buf()
}

/// Checks whether a normalized FFXIV directory is a valid Dawntrail (7.x) client installation.
pub fn inspect_game_dir(raw: &Path) -> Result<GameDirInfo, GameDirError> {
    inspect_dir_inner(raw, true)
}

/// Checks whether a directory contains valid FFXIV SqPack EXD data for supplying extra languages.
/// Unlike `inspect_game_dir`, older client patches without `sqpack/ex5` are accepted.
pub fn inspect_language_client_dir(raw: &Path) -> Result<GameDirInfo, GameDirError> {
    inspect_dir_inner(raw, false)
}

fn inspect_dir_inner(raw: &Path, require_dawntrail: bool) -> Result<GameDirInfo, GameDirError> {
    if raw.as_os_str().is_empty() {
        return Err(GameDirError::MissingDirectory);
    }
    let game_dir = normalize_game_dir(raw);
    if !game_dir.is_dir() {
        return Err(GameDirError::MissingDirectory);
    }
    let root_index = game_dir
        .join("sqpack")
        .join("ffxiv")
        .join("0a0000.win32.index");
    if !root_index.is_file() {
        return Err(GameDirError::MissingSqPack);
    }

    let version = fs::read_to_string(game_dir.join("ffxivgame.ver"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let is_dawntrail = game_dir.join("sqpack").join("ex5").is_dir();
    if require_dawntrail && !is_dawntrail {
        return Err(GameDirError::PreDawntrail { version });
    }

    let dir_str = game_dir.to_string_lossy().into_owned();
    let resource = SqPackResource::from_existing(&dir_str);
    let fast = FastSqPack::new(&game_dir, &resource.repositories, resource.platform());
    let mut pool = SqPackReaderPool::default();
    let languages = if fast.exists("exd/root.exl") {
        detect_available_languages(&fast, &mut pool)
    } else {
        Vec::new()
    };

    Ok(GameDirInfo {
        game_dir,
        version,
        languages,
        is_dawntrail,
    })
}

/// Opens a `FastSqPack` reader for a validated language-client installation directory.
pub fn open_fast_sqpack(raw: &Path) -> Option<Arc<FastSqPack>> {
    let info = inspect_language_client_dir(raw).ok()?;
    let dir_str = info.game_dir.to_string_lossy().into_owned();
    let resource = SqPackResource::from_existing(&dir_str);
    let fast = Arc::new(FastSqPack::new(
        &info.game_dir,
        &resource.repositories,
        resource.platform(),
    ));
    fast.exists("exd/root.exl").then_some(fast)
}

/// Compares two FFXIV installation paths after normalization (case-insensitive on Windows).
pub fn paths_same(a: &Path, b: &Path) -> bool {
    let na = normalize_game_dir(a);
    let nb = normalize_game_dir(b);
    if cfg!(windows) {
        na.to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
    } else {
        na == nb
    }
}

pub fn discover_installed_game_dirs() -> Vec<GameDirInfo> {
    let mut candidates = Vec::<PathBuf>::new();
    candidates.push(PathBuf::from(DEFAULT_GAME_DIR));

    const RELATIVE_SUFFIXES: [&str; 9] = [
        r"SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
        r"Program Files (x86)\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
        r"Program Files\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
        r"Program Files (x86)\Steam\steamapps\common\FINAL FANTASY XIV Online\game",
        r"SteamLibrary\steamapps\common\FINAL FANTASY XIV Online\game",
        r"Program Files (x86)\FINAL FANTASY XIV - KOREA\game",
        r"FINAL FANTASY XIV - KOREA\game",
        r"WeGameApps\rail_apps\ffxiv\game",
        r"USERJOY\FINAL FANTASY XIV TC\game",
    ];
    for drive in ['C', 'D', 'E', 'F', 'G'] {
        for suffix in RELATIVE_SUFFIXES {
            candidates.push(PathBuf::from(format!(r"{drive}:\{suffix}")));
        }
    }

    let mut seen = HashSet::<String>::new();
    let mut found = Vec::new();
    for path in candidates {
        if let Ok(info) = inspect_game_dir(&path) {
            let key = info.game_dir.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                found.push(info);
            }
        }
    }
    found
}

pub fn format_languages_summary(langs: &[ExhLang]) -> String {
    let codes: Vec<&str> = langs
        .iter()
        .filter(|&&l| l != ExhLang::None)
        .map(|l| match l {
            ExhLang::Ja => "JA",
            ExhLang::En => "EN",
            ExhLang::De => "DE",
            ExhLang::Fr => "FR",
            ExhLang::Ko => "KO",
            ExhLang::Chs => "CHS",
            ExhLang::Tc => "TC",
            ExhLang::None => "",
        })
        .collect();
    if codes.is_empty() {
        "—".to_owned()
    } else {
        codes.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let uniq = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("mp_game_path_{name}_{uniq}"));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn normalize_game_dir_handles_root_game_and_sqpack_folders() {
        let tmp = TempDir::new("norm");
        let root = &tmp.0;
        let game = root.join("game");
        let sqpack = game.join("sqpack");
        fs::create_dir_all(&sqpack).unwrap();

        assert_eq!(normalize_game_dir(root), game);
        assert_eq!(normalize_game_dir(&game), game);
        assert_eq!(normalize_game_dir(&sqpack), game);
    }

    #[test]
    fn inspect_game_dir_reports_missing_and_pre_dawntrail() {
        let tmp = TempDir::new("err");
        assert_eq!(
            inspect_game_dir(&tmp.0.join("does-not-exist")),
            Err(GameDirError::MissingDirectory)
        );

        let game = tmp.0.join("game");
        fs::create_dir_all(game.join("sqpack").join("ffxiv")).unwrap();
        assert_eq!(inspect_game_dir(&game), Err(GameDirError::MissingSqPack));

        fs::write(
            game.join("sqpack").join("ffxiv").join("0a0000.win32.index"),
            b"",
        )
        .unwrap();
        fs::write(game.join("ffxivgame.ver"), b"2023.10.01.0000.0000\n").unwrap();
        assert_eq!(
            inspect_game_dir(&tmp.0),
            Err(GameDirError::PreDawntrail {
                version: Some("2023.10.01.0000.0000".to_owned()),
            })
        );
    }
}
