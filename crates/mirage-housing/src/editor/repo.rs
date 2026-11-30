use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::catalog::HousingCatalog;
#[cfg(test)]
use crate::db::load_estate_full;
use crate::editor::document::{
    ExteriorSection, PresetDocument, PresetId, PresetMetadata, PresetSource,
};
use crate::editor::interchange::encode_preset_json;
use crate::editor::makeplace::PresetInput;
#[cfg(test)]
use crate::editor::scene_adapter::preset_from_full_estate;
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

mod recovery;

const INDEX_FILE: &str = "index.json";
const INDEX_STALE: &str = ".index-outdated";
const AUTOSAVE_DIR: &str = "autosave";
const TRASH_DIR: &str = "trash";
const PRESET_EXT: &str = ".json";
const LEGACY_PRESET_EXT: &str = ".mprism.json";
const RECOVERY_EXT: &str = ".recovery.json";
const INDEX_VERSION: u32 = 3;
static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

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
        return dir.join("presets");
    }
    PathBuf::from("presets")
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
    fn from_doc(doc: &PresetDocument, rel: String, len: u64, mtime: u64) -> Self {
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct PresetIndexFile {
    version: u32,
    entries: Vec<PresetSummary>,
}

#[derive(Debug)]
pub struct PresetRepository {
    root: PathBuf,
    entries: HashMap<PresetId, PresetSummary>,
    autosave_generation: String,
    index_warning: Option<String>,
}

impl PresetRepository {
    pub fn open(root: PathBuf) -> Result<Self> {
        ensure_repo_dirs(&root)?;
        clean_orphan_temps(&root);
        let mut repo = Self {
            root,
            entries: HashMap::new(),
            autosave_generation: recovery::generation(),
            index_warning: None,
        };
        repo.refresh_index()?;
        Ok(repo)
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

    pub fn refresh_index(&mut self) -> Result<()> {
        let cached = read_cached_index(&self.root.join(INDEX_FILE));
        let mut cached_by_rel: HashMap<String, PresetSummary> = cached
            .into_iter()
            .map(|e| (e.relative_path.clone(), e))
            .collect();

        let disk_files = scan_preset_files(&self.root)?;
        let stale_dirs: Vec<_> = HouseSize::ALL
            .iter()
            .map(|size| self.root.join(size.dir_name()))
            .chain(std::iter::once(self.root.clone()))
            .filter(|dir| dir.join(INDEX_STALE).exists())
            .collect();
        let mut next = HashMap::with_capacity(disk_files.len());
        let mut dirty_index = !stale_dirs.is_empty() || disk_files.len() != cached_by_rel.len();

        for (rel, path, len, mtime) in disk_files {
            if let Some(prev) = cached_by_rel.remove(&rel)
                && prev.file_len == len
                && prev.mtime_unix == mtime
                && !stale_dirs
                    .iter()
                    .any(|dir| path.parent() == Some(dir.as_path()))
            {
                next.insert(prev.id.clone(), prev);
                continue;
            }
            dirty_index = true;
            if let Ok(summary) = read_preset_summary(&path, rel, len, mtime) {
                next.insert(summary.id.clone(), summary);
            }
        }
        self.entries = next;
        if dirty_index {
            match self.write_index() {
                Ok(()) => {
                    for dir in stale_dirs {
                        let _ = fs::remove_file(dir.join(INDEX_STALE));
                    }
                }
                Err(err) => self.record_index_warning(err),
            }
        }
        Ok(())
    }

    pub fn list(&self, query: &PresetQuery) -> Vec<&PresetSummary> {
        let needle = query.text.trim().to_lowercase();
        let tag_needle = query.tag.as_deref().map(str::to_lowercase);
        let mut out: Vec<&PresetSummary> = self
            .entries
            .values()
            .filter(|e| query.size.is_none_or(|s| e.size == s))
            .filter(|e| query.district.is_none_or(|d| e.district == d))
            .filter(|e| query.scope.is_none_or(|sc| e.active_scope == sc))
            .filter(|e| {
                tag_needle
                    .as_ref()
                    .is_none_or(|t| e.tags.iter().any(|x| x.to_lowercase() == *t))
            })
            .filter(|e| {
                needle.is_empty()
                    || e.name.to_lowercase().contains(&needle)
                    || e.description.to_lowercase().contains(&needle)
                    || e.id.as_str().contains(&needle)
                    || e.tags.iter().any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();

        out.sort_by(|a, b| match query.sort {
            PresetSort::UpdatedDesc => b
                .updated_at_unix
                .cmp(&a.updated_at_unix)
                .then_with(|| a.name.cmp(&b.name)),
            PresetSort::NameAsc => a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)),
            PresetSort::SizeAsc => a.size.cmp(&b.size).then_with(|| a.name.cmp(&b.name)),
            PresetSort::ObjectCountDesc => (b.interior_count + b.exterior_count)
                .cmp(&(a.interior_count + a.exterior_count))
                .then_with(|| b.updated_at_unix.cmp(&a.updated_at_unix)),
        });
        out
    }

    pub fn get_summary(&self, id: &PresetId) -> Option<&PresetSummary> {
        self.entries.get(id)
    }

    pub fn load(&self, id: &PresetId) -> Result<PresetDocument> {
        self.load_with_catalog(id, None)
    }

    pub fn load_with_catalog(
        &self,
        id: &PresetId,
        catalog: Option<&HousingCatalog>,
    ) -> Result<PresetDocument> {
        let path = self.resolve_existing_path(id)?;
        read_and_validate_preset_with_catalog(&path, catalog)
    }

    pub fn create_blank(
        &mut self,
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        self.create_blank_with_catalog(name, size, district, None, now_unix)
    }

    pub fn create_blank_with_catalog(
        &mut self,
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let id = self.allocate_unique_id(&name);
        let mut doc = PresetDocument::new_blank(id, name, size, district, now_unix);
        if !size.is_single_room() {
            let mut exterior = ExteriorSection::default();
            if let Some(cat) = catalog {
                exterior.fixtures = cat.default_exterior_for(district, size);
            }
            doc.exterior = Some(exterior);
        }
        self.save_with_catalog(&mut doc, catalog, now_unix)?;
        Ok(doc)
    }

    pub fn save(&mut self, doc: &mut PresetDocument, now_unix: u64) -> Result<PathBuf> {
        self.save_with_catalog(doc, None, now_unix)
    }

    pub fn save_with_catalog(
        &mut self,
        doc: &mut PresetDocument,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PathBuf> {
        let target = self.save_body(doc, catalog, now_unix)?;
        if let Err(err) = self.write_index() {
            // A replaced JSON can have the old length and the same filesystem timestamp.
            if let Some(parent) = target.parent()
                && let Err(mark_err) = fs::write(parent.join(INDEX_STALE), b"")
            {
                tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_index_mark", os_error = mark_err.raw_os_error(), "Could not mark index for repair");
            }
            self.record_index_warning(err);
        } else {
            self.index_warning = None;
        }
        tracing::info!(target: "mirage_prism::editor::io", operation = "preset_save", "Preset saved");
        Ok(target)
    }

    pub fn take_index_warning(&mut self) -> Option<String> {
        self.index_warning.take()
    }

    fn record_index_warning(&mut self, err: anyhow::Error) {
        let message = format!("{}: {err:#}", self.root.join(INDEX_FILE).display());
        tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_index_write", error_kind = crate::logging::error_kind(&err), "Could not update preset index");
        self.index_warning = Some(message);
    }

    fn save_body(
        &mut self,
        doc: &mut PresetDocument,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PathBuf> {
        let mut proposed = doc.clone();
        proposed.validate_and_sanitize()?;
        if proposed.meta.created_at_unix == 0 {
            proposed.meta.created_at_unix = now_unix;
        }
        proposed.meta.updated_at_unix = now_unix;
        let target = self.preset_path_for(&proposed.meta.id, proposed.shell.size);
        let old_path = self
            .entries
            .get(&doc.meta.id)
            .map(|s| self.root.join(&s.relative_path));
        let json = encode_preset_json(&proposed, catalog)?;
        write_atomic(&target, json.as_bytes())?;
        *doc = proposed;
        if let Some(prev) = old_path
            && prev != target
            && prev.exists()
        {
            let _ = fs::remove_file(prev);
        }
        let legacy_same_size = self.legacy_preset_path_for(&doc.meta.id, doc.shell.size);
        if legacy_same_size != target && legacy_same_size.exists() {
            let _ = fs::remove_file(legacy_same_size);
        }

        let _ = self.clear_current_autosave(&doc.meta.id);
        let (len, mtime) = file_len_mtime(&target);
        let rel = rel_string(&self.root, &target);
        self.entries.insert(
            doc.meta.id.clone(),
            PresetSummary::from_doc(doc, rel, len, mtime),
        );
        Ok(target)
    }

    pub fn save_as(
        &mut self,
        doc: &PresetDocument,
        new_name: String,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        self.save_as_with_catalog(doc, new_name, None, now_unix)
    }

    pub fn save_as_with_catalog(
        &mut self,
        doc: &PresetDocument,
        new_name: String,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let mut clone = doc.clone();
        clone.meta.id = self.allocate_unique_id(&new_name);
        clone.meta.name = new_name;
        clone.meta.created_at_unix = now_unix;
        self.save_with_catalog(&mut clone, catalog, now_unix)?;
        Ok(clone)
    }

    pub fn duplicate(
        &mut self,
        id: &PresetId,
        new_name: Option<String>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        self.duplicate_with_catalog(id, new_name, None, now_unix)
    }

    pub fn duplicate_with_catalog(
        &mut self,
        id: &PresetId,
        new_name: Option<String>,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let mut doc = self.load_with_catalog(id, catalog)?;
        let name = new_name.unwrap_or_else(|| format!("{} (Copy)", doc.meta.name));
        doc.meta.id = self.allocate_unique_id(&name);
        doc.meta.name = name;
        doc.meta.created_at_unix = now_unix;
        self.save_with_catalog(&mut doc, catalog, now_unix)?;
        Ok(doc)
    }

    pub fn update_metadata(
        &mut self,
        id: &PresetId,
        patch: PresetMetadataPatch,
        now_unix: u64,
    ) -> Result<PresetMetadata> {
        self.update_metadata_with_catalog(id, patch, None, now_unix)
    }

    pub fn update_metadata_with_catalog(
        &mut self,
        id: &PresetId,
        patch: PresetMetadataPatch,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetMetadata> {
        let mut doc = self.load_with_catalog(id, catalog)?;
        doc.meta.name = patch.name;
        doc.meta.description = patch.description;
        doc.meta.tags = patch.tags;
        self.save_with_catalog(&mut doc, catalog, now_unix)?;
        Ok(doc.meta)
    }

    pub fn soft_delete(&mut self, id: &PresetId, now_unix: u64) -> Result<TrashEntry> {
        let src = self.resolve_existing_path(id)?;
        let (meta, shell, _, _) = PresetInput::read(&src)?.metadata()?;
        let trash_sub = self.root.join(TRASH_DIR).join(shell.size.dir_name());
        fs::create_dir_all(&trash_sub)?;
        let mut seq = 0u32;
        let dst = loop {
            let file_name = if seq == 0 {
                format!("{}.{now_unix}{PRESET_EXT}", id.as_str())
            } else {
                format!("{}.{now_unix}.{seq}{PRESET_EXT}", id.as_str())
            };
            let cand = trash_sub.join(file_name);
            if !cand.exists() {
                break cand;
            }
            seq += 1;
        };
        fs::rename(&src, &dst)
            .with_context(|| format!("Moving preset {} to trash", src.display()))?;
        if let Err(err) = self.clear_all_recoveries(id) {
            tracing::warn!(target: "mirage_prism::editor::io", operation = "recovery_cleanup", error_kind = crate::logging::error_kind(&err), "Recovery cleanup failed");
        }
        self.entries.remove(id);
        self.write_index()?;
        Ok(TrashEntry {
            file_name: dst
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_owned(),
            size: shell.size,
            id: meta.id,
            name: meta.name,
            deleted_at_unix: now_unix,
        })
    }

    pub fn list_trash(&self) -> Result<Vec<TrashEntry>> {
        let mut out = Vec::new();
        let trash_root = self.root.join(TRASH_DIR);
        for size in HouseSize::ALL {
            let dir = trash_root.join(size.dir_name());
            let Ok(read) = fs::read_dir(&dir) else {
                continue;
            };
            for ent in read.flatten() {
                let path = ent.path();
                let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !is_preset_filename(fname, false) {
                    continue;
                }
                if let Ok((meta, _, _, _)) = PresetInput::read(&path).and_then(|p| p.metadata()) {
                    let (_, mtime) = file_len_mtime(&path);
                    let deleted_at_unix = parse_trash_timestamp(fname).unwrap_or(mtime);
                    out.push(TrashEntry {
                        file_name: fname.to_owned(),
                        size,
                        id: meta.id,
                        name: meta.name,
                        deleted_at_unix,
                    });
                }
            }
        }
        out.sort_by(|a, b| b.deleted_at_unix.cmp(&a.deleted_at_unix));
        Ok(out)
    }

    pub fn restore_from_trash(
        &mut self,
        size: HouseSize,
        file_name: &str,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        self.restore_from_trash_with_catalog(size, file_name, None, now_unix)
    }

    pub fn restore_from_trash_with_catalog(
        &mut self,
        size: HouseSize,
        file_name: &str,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let src = safe_trash_path(&self.root, size, file_name)?;
        let mut doc = read_and_validate_preset_with_catalog(&src, catalog)?;
        if self.entries.contains_key(&doc.meta.id) {
            doc.meta.id = self.allocate_unique_id(&doc.meta.name);
        }
        self.save_with_catalog(&mut doc, catalog, now_unix)?;
        let _ = fs::remove_file(src);
        Ok(doc)
    }

    pub fn purge_trash(&self, size: HouseSize, file_name: &str) -> Result<()> {
        let path = safe_trash_path(&self.root, size, file_name)?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn empty_trash(&self) -> Result<usize> {
        let mut removed = 0usize;
        for entry in self.list_trash()? {
            self.purge_trash(entry.size, &entry.file_name)?;
            removed += 1;
        }
        Ok(removed)
    }

    #[cfg(test)]
    pub fn import_world_db(
        &mut self,
        db_path: &Path,
        land_ident: i64,
        name_override: Option<String>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        self.import_world_db_with_catalog(db_path, land_ident, name_override, None, now_unix)
    }

    #[cfg(test)]
    pub fn import_world_db_with_catalog(
        &mut self,
        db_path: &Path,
        land_ident: i64,
        name_override: Option<String>,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let data = load_estate_full(db_path, land_ident)?;
        let temp_id = PresetId::new("import").expect("valid id");
        let mut doc = preset_from_full_estate(&data, temp_id, name_override, now_unix);
        doc.meta.id = self.allocate_unique_id(&doc.meta.name);
        self.save_with_catalog(&mut doc, catalog, now_unix)?;
        Ok(doc)
    }

    pub fn import_json_file(&mut self, src_path: &Path, now_unix: u64) -> Result<PresetDocument> {
        self.import_json_file_with_catalog(src_path, None, now_unix)
    }

    pub fn import_json_file_with_catalog(
        &mut self,
        src_path: &Path,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PresetDocument> {
        let mut doc = PresetInput::read(src_path)?.resolve(catalog)?;
        self.commit_import(&mut doc, catalog, now_unix)?;
        Ok(doc)
    }

    /// Called only after every row has resolved and (for an interactive import) the scene has built.
    pub fn commit_import(
        &mut self,
        doc: &mut PresetDocument,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<()> {
        if self.entries.contains_key(&doc.meta.id) || self.any_file_exists(&doc.meta.id) {
            doc.meta.id = self.allocate_unique_id(&doc.meta.name);
        }
        doc.meta.source = Some(PresetSource::ImportedFile);
        let target = self.preset_path_for(&doc.meta.id, doc.shell.size);
        self.save_body(doc, catalog, now_unix)?;
        if let Err(err) = self.write_index() {
            if self.entries.remove(&doc.meta.id).is_some() {
                fs::remove_file(&target).with_context(|| {
                    format!("Rolling back import {} after {err:#}", target.display())
                })?;
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn export_json_file(&self, doc: &PresetDocument, dst_path: &Path) -> Result<()> {
        self.export_json_file_with_catalog(doc, None, dst_path)
    }

    pub fn export_json_file_with_catalog(
        &self,
        doc: &PresetDocument,
        catalog: Option<&HousingCatalog>,
        dst_path: &Path,
    ) -> Result<()> {
        let json = encode_preset_json(doc, catalog)?;
        write_atomic(dst_path, json.as_bytes())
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

    fn any_file_exists(&self, id: &PresetId) -> bool {
        HouseSize::ALL.iter().any(|s| {
            self.preset_path_for(id, *s).exists() || self.legacy_preset_path_for(id, *s).exists()
        })
    }

    fn autosave_path(&self, id: &PresetId) -> PathBuf {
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

    fn write_index(&self) -> Result<()> {
        let mut entries: Vec<PresetSummary> = self.entries.values().cloned().collect();
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        let idx = PresetIndexFile {
            version: INDEX_VERSION,
            entries,
        };
        let bytes = serde_json::to_vec_pretty(&idx)?;
        write_atomic(&self.root.join(INDEX_FILE), &bytes)
    }
}

fn ensure_repo_dirs(root: &Path) -> Result<()> {
    fs::create_dir_all(root)?;
    fs::create_dir_all(root.join(AUTOSAVE_DIR))?;
    let trash_root = root.join(TRASH_DIR);
    for size in HouseSize::ALL {
        fs::create_dir_all(root.join(size.dir_name()))?;
        fs::create_dir_all(trash_root.join(size.dir_name()))?;
    }
    Ok(())
}

fn clean_orphan_temps(root: &Path) {
    let mut dirs = vec![root.to_path_buf(), root.join(AUTOSAVE_DIR)];
    for size in HouseSize::ALL {
        dirs.push(root.join(size.dir_name()));
        dirs.push(root.join(TRASH_DIR).join(size.dir_name()));
    }
    for dir in dirs {
        let Ok(read) = fs::read_dir(dir) else {
            continue;
        };
        for ent in read.flatten() {
            let name = ent.file_name();
            if name.to_str().is_some_and(|s| s.contains(".tmp.")) {
                let _ = fs::remove_file(ent.path());
            }
        }
    }
}

fn read_cached_index(path: &Path) -> Vec<PresetSummary> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(idx) = serde_json::from_slice::<PresetIndexFile>(&bytes) else {
        return Vec::new();
    };
    if idx.version != INDEX_VERSION {
        return Vec::new();
    }
    idx.entries
}

fn is_preset_filename(name: &str, at_profile_root: bool) -> bool {
    let is_metadata = at_profile_root
        && [INDEX_FILE, "settings.json", "ui_settings.json"]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved));
    name.ends_with(PRESET_EXT)
        && !is_metadata
        && !name.ends_with(RECOVERY_EXT)
        && !name.contains(".tmp.")
}

pub(crate) fn strip_preset_ext(name: &str) -> &str {
    name.strip_suffix(LEGACY_PRESET_EXT)
        .or_else(|| name.strip_suffix(PRESET_EXT))
        .unwrap_or(name)
}

fn scan_preset_files(root: &Path) -> Result<Vec<(String, PathBuf, u64, u64)>> {
    let mut dirs = vec![root.to_path_buf()];
    for size in HouseSize::ALL {
        dirs.push(root.join(size.dir_name()));
    }
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in read.flatten() {
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_preset_filename(name, dir == root) {
                continue;
            }
            let (len, mtime) = file_len_mtime(&path);
            out.push((rel_string(root, &path), path, len, mtime));
        }
    }
    Ok(out)
}

fn read_preset_summary(path: &Path, rel: String, len: u64, mtime: u64) -> Result<PresetSummary> {
    let input = PresetInput::read(path)?;
    if !input.requires_catalog() {
        return Ok(PresetSummary::from_doc(
            &input.resolve(None)?,
            rel,
            len,
            mtime,
        ));
    }
    let (meta, shell, interior_count, exterior_count) = input.metadata()?;
    Ok(PresetSummary {
        id: meta.id,
        name: meta.name,
        description: meta.description,
        tags: meta.tags,
        size: shell.size,
        district: shell.district,
        active_scope: shell.active_scope,
        interior_count,
        exterior_count,
        created_at_unix: meta.created_at_unix,
        updated_at_unix: meta.updated_at_unix,
        relative_path: rel,
        file_len: len,
        mtime_unix: mtime,
    })
}

fn read_and_validate_preset_with_catalog(
    path: &Path,
    catalog: Option<&HousingCatalog>,
) -> Result<PresetDocument> {
    PresetInput::read(path)?
        .resolve(catalog)
        .with_context(|| format!("Parsing preset {}", path.display()))
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("preset");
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

fn file_len_mtime(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (meta.len(), mtime)
}

fn rel_string(root: &Path, target: &Path) -> String {
    target
        .strip_prefix(root)
        .unwrap_or(target)
        .to_string_lossy()
        .replace('\\', "/")
}

fn parse_trash_timestamp(file_name: &str) -> Option<u64> {
    let stem = file_name
        .strip_suffix(LEGACY_PRESET_EXT)
        .or_else(|| file_name.strip_suffix(PRESET_EXT))?;
    let parts: Vec<&str> = stem.rsplit('.').collect();
    for p in parts.iter().take(2) {
        if let Ok(ts) = p.parse::<u64>()
            && ts > 1_000_000_000
        {
            return Some(ts);
        }
    }
    None
}

fn safe_trash_path(root: &Path, size: HouseSize, file_name: &str) -> Result<PathBuf> {
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        bail!("Invalid trash filename '{file_name}'");
    }
    Ok(root.join(TRASH_DIR).join(size.dir_name()).join(file_name))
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
        crate::housing_scene::ids::HouseSize::Large,
        crate::housing_scene::ids::HousingDistrict::LavenderBeds,
        now_unix,
    ))
}
