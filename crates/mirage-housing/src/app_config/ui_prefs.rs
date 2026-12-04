use std::collections::HashSet;
#[cfg(any(test, feature = "test-hooks"))]
use std::fs;
#[cfg(any(test, feature = "test-hooks"))]
use std::fs::File;
#[cfg(any(test, feature = "test-hooks"))]
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "test-hooks"))]
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::housing_scene::ids::ZoneScope;

pub const UI_SETTINGS_FILE: &str = "ui_settings.json";
pub const MAX_FAVORITE_STAINS: usize = 64;
pub const MAX_FAVORITE_FURNITURE: usize = 256;
/// A catalog ID only identifies an item within its indoor or outdoor sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FurnitureFavorite {
    pub scope: ZoneScope,
    pub catalog_id: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FurnitureFavorites {
    pub entries: Vec<FurnitureFavorite>,
    pub pending_legacy_ids: Vec<u16>,
}

impl FurnitureFavorites {
    pub fn from_legacy(ids: Vec<u16>) -> Self {
        Self {
            entries: Vec::new(),
            pending_legacy_ids: sanitize_favorite_furniture(ids),
        }
    }

    pub fn sanitized(mut self) -> Self {
        let mut seen = HashSet::new();
        self.entries
            .retain(|key| key.catalog_id != 0 && seen.insert(*key));
        self.pending_legacy_ids = sanitize_favorite_furniture(self.pending_legacy_ids);
        self
    }

    /// Keep unknown numbers until a later catalog can resolve them.
    pub fn resolve_legacy(&mut self, mut exists: impl FnMut(ZoneScope, u16) -> bool) {
        if self.pending_legacy_ids.is_empty() {
            return;
        }
        let mut known: HashSet<_> = self.entries.iter().copied().collect();
        self.pending_legacy_ids.retain(|&catalog_id| {
            let mut resolved = false;
            for scope in [ZoneScope::Interior, ZoneScope::Exterior] {
                if exists(scope, catalog_id) {
                    let key = FurnitureFavorite { scope, catalog_id };
                    if known.insert(key) {
                        self.entries.push(key);
                    }
                    resolved = true;
                }
            }
            !resolved
        });
    }

    pub fn toggle(&mut self, key: FurnitureFavorite) {
        if key.catalog_id == 0 {
            return;
        }
        if let Some(index) = self.entries.iter().position(|entry| *entry == key) {
            self.entries.remove(index);
        } else if self.entries.len() < 2 * MAX_FAVORITE_FURNITURE {
            self.entries.push(key);
        }
    }
}
pub const MIN_UI_SCALE: f32 = 0.75;
pub const MAX_UI_SCALE: f32 = 2.5;
#[cfg(any(test, feature = "test-hooks"))]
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

#[cfg(any(test, feature = "test-hooks"))]
pub fn load_ui_prefs(presets_root: &Path) -> Option<UiPreferences> {
    let path = prefs_path(presets_root);
    let text = fs::read_to_string(&path).ok()?;
    let parsed: UiPreferences = serde_json::from_str(&text).ok()?;
    Some(parsed.sanitized())
}

#[cfg(any(test, feature = "test-hooks"))]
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

pub const DEFAULT_FONT_SIZE_PX: f32 = 14.0;
pub const MIN_FONT_SIZE_PX: f32 = 11.0;
pub const MAX_FONT_SIZE_PX: f32 = 20.0;
pub const PANEL_FONT_SCALE: f32 = 0.86;
pub const FONT_SIZE_PRESETS: [f32; 4] = [12.0, 14.0, 16.0, 18.0];
pub const DEFAULT_UI_SCALE_OVERRIDE: Option<f32> = None;
// `options_modal.rs` replaces the `None` label with the localized `Auto` label at render time;
// keep `(None, "자동")` intact for existing UI VM tests.
pub const UI_SCALE_PRESETS: [(Option<f32>, &str); 6] = [
    (None, "자동"),
    (Some(1.0), "100%"),
    (Some(1.25), "125%"),
    (Some(1.5), "150%"),
    (Some(1.75), "175%"),
    (Some(2.0), "200%"),
];

pub fn clamp_font_size(px: f32) -> f32 {
    if px.is_finite() {
        px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX)
    } else {
        DEFAULT_FONT_SIZE_PX
    }
}

pub fn panel_font_size_px(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * PANEL_FONT_SCALE)
        .round()
        .clamp(10.5, MAX_FONT_SIZE_PX)
}
