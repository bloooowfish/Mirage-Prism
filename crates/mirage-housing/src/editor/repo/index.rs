use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::io::{file_len_mtime, rel_string, write_atomic};
use super::{
    AUTOSAVE_DIR, INDEX_FILE, INDEX_STALE, INDEX_VERSION, PRESET_EXT, PresetQuery,
    PresetRepository, PresetSort, PresetSummary, RECOVERY_EXT, TRASH_DIR,
};
use crate::editor::document::PresetId;
use crate::editor::makeplace::PresetInput;
use crate::housing_scene::ids::HouseSize;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct PresetIndexFile {
    version: u32,
    entries: Vec<PresetSummary>,
}

impl PresetRepository {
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
        self.revision = self.revision.wrapping_add(1);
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
            .filter(|e| {
                query
                    .size
                    .is_none_or(|s| e.size.canonical_ui() == s.canonical_ui())
            })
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

    pub(super) fn write_index(&self) -> Result<()> {
        write_index_entries(&self.root, self.entries.values().cloned().collect())
    }
}

pub(super) fn write_index_entries(root: &Path, mut entries: Vec<PresetSummary>) -> Result<()> {
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    let idx = PresetIndexFile {
        version: INDEX_VERSION,
        entries,
    };
    let bytes = serde_json::to_vec_pretty(&idx)?;
    write_atomic(&root.join(INDEX_FILE), &bytes)
}

pub(super) fn ensure_repo_dirs(root: &Path) -> Result<()> {
    fs::create_dir_all(root)?;
    fs::create_dir_all(root.join(AUTOSAVE_DIR))?;
    let trash_root = root.join(TRASH_DIR);
    for size in HouseSize::ALL {
        fs::create_dir_all(root.join(size.dir_name()))?;
        fs::create_dir_all(trash_root.join(size.dir_name()))?;
    }
    Ok(())
}

pub(super) fn clean_orphan_temps(root: &Path) {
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

pub(super) fn is_preset_filename(name: &str, at_profile_root: bool) -> bool {
    let is_metadata = at_profile_root
        && [INDEX_FILE, "settings.json", "ui_settings.json"]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved));
    name.ends_with(PRESET_EXT)
        && !is_metadata
        && !name.ends_with(RECOVERY_EXT)
        && !name.contains(".tmp.")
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
