use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, anyhow};

use super::index::write_index_entries;
use super::{
    ATOMIC_SEQ, INDEX_FILE, INDEX_STALE, LEGACY_PRESET_EXT, PRESET_EXT, PresetMetadataPatch,
    PresetRepository, PresetSummary,
};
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
use crate::housing_scene::ids::{HouseSize, HousingDistrict};

impl PresetRepository {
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
        let mut proposed = doc.clone();
        let target = self.save_body_owned(&mut proposed, &doc.meta.id, catalog, now_unix)?;
        *doc = proposed;
        self.finish_save(&target);
        Ok(target)
    }

    pub fn save_owned_with_catalog(
        &mut self,
        mut doc: PresetDocument,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<(PresetDocument, PathBuf)> {
        let prev_id = doc.meta.id.clone();
        let target = self.save_body_owned(&mut doc, &prev_id, catalog, now_unix)?;
        self.finish_save(&target);
        Ok((doc, target))
    }

    pub fn prepare_manual_save(
        &self,
        mut proposed: PresetDocument,
        catalog: Option<Arc<HousingCatalog>>,
        now_unix: u64,
    ) -> Result<PreparedManualSave> {
        proposed.validate_and_sanitize()?;
        if proposed.meta.created_at_unix == 0 {
            proposed.meta.created_at_unix = now_unix;
        }
        proposed.meta.updated_at_unix = now_unix;
        let preset_id = proposed.meta.id.clone();
        let target = self.preset_path_for(&preset_id, proposed.shell.size);
        let old_path = self
            .entries
            .get(&preset_id)
            .map(|s| self.root.join(&s.relative_path));
        let legacy_same_size = self.legacy_preset_path_for(&preset_id, proposed.shell.size);
        let autosave_path = self.autosave_path(&preset_id);
        let index_entries = self.entries.values().cloned().collect();
        Ok(PreparedManualSave {
            preset_id,
            doc: proposed,
            catalog,
            root: self.root.clone(),
            target,
            old_path,
            legacy_same_size,
            autosave_path,
            index_entries,
        })
    }

    pub fn apply_completed_manual_save(
        &mut self,
        completed: CompletedManualSave,
    ) -> PresetMetadata {
        let meta = completed.meta;
        self.entries.insert(completed.preset_id, completed.summary);
        self.revision = self.revision.wrapping_add(1);
        self.index_warning = completed.index_warning;
        meta
    }

    fn finish_save(&mut self, target: &Path) {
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
    }

    fn save_body_owned(
        &mut self,
        proposed: &mut PresetDocument,
        prev_id: &PresetId,
        catalog: Option<&HousingCatalog>,
        now_unix: u64,
    ) -> Result<PathBuf> {
        proposed.validate_and_sanitize()?;
        if proposed.meta.created_at_unix == 0 {
            proposed.meta.created_at_unix = now_unix;
        }
        proposed.meta.updated_at_unix = now_unix;
        let target = self.preset_path_for(&proposed.meta.id, proposed.shell.size);
        let old_path = self
            .entries
            .get(prev_id)
            .map(|s| self.root.join(&s.relative_path));
        let json = encode_preset_json(proposed, catalog)?;
        write_atomic(&target, json.as_bytes())?;
        if let Some(prev) = old_path
            && prev != target
            && prev.exists()
        {
            let _ = fs::remove_file(prev);
        }
        let legacy_same_size = self.legacy_preset_path_for(&proposed.meta.id, proposed.shell.size);
        if legacy_same_size != target && legacy_same_size.exists() {
            let _ = fs::remove_file(legacy_same_size);
        }

        let _ = self.clear_current_autosave(&proposed.meta.id);
        let (len, mtime) = file_len_mtime(&target);
        let rel = rel_string(&self.root, &target);
        self.entries.insert(
            proposed.meta.id.clone(),
            PresetSummary::from_doc(proposed, rel, len, mtime),
        );
        self.revision = self.revision.wrapping_add(1);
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
        let (saved, _) = self.save_owned_with_catalog(clone, catalog, now_unix)?;
        Ok(saved)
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
        let (saved, _) = self.save_owned_with_catalog(doc, catalog, now_unix)?;
        Ok(saved)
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
        let prev_id = doc.meta.id.clone();
        self.save_body_owned(doc, &prev_id, catalog, now_unix)?;
        if let Err(err) = self.write_index() {
            if self.entries.remove(&doc.meta.id).is_some() {
                self.revision = self.revision.wrapping_add(1);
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
}

pub struct PreparedManualSave {
    pub preset_id: PresetId,
    pub doc: PresetDocument,
    pub catalog: Option<Arc<HousingCatalog>>,
    pub root: PathBuf,
    pub target: PathBuf,
    pub old_path: Option<PathBuf>,
    pub legacy_same_size: PathBuf,
    pub autosave_path: PathBuf,
    pub index_entries: Vec<PresetSummary>,
}

pub struct CompletedManualSave {
    pub preset_id: PresetId,
    pub meta: PresetMetadata,
    pub summary: PresetSummary,
    pub index_warning: Option<String>,
}

pub fn execute_prepared_manual_save(mut job: PreparedManualSave) -> Result<CompletedManualSave> {
    let json = encode_preset_json(&job.doc, job.catalog.as_deref())?;
    write_atomic(&job.target, json.as_bytes())?;
    if let Some(prev) = job.old_path.as_ref()
        && prev != &job.target
        && prev.exists()
    {
        let _ = fs::remove_file(prev);
    }
    if job.legacy_same_size != job.target && job.legacy_same_size.exists() {
        let _ = fs::remove_file(&job.legacy_same_size);
    }
    let _ = fs::remove_file(&job.autosave_path);
    let (len, mtime) = file_len_mtime(&job.target);
    let rel = rel_string(&job.root, &job.target);
    let summary = PresetSummary::from_doc(&job.doc, rel, len, mtime);
    job.index_entries.retain(|e| e.id != job.preset_id);
    job.index_entries.push(summary.clone());
    let index_warning = match write_index_entries(&job.root, job.index_entries) {
        Ok(()) => {
            tracing::info!(target: "mirage_prism::editor::io", operation = "preset_save", "Preset saved");
            None
        }
        Err(err) => {
            if let Some(parent) = job.target.parent()
                && let Err(mark_err) = fs::write(parent.join(INDEX_STALE), b"")
            {
                tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_index_mark", os_error = mark_err.raw_os_error(), "Could not mark index for repair");
            }
            let message = format!("{}: {err:#}", job.root.join(INDEX_FILE).display());
            tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_index_write", error_kind = crate::logging::error_kind(&err), "Could not update preset index");
            Some(message)
        }
    };
    Ok(CompletedManualSave {
        preset_id: job.preset_id,
        meta: job.doc.meta,
        summary,
        index_warning,
    })
}

pub(crate) fn strip_preset_ext(name: &str) -> &str {
    name.strip_suffix(LEGACY_PRESET_EXT)
        .or_else(|| name.strip_suffix(PRESET_EXT))
        .unwrap_or(name)
}

pub(super) fn read_and_validate_preset_with_catalog(
    path: &Path,
    catalog: Option<&HousingCatalog>,
) -> Result<PresetDocument> {
    PresetInput::read(path)?
        .resolve(catalog)
        .with_context(|| format!("Parsing preset {}", path.display()))
}

pub(super) fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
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

pub(super) fn file_len_mtime(path: &Path) -> (u64, u64) {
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

pub(super) fn rel_string(root: &Path, target: &Path) -> String {
    target
        .strip_prefix(root)
        .unwrap_or(target)
        .to_string_lossy()
        .replace('\\', "/")
}
