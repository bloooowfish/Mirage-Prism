use std::collections::HashSet;
use std::fs;
#[cfg(test)]
use std::fs::File;
#[cfg(test)]
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use super::{DEFAULT_FONT_SIZE_PX, DEFAULT_UI_SCALE_OVERRIDE, clamp_font_size};

pub const UI_SETTINGS_FILE: &str = "ui_settings.json";
pub const MAX_FAVORITE_STAINS: usize = 64;
pub const MAX_FAVORITE_FURNITURE: usize = 256;
const MIN_UI_SCALE: f32 = 0.5;
const MAX_UI_SCALE: f32 = 2.5;
#[cfg(test)]
static PREFS_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPreferences {
    pub font_size_px: f32,
    pub ui_scale_override: Option<f32>,
    #[serde(default)]
    pub favorite_stains: Vec<u8>,
    #[serde(default)]
    pub favorite_furniture: Vec<u16>,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            font_size_px: DEFAULT_FONT_SIZE_PX,
            ui_scale_override: DEFAULT_UI_SCALE_OVERRIDE,
            favorite_stains: Vec::new(),
            favorite_furniture: Vec::new(),
        }
    }
}

pub fn sanitize_favorite_stains(stains: Vec<u8>) -> Vec<u8> {
    let mut seen = [false; 256];
    let mut out = Vec::with_capacity(stains.len().min(MAX_FAVORITE_STAINS));
    for id in stains {
        if id == 0 || seen[usize::from(id)] {
            continue;
        }
        seen[usize::from(id)] = true;
        out.push(id);
        if out.len() >= MAX_FAVORITE_STAINS {
            break;
        }
    }
    out
}

pub fn sanitize_favorite_furniture(items: Vec<u16>) -> Vec<u16> {
    let mut seen = HashSet::with_capacity(items.len().min(MAX_FAVORITE_FURNITURE));
    let mut out = Vec::with_capacity(items.len().min(MAX_FAVORITE_FURNITURE));
    for id in items {
        if id == 0 || !seen.insert(id) {
            continue;
        }
        out.push(id);
        if out.len() >= MAX_FAVORITE_FURNITURE {
            break;
        }
    }
    out
}

impl UiPreferences {
    pub fn sanitized(self) -> Self {
        let font_size_px = clamp_font_size(self.font_size_px);
        let ui_scale_override = self
            .ui_scale_override
            .filter(|s| s.is_finite())
            .map(|s| s.clamp(MIN_UI_SCALE, MAX_UI_SCALE));
        let favorite_stains = sanitize_favorite_stains(self.favorite_stains);
        let favorite_furniture = sanitize_favorite_furniture(self.favorite_furniture);
        Self {
            font_size_px,
            ui_scale_override,
            favorite_stains,
            favorite_furniture,
        }
    }
}

pub fn prefs_path(presets_root: &Path) -> PathBuf {
    presets_root.join(UI_SETTINGS_FILE)
}

pub fn load_ui_prefs(presets_root: &Path) -> Option<UiPreferences> {
    let path = prefs_path(presets_root);
    let text = fs::read_to_string(&path).ok()?;
    let parsed: UiPreferences = serde_json::from_str(&text).ok()?;
    Some(parsed.sanitized())
}

#[cfg(test)]
pub fn save_ui_prefs(presets_root: &Path, prefs: &UiPreferences) {
    let sanitized = prefs.clone().sanitized();
    let Ok(json) = serde_json::to_string_pretty(&sanitized) else {
        return;
    };
    if fs::create_dir_all(presets_root).is_err() {
        return;
    }
    let target = prefs_path(presets_root);
    let pid = std::process::id();
    let seq = PREFS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = presets_root.join(format!("{UI_SETTINGS_FILE}.tmp.{pid}.{seq}"));
    let written = File::create(&tmp).and_then(|mut f| {
        f.write_all(json.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}
