use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, anyhow, bail};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::catalog::HousingCatalog;
use crate::db::FurnitureObjectData;
use crate::editor::document::{
    PlacedObject, PresetId, Transform3D, normalize_yaw, sanitize_finite,
};
use crate::editor::interchange::{decode_json_text_bytes, read_preset_json_file};
use crate::editor::makeplace::{
    decode_rmp_custom_design_value, is_rmp_custom_design_root, peek_rmp_custom_design_name,
};
use crate::housing_scene::ids::ZoneScope;

pub const CUSTOM_DESIGN_SCHEMA_VERSION: u32 = 1;
pub const DESIGNS_DIR_NAME: &str = "designs";

const DESIGN_EXT: &str = ".json";
/// Sub-folder of the designs root that receives deleted designs and the
/// previous version of overwritten designs. `list` only scans regular files
/// in the root, so nothing in here shows up in the Designs drawer.
pub const DESIGN_TRASH_DIR_NAME: &str = "trash";
static DESIGN_ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomDesignItem {
    pub catalog_id: u16,
    pub item_id: u32,
    /// Offset from the design's bottom-center anchor `[avg_x, min_y, avg_z]`.
    pub rel_pos: [f32; 3],
    /// Relative yaw in radians (normalized to `(-PI, PI]`).
    pub rel_rotation_rad: f32,
    pub stain: u8,
    #[serde(default)]
    pub material_item_key: u16,
    #[serde(default)]
    pub sgb_state: u8,
    #[serde(default)]
    pub object_data: FurnitureObjectData,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vfx_disabled: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomDesign {
    pub schema_version: u32,
    pub id: PresetId,
    pub name: String,
    pub scope: ZoneScope,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    pub items: Vec<CustomDesignItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignSummary {
    pub id: PresetId,
    pub name: String,
    pub scope: ZoneScope,
    pub item_count: usize,
    /// Up to 4 distinct representative `catalog_id`s for thumbnail previews.
    pub preview_catalog_ids: Vec<u16>,
    pub updated_at_unix: u64,
}

/// The editor owns exactly one placement target. The pointer arbitrator owns only gesture geometry.
#[derive(Clone, Debug)]
pub enum PlacementTarget {
    Furniture {
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    },
    Design(Box<CustomDesign>),
}

impl PlacementTarget {
    pub fn design_mut(&mut self) -> Option<&mut CustomDesign> {
        match self {
            Self::Design(design) => Some(design),
            Self::Furniture { .. } => None,
        }
    }

    pub fn is_design(&self, id: &PresetId) -> bool {
        matches!(self,Self::Design(d) if &d.id == id)
    }
}

impl CustomDesign {
    pub fn require_scope(&self, scope: ZoneScope) -> Result<()> {
        anyhow::ensure!(
            self.scope == scope,
            "Design '{}' belongs to {:?}, current scope is {scope:?}",
            self.id.as_str(),
            self.scope
        );
        Ok(())
    }

    pub fn summary(&self) -> DesignSummary {
        let mut preview_catalog_ids = Vec::with_capacity(4);
        for item in &self.items {
            if !preview_catalog_ids.contains(&item.catalog_id) {
                preview_catalog_ids.push(item.catalog_id);
                if preview_catalog_ids.len() == 4 {
                    break;
                }
            }
        }
        DesignSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            scope: self.scope,
            item_count: self.items.len(),
            preview_catalog_ids,
            updated_at_unix: self.updated_at_unix,
        }
    }

    fn validate_and_sanitize(&mut self) -> Result<()> {
        validate_design_header(self.schema_version, &self.id, self.items.len())?;
        if self.name.trim().is_empty() {
            self.name = self.id.as_str().to_owned();
        }
        for item in &mut self.items {
            for coord in &mut item.rel_pos {
                *coord = clean_zero(sanitize_finite(*coord, 0.0));
            }
            item.rel_rotation_rad = normalize_yaw(item.rel_rotation_rad);
        }
        Ok(())
    }
}

pub fn build_design_from_objects(
    id: PresetId,
    name: String,
    scope: ZoneScope,
    objects: &[PlacedObject],
    now_ms: u64,
) -> Result<CustomDesign> {
    if objects.is_empty() {
        bail!("Cannot build custom design from an empty selection");
    }
    PresetId::new(id.as_str())?;

    let mut sum_x = 0.0_f64;
    let mut sum_z = 0.0_f64;
    let mut min_y = f32::INFINITY;
    for obj in objects {
        let tf = obj.transform.sanitized();
        sum_x += f64::from(tf.pos[0]);
        sum_z += f64::from(tf.pos[2]);
        min_y = min_y.min(tf.pos[1]);
    }
    let count = objects.len() as f64;
    let avg_x = (sum_x / count) as f32;
    let avg_z = (sum_z / count) as f32;

    let items = objects
        .iter()
        .map(|obj| {
            let tf = obj.transform.sanitized();
            CustomDesignItem {
                catalog_id: obj.catalog_id,
                item_id: obj.item_id,
                rel_pos: [
                    clean_zero(sanitize_finite(tf.pos[0] - avg_x, 0.0)),
                    clean_zero(sanitize_finite(tf.pos[1] - min_y, 0.0)),
                    clean_zero(sanitize_finite(tf.pos[2] - avg_z, 0.0)),
                ],
                rel_rotation_rad: normalize_yaw(tf.rotation_rad),
                stain: obj.stain,
                material_item_key: obj.material_item_key,
                sgb_state: obj.sgb_state,
                object_data: obj.object_data.clone(),
                vfx_disabled: obj.vfx_disabled,
            }
        })
        .collect();

    let trimmed = name.trim();
    let clean_name = if trimmed.is_empty() {
        id.as_str().to_owned()
    } else {
        trimmed.to_owned()
    };
    let now_unix = now_ms / 1000;

    Ok(CustomDesign {
        schema_version: CUSTOM_DESIGN_SCHEMA_VERSION,
        id,
        name: clean_name,
        scope,
        created_at_unix: now_unix,
        updated_at_unix: now_unix,
        items,
    })
}

pub fn instantiate_design_item_transform(
    item: &CustomDesignItem,
    anchor_pos: [f32; 3],
    yaw_rad: f32,
) -> Transform3D {
    let clean_yaw = normalize_yaw(yaw_rad);
    let rel = Vec3::new(
        sanitize_finite(item.rel_pos[0], 0.0),
        sanitize_finite(item.rel_pos[1], 0.0),
        sanitize_finite(item.rel_pos[2], 0.0),
    );
    let rotated = Quat::from_rotation_y(clean_yaw) * rel;
    Transform3D {
        pos: [
            clean_zero(sanitize_finite(anchor_pos[0], 0.0) + rotated.x),
            clean_zero(sanitize_finite(anchor_pos[1], 0.0) + rotated.y),
            clean_zero(sanitize_finite(anchor_pos[2], 0.0) + rotated.z),
        ],
        rotation_rad: normalize_yaw(item.rel_rotation_rad + clean_yaw),
    }
    .sanitized()
}

#[derive(Clone, Debug)]
struct CachedDesignSummary {
    file_len: u64,
    mtime_nanos: u128,
    has_catalog: bool,
    summary: DesignSummary,
}

#[derive(Clone, Debug)]
pub struct DesignRepository {
    root: PathBuf,
    summary_cache:
        std::sync::Arc<std::sync::Mutex<std::collections::HashMap<PathBuf, CachedDesignSummary>>>,
}

impl DesignRepository {
    pub fn open(presets_root: &Path) -> Self {
        Self {
            root: presets_root.join(DESIGNS_DIR_NAME),
            summary_cache: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn allocate_unique_id(&self, base_name: &str) -> PresetId {
        let base = PresetId::from_name_slug(base_name, None);
        if !self.design_path(&base).exists() {
            return base;
        }
        for i in 2..10_000u32 {
            let sfx = i.to_string();
            let cand = PresetId::from_name_slug(base_name, Some(&sfx));
            if !self.design_path(&cand).exists() {
                return cand;
            }
        }
        PresetId::from_name_slug("design", Some("overflow"))
    }

    pub fn list(&self, scope: Option<ZoneScope>) -> Vec<DesignSummary> {
        self.list_with_catalog(scope, None)
    }

    pub fn list_with_catalog(
        &self,
        scope: Option<ZoneScope>,
        catalog: Option<&HousingCatalog>,
    ) -> Vec<DesignSummary> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut native_paths = Vec::new();
        let mut other_paths = Vec::new();
        for ent in entries.flatten() {
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(DESIGN_EXT) || name.contains(".tmp.") {
                continue;
            }
            let is_native_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| PresetId::new(stem).is_ok());
            if is_native_name {
                native_paths.push(path);
            } else {
                other_paths.push(path);
            }
        }
        let has_catalog = catalog.is_some();
        let mut live_paths = HashSet::new();
        let mut seen_ids = HashSet::new();
        let mut out = Vec::new();
        for path in native_paths.into_iter().chain(other_paths) {
            live_paths.insert(path.clone());
            let stamp = file_len_mtime_nanos(&path);
            let cached = stamp.and_then(|(len, mtime_nanos)| {
                let guard = self.summary_cache.lock().ok()?;
                let entry = guard.get(&path)?;
                (entry.file_len == len
                    && entry.mtime_nanos == mtime_nanos
                    && entry.has_catalog == has_catalog)
                    .then(|| entry.summary.clone())
            });
            let summary = if let Some(hit) = cached {
                hit
            } else {
                let Ok(design) = read_and_validate_design(&path, catalog) else {
                    continue;
                };
                let summary = design.summary();
                if let Some((file_len, mtime_nanos)) = stamp
                    && let Ok(mut guard) = self.summary_cache.lock()
                {
                    guard.insert(
                        path.clone(),
                        CachedDesignSummary {
                            file_len,
                            mtime_nanos,
                            has_catalog,
                            summary: summary.clone(),
                        },
                    );
                }
                summary
            };
            if !seen_ids.insert(summary.id.clone()) {
                continue;
            }
            if scope.is_none_or(|s| summary.scope == s) {
                out.push(summary);
            }
        }
        if let Ok(mut guard) = self.summary_cache.lock() {
            guard.retain(|p, _| live_paths.contains(p));
        }
        out.sort_by(|a, b| {
            b.updated_at_unix
                .cmp(&a.updated_at_unix)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    fn resolve_design_path(&self, id: &PresetId) -> Result<PathBuf> {
        PresetId::new(id.as_str())?;
        let native = self.design_path(id);
        if native.exists() {
            return Ok(native);
        }
        if let Ok(entries) = fs::read_dir(&self.root) {
            for ent in entries.flatten() {
                let path = ent.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !name.ends_with(DESIGN_EXT) || name.contains(".tmp.") {
                    continue;
                }
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if deterministic_rmp_design_id(stem) == *id
                    && let Ok(raw) = fs::read(&path)
                    && let Ok(text) = decode_json_text_bytes(&raw)
                    && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text)
                    && is_rmp_custom_design_root(&map)
                {
                    return Ok(path);
                }
            }
        }
        Ok(native)
    }

    pub fn load(&self, id: &PresetId) -> Result<CustomDesign> {
        self.load_with_catalog(id, None)
    }

    pub fn load_with_catalog(
        &self,
        id: &PresetId,
        catalog: Option<&HousingCatalog>,
    ) -> Result<CustomDesign> {
        let path = self.resolve_design_path(id)?;
        read_and_validate_design(&path, catalog)
    }

    pub fn save(&self, design: &CustomDesign) -> Result<PathBuf> {
        validate_design_header(design.schema_version, &design.id, design.items.len())?;
        let target = self.design_path(&design.id);
        let bytes = serde_json::to_vec_pretty(design)?;
        write_atomic(&target, &bytes)?;
        if let Ok(mut guard) = self.summary_cache.lock() {
            guard.remove(&target);
        }
        Ok(target)
    }

    pub fn rename(&self, id: &PresetId, new_name: &str, now_unix: u64) -> Result<CustomDesign> {
        self.rename_with_catalog(id, new_name, None, now_unix)
    }

    pub fn rename_with_catalog(
        &self,
        id: &PresetId,
        new_name: &str,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<CustomDesign> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            bail!("Custom design name cannot be empty");
        }
        let source_path = self.resolve_design_path(id)?;
        let mut design = read_and_validate_design(&source_path, catalog)?;
        design.name = trimmed.to_owned();
        design.updated_at_unix = now_unix;
        let saved_path = self.save(&design)?;
        if source_path != saved_path {
            let _ = fs::remove_file(&source_path);
        }
        Ok(design)
    }

    pub fn overwrite_items(
        &self,
        id: &PresetId,
        scope: ZoneScope,
        objects: &[PlacedObject],
        now_ms: u64,
    ) -> Result<CustomDesign> {
        self.overwrite_items_with_catalog(id, scope, objects, None, now_ms)
    }

    pub fn overwrite_items_with_catalog(
        &self,
        id: &PresetId,
        scope: ZoneScope,
        objects: &[PlacedObject],
        catalog: Option<&HousingCatalog>,
        now_ms: u64,
    ) -> Result<CustomDesign> {
        let source_path = self.resolve_design_path(id)?;
        let existing = read_and_validate_design(&source_path, catalog)?;
        existing.require_scope(scope)?;
        let mut updated =
            build_design_from_objects(existing.id, existing.name, existing.scope, objects, now_ms)?;
        updated.created_at_unix = existing.created_at_unix;
        self.copy_to_trash(&source_path)?;
        let saved_path = self.save(&updated)?;
        if source_path != saved_path {
            let _ = fs::remove_file(&source_path);
        }
        Ok(updated)
    }

    /// Soft-deletes a design by moving its file into the designs trash
    /// folder, so an accidental delete can still be recovered from disk.
    /// Returns the path the design was moved to.
    pub fn delete(&self, id: &PresetId) -> Result<PathBuf> {
        let path = self.resolve_design_path(id)?;
        let target = self.trash_target(&path)?;
        fs::rename(&path, &target).with_context(|| {
            format!(
                "Moving custom design '{}' at {} to {}",
                id.as_str(),
                path.display(),
                target.display()
            )
        })?;
        if let Ok(mut guard) = self.summary_cache.lock() {
            guard.remove(&path);
        }
        Ok(target)
    }

    pub fn trash_dir(&self) -> PathBuf {
        self.root.join(DESIGN_TRASH_DIR_NAME)
    }

    fn copy_to_trash(&self, path: &Path) -> Result<PathBuf> {
        let target = self.trash_target(path)?;
        fs::copy(path, &target).with_context(|| {
            format!(
                "Backing up custom design {} to {}",
                path.display(),
                target.display()
            )
        })?;
        Ok(target)
    }

    /// Free file name in the trash folder for `src`; repeated deletes of the
    /// same design get a numeric prefix so earlier copies are never replaced.
    fn trash_target(&self, src: &Path) -> Result<PathBuf> {
        let dir = self.trash_dir();
        fs::create_dir_all(&dir)
            .with_context(|| format!("Creating design trash folder {}", dir.display()))?;
        let name = src
            .file_name()
            .and_then(|s| s.to_str())
            .with_context(|| format!("Design path {} has no file name", src.display()))?;
        let first = dir.join(name);
        if !first.exists() {
            return Ok(first);
        }
        for n in 2..10_000u32 {
            let cand = dir.join(format!("{n}~{name}"));
            if !cand.exists() {
                return Ok(cand);
            }
        }
        bail!("Design trash folder {} is full", dir.display())
    }

    pub fn import_design_file(
        &self,
        src_path: &Path,
        catalog: &HousingCatalog,
        now_ms: u64,
    ) -> Result<CustomDesign> {
        let raw = read_preset_json_file(src_path)?;
        let root: Value = serde_json::from_str(&raw)
            .with_context(|| format!("Parsing custom design JSON {}", src_path.display()))?;
        let obj = root.as_object().with_context(|| {
            format!(
                "Custom design root must be an object: {}",
                src_path.display()
            )
        })?;
        let fallback_stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design");

        let design = if is_rmp_custom_design_root(obj) {
            let name = peek_rmp_custom_design_name(&root, fallback_stem);
            let id = self.allocate_unique_id(&name);
            decode_rmp_custom_design_value(&root, id, fallback_stem, now_ms, catalog)?
        } else if obj.contains_key("schema_version") && obj.contains_key("items") {
            let mut parsed: CustomDesign = serde_json::from_value(root)
                .with_context(|| format!("Parsing custom design {}", src_path.display()))?;
            parsed.id = self.allocate_unique_id(&parsed.name);
            parsed.updated_at_unix = now_ms / 1000;
            parsed.validate_and_sanitize()?;
            parsed
        } else {
            bail!(
                "Unsupported custom design schema in {} (expected ReMakePlace Custom JSON or Mirage Prism Design JSON)",
                src_path.display()
            );
        };
        self.save(&design)?;
        Ok(design)
    }

    fn design_path(&self, id: &PresetId) -> PathBuf {
        self.root.join(format!("{}{DESIGN_EXT}", id.as_str()))
    }
}

fn validate_design_header(schema_version: u32, id: &PresetId, item_count: usize) -> Result<()> {
    if schema_version == 0 || schema_version > CUSTOM_DESIGN_SCHEMA_VERSION {
        bail!(
            "Unsupported custom design schema_version {schema_version} (max supported: {CUSTOM_DESIGN_SCHEMA_VERSION})"
        );
    }
    PresetId::new(id.as_str())?;
    if item_count == 0 {
        bail!("Custom design '{}' cannot be empty", id.as_str());
    }
    Ok(())
}

pub(crate) fn deterministic_rmp_design_id(file_stem: &str) -> PresetId {
    if let Ok(exact) = PresetId::new(file_stem) {
        return exact;
    }
    let digest = Sha256::digest(file_stem.as_bytes());
    let mut hash8 = String::with_capacity(8);
    for b in &digest[..4] {
        hash8.push_str(&format!("{b:02x}"));
    }
    PresetId::from_name_slug(file_stem, Some(&hash8))
}

fn file_mtime_unix(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn file_len_mtime_nanos(path: &Path) -> Option<(u64, u128)> {
    let meta = fs::metadata(path).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((meta.len(), mtime_nanos))
}

fn read_and_validate_design(path: &Path, catalog: Option<&HousingCatalog>) -> Result<CustomDesign> {
    let raw =
        fs::read(path).with_context(|| format!("Reading custom design {}", path.display()))?;
    let text = decode_json_text_bytes(&raw)
        .with_context(|| format!("Decoding custom design {}", path.display()))?;
    let root: Value = serde_json::from_str(&text)
        .with_context(|| format!("Parsing custom design {}", path.display()))?;
    if root.as_object().is_some_and(is_rmp_custom_design_root) {
        let Some(cat) = catalog else {
            bail!("Housing catalog is required to load ReMakePlace custom design");
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design");
        let id = deterministic_rmp_design_id(stem);
        let now_ms = file_mtime_unix(path).saturating_mul(1000);
        return decode_rmp_custom_design_value(&root, id, stem, now_ms, cat);
    }
    let mut design: CustomDesign = serde_json::from_value(root)
        .with_context(|| format!("Parsing custom design {}", path.display()))?;
    design.validate_and_sanitize()?;
    anyhow::ensure!(
        path.file_stem().and_then(|s| s.to_str()) == Some(design.id.as_str()),
        "Design ID '{}' differs from filename {}",
        design.id.as_str(),
        path.display()
    );
    Ok(design)
}

fn clean_zero(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = DESIGN_ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    let tmp = target.with_file_name(format!("{file_name}.tmp.{pid}.{seq}"));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
    }
    let mut last_err = None;
    for attempt in 0..3 {
        match fs::rename(&tmp, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(anyhow!(
        "Atomic write rename failed for {}: {}",
        target.display(),
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}
