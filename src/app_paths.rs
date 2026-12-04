use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static WRITE_PROBE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppDataPaths {
    pub data_root: PathBuf,
    pub presets_dir: PathBuf,
    pub captures_dir: PathBuf,
    pub shader_cache_dir: PathBuf,
    pub fonts_dir: PathBuf,
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn data_root_candidates(
    env_data: Option<&Path>,
    exe_dir: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    [
        env_data.map(Path::to_path_buf),
        exe_dir.map(|d| d.join("data")),
        local_app_data.map(|d| d.join("Mirage Prism")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn ensure_writable_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let seq = WRITE_PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".mp-write-probe-{}-{seq}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn migrate_legacy_portable_files(exe_dir: &Path, data_root: &Path) {
    if fs::create_dir_all(data_root).is_err() {
        return;
    }
    for entry in ["settings.json", "presets", "captures"] {
        let legacy = exe_dir.join(entry);
        let target = data_root.join(entry);
        if legacy.exists() && !target.exists() {
            let _ = fs::rename(&legacy, &target);
        }
    }
}

pub(crate) fn resolve_app_paths(cli_presets: Option<&Path>) -> AppDataPaths {
    let env_data = env_path("MIRAGE_PRISM_DATA_DIR");
    let env_presets = env_path("MIRAGE_PRISM_PRESETS_DIR");
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let local_app_data = env_path("LOCALAPPDATA");

    let candidates = data_root_candidates(
        env_data.as_deref(),
        exe_dir.as_deref(),
        local_app_data.as_deref(),
    );
    let portable_default = exe_dir.as_deref().map(|d| d.join("data"));

    let data_root = candidates
        .iter()
        .find(|dir| ensure_writable_dir(dir))
        .cloned()
        .or_else(|| candidates.into_iter().next())
        .unwrap_or_else(|| PathBuf::from("data"));

    if env_data.is_none()
        && cli_presets.is_none()
        && env_presets.is_none()
        && let (Some(exe), Some(portable)) = (exe_dir.as_deref(), portable_default.as_deref())
        && data_root == portable
    {
        migrate_legacy_portable_files(exe, &data_root);
    }

    let presets_dir = cli_presets
        .map(Path::to_path_buf)
        .or(env_presets)
        .unwrap_or_else(|| data_root.join("presets"));

    AppDataPaths {
        captures_dir: data_root.join("captures"),
        shader_cache_dir: data_root.join("cache").join("shaders"),
        fonts_dir: data_root.join("fonts"),
        presets_dir,
        data_root,
    }
}

#[cfg(test)]
mod tests {
    use super::{data_root_candidates, migrate_legacy_portable_files};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("mp-app-paths-{tag}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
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
    fn quick_no_assets_app_paths_candidate_precedence() {
        let env_dir = Path::new(r"C:\CustomData");
        let exe_dir = Path::new(r"C:\MiragePrism");
        let local = Path::new(r"C:\Users\Test\AppData\Local");

        assert_eq!(
            data_root_candidates(Some(env_dir), Some(exe_dir), Some(local)),
            vec![
                env_dir.to_path_buf(),
                exe_dir.join("data"),
                local.join("Mirage Prism"),
            ]
        );
        assert_eq!(
            data_root_candidates(None, Some(exe_dir), Some(local)),
            vec![exe_dir.join("data"), local.join("Mirage Prism")]
        );
    }

    #[test]
    fn quick_no_assets_app_paths_legacy_migration_moves_only_missing_targets() {
        let tmp = TempDir::new("migrate");
        let exe_dir = tmp.0.join("app");
        let data_root = exe_dir.join("data");
        fs::create_dir_all(exe_dir.join("presets")).unwrap();
        fs::create_dir_all(exe_dir.join("captures")).unwrap();
        fs::write(exe_dir.join("settings.json"), b"legacy-settings").unwrap();
        fs::write(exe_dir.join("presets").join("p1.json"), b"p1").unwrap();
        fs::write(exe_dir.join("captures").join("shot.png"), b"png").unwrap();

        // Pre-existing captures in data/ must not be overwritten.
        fs::create_dir_all(data_root.join("captures")).unwrap();
        fs::write(data_root.join("captures").join("new.png"), b"keep").unwrap();

        migrate_legacy_portable_files(&exe_dir, &data_root);

        assert!(!exe_dir.join("settings.json").exists());
        assert!(!exe_dir.join("presets").exists());
        assert!(exe_dir.join("captures").exists());

        assert_eq!(
            fs::read(data_root.join("settings.json")).unwrap(),
            b"legacy-settings"
        );
        assert_eq!(
            fs::read(data_root.join("presets").join("p1.json")).unwrap(),
            b"p1"
        );
        assert!(data_root.join("captures").join("new.png").exists());
        assert!(!data_root.join("captures").join("shot.png").exists());
    }
}
