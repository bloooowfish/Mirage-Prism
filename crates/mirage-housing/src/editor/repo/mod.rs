use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::editor::document::{PresetDocument, PresetId};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

mod index;
mod io;
mod recovery;
mod trash;

pub(crate) use self::io::strip_preset_ext;
pub use self::io::{CompletedManualSave, PreparedManualSave, execute_prepared_manual_save};
pub use self::recovery::{hold_recovery_in_root, write_autosave_to_root};

pub(super) const INDEX_FILE: &str = "index.json";
pub(super) const INDEX_STALE: &str = ".index-outdated";
pub(super) const AUTOSAVE_DIR: &str = "autosave";
pub(super) const TRASH_DIR: &str = "trash";
pub(super) const PRESET_EXT: &str = ".json";
pub(super) const LEGACY_PRESET_EXT: &str = ".mprism.json";
pub(super) const RECOVERY_EXT: &str = ".recovery.json";
pub(super) const INDEX_VERSION: u32 = 3;
pub(super) static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn resolve_presets_root(
    cli_override: Option<&Path>,
    env_override: Option<&Path>,
    exe_dir: Option<&Path>,
) -> PathBuf {
    if let Some(p) = cli_override {
        return p.to_path_buf();
    }
    if let Some(p) = env_override {
        return p.to_path_buf();
    }
    if let Some(dir) = exe_dir {
        return dir.join("data").join("presets");
    }
    PathBuf::from("data").join("presets")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSummary {
    pub id: PresetId,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub size: HouseSize,
    pub district: HousingDistrict,
    pub active_scope: ZoneScope,
    pub interior_count: usize,
    pub exterior_count: usize,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    pub relative_path: String,
    pub file_len: u64,
    pub mtime_unix: u64,
}

impl PresetSummary {
    pub(super) fn from_doc(doc: &PresetDocument, rel: String, len: u64, mtime: u64) -> Self {
        Self {
            id: doc.meta.id.clone(),
            name: doc.meta.name.clone(),
            description: doc.meta.description.clone(),
            tags: doc.meta.tags.clone(),
            size: doc.shell.size,
            district: doc.shell.district,
            active_scope: doc.shell.active_scope,
            interior_count: doc.interior.furniture.len(),
            exterior_count: doc.exterior.as_ref().map_or(0, |e| e.furniture.len()),
            created_at_unix: doc.meta.created_at_unix,
            updated_at_unix: doc.meta.updated_at_unix,
            relative_path: rel,
            file_len: len,
            mtime_unix: mtime,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresetSort {
    #[default]
    UpdatedDesc,
    NameAsc,
    SizeAsc,
    ObjectCountDesc,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresetQuery {
    pub text: String,
    pub size: Option<HouseSize>,
    pub district: Option<HousingDistrict>,
    pub tag: Option<String>,
    pub scope: Option<ZoneScope>,
    pub sort: PresetSort,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetMetadataPatch {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryEntry {
    pub id: PresetId,
    pub autosaved_at_unix: u64,
    pub document: PresetDocument,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    pub file_name: String,
    pub size: HouseSize,
    pub id: PresetId,
    pub name: String,
    pub deleted_at_unix: u64,
}

#[derive(Debug)]
pub struct PresetRepository {
    pub(super) root: PathBuf,
    pub(super) entries: HashMap<PresetId, PresetSummary>,
    pub(super) autosave_generation: String,
    pub(super) index_warning: Option<String>,
    pub(super) revision: u64,
}

impl PresetRepository {
    pub fn open(root: PathBuf) -> Result<Self> {
        index::ensure_repo_dirs(&root)?;
        index::clean_orphan_temps(&root);
        let mut repo = Self {
            root,
            entries: HashMap::new(),
            autosave_generation: recovery::generation(),
            index_warning: None,
            revision: 1,
        };
        repo.refresh_index()?;
        Ok(repo)
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn preset_path_for(&self, id: &PresetId, size: HouseSize) -> PathBuf {
        self.root
            .join(size.dir_name())
            .join(format!("{}{PRESET_EXT}", id.as_str()))
    }

    pub fn legacy_preset_path_for(&self, id: &PresetId, size: HouseSize) -> PathBuf {
        self.root
            .join(size.dir_name())
            .join(format!("{}{LEGACY_PRESET_EXT}", id.as_str()))
    }

    pub fn take_index_warning(&mut self) -> Option<String> {
        self.index_warning.take()
    }

    pub(super) fn record_index_warning(&mut self, err: anyhow::Error) {
        let message = format!("{}: {err:#}", self.root.join(INDEX_FILE).display());
        tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_index_write", error_kind = crate::logging::error_kind(&err), "Could not update preset index");
        self.index_warning = Some(message);
    }

    pub fn allocate_unique_id(&self, name: &str) -> PresetId {
        let base = PresetId::from_name_slug(name, None);
        if !self.entries.contains_key(&base) && !self.any_file_exists(&base) {
            return base;
        }
        for i in 2..10_000u32 {
            let sfx = i.to_string();
            let cand = PresetId::from_name_slug(name, Some(&sfx));
            if !self.entries.contains_key(&cand) && !self.any_file_exists(&cand) {
                return cand;
            }
        }
        PresetId::from_name_slug("preset", Some("overflow"))
    }

    pub(super) fn any_file_exists(&self, id: &PresetId) -> bool {
        HouseSize::ALL.iter().any(|s| {
            self.preset_path_for(id, *s).exists() || self.legacy_preset_path_for(id, *s).exists()
        })
    }

    pub(super) fn autosave_path(&self, id: &PresetId) -> PathBuf {
        self.root
            .join(AUTOSAVE_DIR)
            .join(format!("{}{RECOVERY_EXT}", id.as_str()))
    }

    pub fn resolve_existing_path(&self, id: &PresetId) -> Result<PathBuf> {
        if let Some(summary) = self.entries.get(id) {
            let path = self.root.join(&summary.relative_path);
            if path.exists() {
                return Ok(path);
            }
        }
        for size in HouseSize::ALL {
            let path = self.preset_path_for(id, size);
            if path.exists() {
                return Ok(path);
            }
            let legacy = self.legacy_preset_path_for(id, size);
            if legacy.exists() {
                return Ok(legacy);
            }
        }
        Err(anyhow!("Preset '{}' not found", id.as_str()))
    }
}

pub fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn initial_estate_or_blank(
    repo: &PresetRepository,
    db_ref: Option<&Path>,
    estate_id: i64,
    now_unix: u64,
) -> Result<PresetDocument> {
    if let Some(db_path) = db_ref {
        if let Some(full) = crate::db::find_estate_full(db_path, estate_id)? {
            let name = if full.estate_name.trim().is_empty() {
                format!("Estate {}", full.estate.land_ident)
            } else {
                full.estate_name.clone()
            };
            let id = repo.allocate_unique_id(&name);
            return Ok(crate::editor::scene_adapter::preset_from_full_estate(
                &full, id, None, now_unix,
            ));
        }
        tracing::warn!(target: "mirage_prism::startup", estate_id, "Estate missing; starting blank preset");
    }
    let id = repo.allocate_unique_id("Untitled Preset");
    Ok(PresetDocument::new_blank(
        id,
        "Untitled Preset".to_owned(),
        HouseSize::Large,
        HousingDistrict::LavenderBeds,
        now_unix,
    ))
}
