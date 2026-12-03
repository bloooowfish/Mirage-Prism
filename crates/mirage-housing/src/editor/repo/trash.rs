use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::index::is_preset_filename;
use super::io::{file_len_mtime, read_and_validate_preset_with_catalog};
use super::{LEGACY_PRESET_EXT, PRESET_EXT, PresetRepository, TRASH_DIR, TrashEntry};
use crate::catalog::HousingCatalog;
use crate::editor::document::{PresetDocument, PresetId};
use crate::editor::makeplace::PresetInput;
use crate::housing_scene::ids::HouseSize;

impl PresetRepository {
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
        self.revision = self.revision.wrapping_add(1);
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
