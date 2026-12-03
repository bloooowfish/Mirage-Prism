use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::io::write_atomic;
use super::{ATOMIC_SEQ, AUTOSAVE_DIR, PresetRepository, RECOVERY_EXT, RecoveryEntry};
use crate::editor::document::{PresetDocument, PresetId};

#[derive(Serialize, Deserialize)]
struct RecoverySnapshot {
    #[serde(default)]
    generation: String,
    autosaved_at_unix: u64,
    document: PresetDocument,
}

#[derive(Serialize)]
struct RecoverySnapshotRef<'a> {
    generation: &'a str,
    autosaved_at_unix: u64,
    document: &'a PresetDocument,
}

pub(super) fn generation() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:032}-{}-{seq:016}", std::process::id())
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Removing {}", path.display())),
    }
}

fn read_snapshot(path: &Path, id: &PresetId) -> Result<Option<RecoverySnapshot>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("Reading {}", path.display())),
    };
    let mut snap: RecoverySnapshot =
        serde_json::from_slice(&bytes).with_context(|| format!("Decoding {}", path.display()))?;
    snap.document.validate_and_sanitize()?;
    anyhow::ensure!(
        snap.document.meta.id == *id,
        "Recovery document ID mismatch in {}",
        path.display()
    );
    Ok(Some(snap))
}

impl RecoverySnapshot {
    fn into_entry(self) -> RecoveryEntry {
        RecoveryEntry {
            id: self.document.meta.id.clone(),
            autosaved_at_unix: self.autosaved_at_unix,
            document: self.document,
        }
    }
}

fn autosave_path_in_root(root: &Path, id: &PresetId) -> PathBuf {
    root.join(AUTOSAVE_DIR)
        .join(format!("{}{RECOVERY_EXT}", id.as_str()))
}

fn held_dir_in_root(root: &Path, id: &PresetId) -> Result<PathBuf> {
    PresetId::new(id.as_str())?;
    Ok(root.join(AUTOSAVE_DIR).join("pending").join(id.as_str()))
}

fn held_paths_in_root(root: &Path, id: &PresetId) -> Result<Vec<PathBuf>> {
    let dir = held_dir_in_root(root, id)?;
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && entry.file_name().to_string_lossy().ends_with(RECOVERY_EXT)
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn current_snapshot_in_root(
    root: &Path,
    id: &PresetId,
    saved_at: u64,
) -> Result<Option<RecoverySnapshot>> {
    Ok(read_snapshot(&autosave_path_in_root(root, id), id)?
        .filter(|s| s.autosaved_at_unix >= saved_at))
}

fn hold_current_in_root(root: &Path, id: &PresetId) -> Result<PathBuf> {
    let dir = held_dir_in_root(root, id)?;
    fs::create_dir_all(&dir)?;
    let target = dir.join(format!("{}{RECOVERY_EXT}", generation()));
    fs::rename(autosave_path_in_root(root, id), &target)?;
    Ok(target)
}

pub fn hold_recovery_in_root(root: &Path, id: &PresetId, saved_at: u64) -> Result<bool> {
    if held_paths_in_root(root, id)?.into_iter().next().is_some() {
        return Ok(false);
    }
    if current_snapshot_in_root(root, id, saved_at)?.is_some() {
        hold_current_in_root(root, id)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn write_autosave_to_root(
    root: &Path,
    autosave_gen: &str,
    saved_at: u64,
    hold_existing: bool,
    doc: &PresetDocument,
    now_unix: u64,
) -> Result<PathBuf> {
    let id = &doc.meta.id;
    if hold_existing {
        let _ = hold_recovery_in_root(root, id, saved_at)?;
    }
    if current_snapshot_in_root(root, id, saved_at)?
        .is_some_and(|saved| saved.generation != autosave_gen)
    {
        hold_current_in_root(root, id)?;
    }
    let path = autosave_path_in_root(root, id);
    let snap = RecoverySnapshotRef {
        generation: autosave_gen,
        autosaved_at_unix: now_unix,
        document: doc,
    };
    write_atomic(&path, &serde_json::to_vec(&snap)?)?;
    Ok(path)
}

impl PresetRepository {
    pub fn autosave_params(&self, id: &PresetId) -> (PathBuf, String, u64) {
        let saved_at = self
            .entries
            .get(id)
            .map_or(0, |entry| entry.updated_at_unix);
        (
            self.root.clone(),
            self.autosave_generation.clone(),
            saved_at,
        )
    }

    fn held_paths(&self, id: &PresetId) -> Result<Vec<PathBuf>> {
        held_paths_in_root(&self.root, id)
    }

    fn current_snapshot(&self, id: &PresetId) -> Result<Option<RecoverySnapshot>> {
        let saved_at = self
            .entries
            .get(id)
            .map_or(0, |entry| entry.updated_at_unix);
        current_snapshot_in_root(&self.root, id, saved_at)
    }

    fn hold_current(&self, id: &PresetId) -> Result<PathBuf> {
        hold_current_in_root(&self.root, id)
    }

    pub fn write_autosave(&self, doc: &PresetDocument, now_unix: u64) -> Result<PathBuf> {
        let saved_at = self
            .entries
            .get(&doc.meta.id)
            .map_or(0, |entry| entry.updated_at_unix);
        write_autosave_to_root(
            &self.root,
            &self.autosave_generation,
            saved_at,
            false,
            doc,
            now_unix,
        )
    }

    fn offered_recovery(&self, id: &PresetId) -> Result<Option<(PathBuf, RecoveryEntry)>> {
        if let Some(path) = self.held_paths(id)?.into_iter().next() {
            return Ok(read_snapshot(&path, id)?.map(|s| (path, s.into_entry())));
        }
        Ok(self
            .current_snapshot(id)?
            .map(|s| (self.autosave_path(id), s.into_entry())))
    }

    pub fn check_recovery(&self, id: &PresetId) -> Option<RecoveryEntry> {
        match self.offered_recovery(id) {
            Ok(offered) => offered.map(|(_, entry)| entry),
            Err(err) => {
                crate::logging::report_input_error("recovery_read", &err);
                None
            }
        }
    }

    pub fn archived_recovery(&self, id: &PresetId) -> Result<Option<RecoveryEntry>> {
        let Some(path) = self.held_paths(id)?.into_iter().next() else {
            return Ok(None);
        };
        Ok(read_snapshot(&path, id)?.map(RecoverySnapshot::into_entry))
    }

    /// Keep an offered generation intact while editing, saving, or preparing its replacement scene.
    pub fn hold_recovery(&self, id: &PresetId) -> Result<Option<(PathBuf, RecoveryEntry)>> {
        let Some((path, entry)) = self.offered_recovery(id)? else {
            return Ok(None);
        };
        let path = if path == self.autosave_path(id) {
            self.hold_current(id)?
        } else {
            path
        };
        Ok(Some((path, entry)))
    }

    pub fn discard_recovery(&self, id: &PresetId) -> Result<()> {
        if let Some((path, _)) = self.offered_recovery(id)? {
            remove_if_present(&path)?;
        }
        Ok(())
    }

    pub(super) fn clear_current_autosave(&self, id: &PresetId) -> Result<()> {
        remove_if_present(&self.autosave_path(id))
    }

    pub(super) fn clear_all_recoveries(&self, id: &PresetId) -> Result<()> {
        self.clear_current_autosave(id)?;
        for path in self.held_paths(id)? {
            remove_if_present(&path)?;
        }
        Ok(())
    }
}
