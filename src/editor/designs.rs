use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::db::FurnitureObjectData;
use crate::editor::document::{
    PlacedObject, PresetId, Transform3D, normalize_yaw, sanitize_finite,
};
use crate::scene::ids::ZoneScope;

pub const CUSTOM_DESIGN_SCHEMA_VERSION: u32 = 1;
pub const DESIGNS_DIR_NAME: &str = "designs";

const DESIGN_EXT: &str = ".json";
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
pub struct DesignRepository {
    root: PathBuf,
}

impl DesignRepository {
    pub fn open(presets_root: &Path) -> Self {
        Self {
            root: presets_root.join(DESIGNS_DIR_NAME),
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
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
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
            let Ok(design) = read_and_validate_design(&path) else {
                continue;
            };
            if scope.is_none_or(|s| design.scope == s) {
                out.push(design.summary());
            }
        }
        out.sort_by(|a, b| {
            b.updated_at_unix
                .cmp(&a.updated_at_unix)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    pub fn load(&self, id: &PresetId) -> Result<CustomDesign> {
        PresetId::new(id.as_str())?;
        let path = self.design_path(id);
        read_and_validate_design(&path)
    }

    pub fn save(&self, design: &CustomDesign) -> Result<PathBuf> {
        validate_design_header(design.schema_version, &design.id, design.items.len())?;
        let target = self.design_path(&design.id);
        let bytes = serde_json::to_vec_pretty(design)?;
        write_atomic(&target, &bytes)?;
        Ok(target)
    }

    pub fn rename(&self, id: &PresetId, new_name: &str, now_unix: u64) -> Result<CustomDesign> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            bail!("Custom design name cannot be empty");
        }
        let mut design = self.load(id)?;
        design.name = trimmed.to_owned();
        design.updated_at_unix = now_unix;
        self.save(&design)?;
        Ok(design)
    }

    pub fn overwrite_items(
        &self,
        id: &PresetId,
        scope: ZoneScope,
        objects: &[PlacedObject],
        now_ms: u64,
    ) -> Result<CustomDesign> {
        let existing = self.load(id)?;
        existing.require_scope(scope)?;
        let mut updated =
            build_design_from_objects(existing.id, existing.name, existing.scope, objects, now_ms)?;
        updated.created_at_unix = existing.created_at_unix;
        self.save(&updated)?;
        Ok(updated)
    }

    pub fn delete(&self, id: &PresetId) -> Result<()> {
        PresetId::new(id.as_str())?;
        let path = self.design_path(id);
        fs::remove_file(&path).with_context(|| {
            format!(
                "Deleting custom design '{}' at {}",
                id.as_str(),
                path.display()
            )
        })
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

fn read_and_validate_design(path: &Path) -> Result<CustomDesign> {
    let raw =
        fs::read(path).with_context(|| format!("Reading custom design {}", path.display()))?;
    let mut design: CustomDesign = serde_json::from_slice(&raw)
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
        f.sync_all()?;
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
