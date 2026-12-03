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

impl PresetRepository {
    fn held_dir(&self, id: &PresetId) -> Result<PathBuf> {
        PresetId::new(id.as_str())?;
        Ok(self
            .root
            .join(AUTOSAVE_DIR)
            .join("pending")
            .join(id.as_str()))
    }

    fn held_paths(&self, id: &PresetId) -> Result<Vec<PathBuf>> {
        let dir = self.held_dir(id)?;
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

    fn current_snapshot(&self, id: &PresetId) -> Result<Option<RecoverySnapshot>> {
        let saved_at = self
            .entries
            .get(id)
            .map_or(0, |entry| entry.updated_at_unix);
        Ok(read_snapshot(&self.autosave_path(id), id)?.filter(|s| s.autosaved_at_unix >= saved_at))
    }

    fn hold_current(&self, id: &PresetId) -> Result<PathBuf> {
        let dir = self.held_dir(id)?;
        fs::create_dir_all(&dir)?;
        let target = dir.join(format!("{}{RECOVERY_EXT}", generation()));
        fs::rename(self.autosave_path(id), &target)?;
        Ok(target)
    }

    pub fn write_autosave(&self, doc: &PresetDocument, now_unix: u64) -> Result<PathBuf> {
        let id = &doc.meta.id;
        if self
            .current_snapshot(id)?
            .is_some_and(|saved| saved.generation != self.autosave_generation)
        {
            self.hold_current(id)?;
        }
        let path = self.autosave_path(id);
        let snap = RecoverySnapshot {
            generation: self.autosave_generation.clone(),
            autosaved_at_unix: now_unix,
            document: doc.clone(),
        };
        write_atomic(&path, &serde_json::to_vec(&snap)?)?;
        Ok(path)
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
