use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use super::{AppSettings, SETTINGS_FILE, SETTINGS_SCHEMA_VERSION};
use crate::ui_prefs::{FurnitureFavorites, UiPreferences, prefs_path};

static SETTINGS_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn resolve_settings_path(presets_root: &Path) -> PathBuf {
    if presets_root.file_name().and_then(|n| n.to_str()) == Some("presets")
        && let Some(parent) = presets_root.parent()
    {
        return parent.join(SETTINGS_FILE);
    }
    presets_root.join(SETTINGS_FILE)
}

struct LoadedSettings {
    settings: AppSettings,
    migration_backup: Option<(PathBuf, Vec<u8>)>,
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

fn decode_settings(bytes: &[u8]) -> Result<(AppSettings, bool)> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
    let object = value
        .as_object()
        .context("Settings must be a JSON object")?;
    let version = match object.get("schema_version") {
        Some(version) => version
            .as_u64()
            .context("Invalid settings schema_version")?,
        None => 1,
    };
    match version {
        1 => {
            if let Some(favorites) = value.pointer_mut("/interface/favorite_furniture") {
                let ids: Vec<u16> = serde_json::from_value(favorites.take())?;
                *favorites = serde_json::to_value(FurnitureFavorites::from_legacy(ids))?;
            }
        }
        v if v == u64::from(SETTINGS_SCHEMA_VERSION) => {}
        _ => bail!("Unsupported settings schema version {version}"),
    }
    let settings: AppSettings = serde_json::from_value(value)?;
    Ok((settings.sanitized(), version == 1))
}

fn read_settings(presets_root: &Path) -> Result<LoadedSettings> {
    let target = resolve_settings_path(presets_root);
    if let Some(bytes) = read_optional(&target)? {
        let (settings, migrating) =
            decode_settings(&bytes).with_context(|| format!("Decoding {}", target.display()))?;
        return Ok(LoadedSettings {
            settings,
            migration_backup: migrating.then_some((target, bytes)),
        });
    }
    let mut settings = AppSettings::default();
    let legacy_path = prefs_path(presets_root);
    let Some(bytes) = read_optional(&legacy_path)? else {
        return Ok(LoadedSettings {
            settings,
            migration_backup: None,
        });
    };
    let legacy = serde_json::from_slice::<UiPreferences>(&bytes)
        .with_context(|| format!("Decoding {}", legacy_path.display()))?
        .sanitized();
    settings.interface.font_size_px = legacy.font_size_px;
    settings.interface.favorite_stains = legacy.favorite_stains;
    settings.interface.favorite_furniture =
        FurnitureFavorites::from_legacy(legacy.favorite_furniture);
    Ok(LoadedSettings {
        settings,
        migration_backup: Some((legacy_path, bytes)),
    })
}

pub struct StartupSettings {
    pub settings: AppSettings,
    /// Only a successfully decoded legacy source needs a write without a user edit.
    pub migration_pending: bool,
}

pub fn load_or_migrate_settings(presets_root: &Path) -> StartupSettings {
    match read_settings(presets_root) {
        Ok(loaded) => StartupSettings {
            settings: loaded.settings,
            migration_pending: loaded.migration_backup.is_some(),
        },
        Err(error) => {
            tracing::warn!(target: "mirage_prism::startup", operation = "settings_read", error_kind = crate::logging::error_kind(&error), "Settings unavailable; using defaults");
            StartupSettings {
                settings: AppSettings::default(),
                migration_pending: false,
            }
        }
    }
}

fn write_synced_temp(target: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let seq = SETTINGS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_added_extension(format!("tmp.{}.{seq}", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("Staging {}", target.display()));
    }
    Ok(tmp)
}

fn preserve_original(source: &Path, bytes: &[u8]) -> Result<()> {
    // Serialize cooperating migrations before checking or publishing their first backup.
    let mut original = File::open(source)?;
    original
        .try_lock()
        .with_context(|| format!("Locking {}", source.display()))?;
    let mut current = Vec::new();
    original.read_to_end(&mut current)?;
    if current != bytes {
        bail!("Settings changed during migration: {}", source.display());
    }
    let backup = source.with_extension("json.bak");
    if let Some(previous) = read_optional(&backup)? {
        if previous != bytes {
            bail!("Existing settings backup differs from {}", source.display());
        }
        return Ok(());
    }
    let tmp = write_synced_temp(&backup, bytes)?;
    if let Err(error) = fs::rename(&tmp, &backup) {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("Publishing {}", backup.display()));
    }
    Ok(())
}

/// Recheck the source before writing so an unknown version, corrupted file, or
/// failed read cannot be replaced by in-memory defaults on shutdown.
pub fn save_settings(presets_root: &Path, settings: &AppSettings) -> Result<()> {
    let loaded = read_settings(presets_root)?;
    let json = serde_json::to_vec_pretty(&settings.clone().sanitized())?;
    let target = resolve_settings_path(presets_root);
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = write_synced_temp(&target, &json)?;
    let replaced = (|| -> Result<()> {
        if let Some((source, bytes)) = loaded.migration_backup {
            preserve_original(&source, &bytes)?;
        }
        fs::rename(&tmp, &target)?;
        Ok(())
    })();
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced.with_context(|| format!("Saving {}", target.display()))
}
