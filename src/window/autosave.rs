use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(test)]
use anyhow::Result;

use crate::editor::document::PresetDocument;
use crate::editor::repo::write_autosave_to_root;

#[derive(Default)]
pub(crate) struct AutosaveTracker {
    pub(in crate::window) last_seen_rev: u64,
    last_saved_rev: Option<u64>,
    pub(in crate::window) last_edit_at: Option<Instant>,
    pub(in crate::window) first_dirty_at: Option<Instant>,
    next_retry_at: Option<Instant>,
    failures: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutosaveEvent {
    Failed(&'static str),
    Recovered { failures: u32, suppressed: u32 },
}

impl AutosaveTracker {
    /// True while the most recent autosave attempt failed and retries are
    /// pending; cleared by a successful autosave or a manual save.
    pub(crate) fn is_failing(&self) -> bool {
        self.failures > 0
    }

    pub(crate) fn reset(&mut self, rev: u64) {
        *self = Self {
            last_seen_rev: rev,
            last_saved_rev: Some(rev),
            ..Default::default()
        };
    }

    pub(crate) fn due_for_write(
        &mut self,
        now: Instant,
        rev: u64,
        dirty: bool,
        gesture_active: bool,
    ) -> bool {
        if !dirty {
            self.reset(rev);
            return false;
        }
        if gesture_active {
            return false;
        }
        if rev != self.last_seen_rev {
            self.last_seen_rev = rev;
            self.last_edit_at = Some(now);
            self.first_dirty_at.get_or_insert(now);
        }
        if self.last_saved_rev == Some(rev) {
            return false;
        }
        match self.next_retry_at {
            Some(next) => now >= next,
            None => {
                self.last_edit_at
                    .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(30))
                    || self
                        .first_dirty_at
                        .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(60))
            }
        }
    }

    pub(crate) fn on_write_result_kind(
        &mut self,
        now: Instant,
        rev: u64,
        result: std::result::Result<(), &'static str>,
    ) -> Option<AutosaveEvent> {
        if let Err(kind) = result {
            self.failures = self.failures.saturating_add(1);
            let delay = match self.failures {
                1 => 5,
                2 => 15,
                3 => 30,
                _ => 60,
            };
            self.next_retry_at = Some(now + Duration::from_secs(delay));
            return (self.failures == 1).then_some(AutosaveEvent::Failed(kind));
        }
        let failures = self.failures;
        self.reset(rev);
        (failures > 0).then_some(AutosaveEvent::Recovered {
            failures,
            suppressed: failures.saturating_sub(1),
        })
    }

    #[cfg(test)]
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        rev: u64,
        dirty: bool,
        gesture_active: bool,
        write: impl FnOnce() -> Result<()>,
    ) -> Option<AutosaveEvent> {
        if !self.due_for_write(now, rev, dirty, gesture_active) {
            return None;
        }
        let res = write().map_err(|err| crate::logging::error_kind(&err));
        self.on_write_result_kind(now, rev, res)
    }
}

pub(crate) struct AutosaveJob {
    pub root: PathBuf,
    pub autosave_gen: String,
    pub saved_at: u64,
    pub hold_existing: bool,
    pub doc: PresetDocument,
    pub revision: u64,
    pub now_unix: u64,
}

#[derive(Default)]
struct WorkerShared {
    pending: Option<AutosaveJob>,
    in_flight: bool,
    shutting_down: bool,
    last_result: Option<(u64, std::result::Result<(), &'static str>)>,
}

pub(crate) struct AutosaveWorker {
    shared: Arc<(Mutex<WorkerShared>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Default for AutosaveWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl AutosaveWorker {
    pub(crate) fn new() -> Self {
        Self {
            shared: Arc::new((Mutex::new(WorkerShared::default()), Condvar::new())),
            thread: None,
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        let Ok(guard) = self.shared.0.lock() else {
            return false;
        };
        guard.in_flight || guard.pending.is_some()
    }

    pub(crate) fn enqueue(&mut self, job: AutosaveJob) {
        if self.thread.is_none() {
            let shared = Arc::clone(&self.shared);
            if let Ok(handle) = thread::Builder::new()
                .name("mirage-autosave".to_owned())
                .spawn(move || worker_loop(shared))
            {
                self.thread = Some(handle);
            } else {
                let res = run_job(&job);
                if let Ok(mut guard) = self.shared.0.lock() {
                    guard.last_result = Some((job.revision, res));
                }
                return;
            }
        }
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.pending = Some(job);
            self.shared.1.notify_all();
        }
    }

    pub(crate) fn poll_result(&self) -> Option<(u64, std::result::Result<(), &'static str>)> {
        let Ok(mut guard) = self.shared.0.lock() else {
            return None;
        };
        guard.last_result.take()
    }

    pub(crate) fn flush(&self) {
        if self.thread.is_none() {
            return;
        }
        let Ok(mut guard) = self.shared.0.lock() else {
            return;
        };
        while guard.in_flight || guard.pending.is_some() {
            guard = match self.shared.1.wait(guard) {
                Ok(g) => g,
                Err(_) => break,
            };
        }
    }

    pub(crate) fn flush_and_join(&mut self) {
        self.flush();
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.shutting_down = true;
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AutosaveWorker {
    fn drop(&mut self) {
        self.flush_and_join();
    }
}

fn run_job(job: &AutosaveJob) -> std::result::Result<(), &'static str> {
    write_autosave_to_root(
        &job.root,
        &job.autosave_gen,
        job.saved_at,
        job.hold_existing,
        &job.doc,
        job.now_unix,
    )
    .map(|_| ())
    .map_err(|err| crate::logging::error_kind(&err))
}

fn worker_loop(shared: Arc<(Mutex<WorkerShared>, Condvar)>) {
    let (lock, cv) = &*shared;
    loop {
        let job = {
            let Ok(mut guard) = lock.lock() else {
                break;
            };
            while guard.pending.is_none() && !guard.shutting_down {
                guard = match cv.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if let Some(next) = guard.pending.take() {
                guard.in_flight = true;
                next
            } else {
                break;
            }
        };

        let revision = job.revision;
        let result = run_job(&job);

        if let Ok(mut guard) = lock.lock() {
            guard.in_flight = false;
            guard.last_result = Some((revision, result));
            cv.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::document::{PlacedObject, PresetId};
    use crate::editor::repo::PresetRepository;
    use crate::housing_scene::ids::{HouseSize, HousingDistrict};
    use mirage_housing::test_fixtures::TempDir;

    #[test]
    fn autosave_worker_coalesces_latest_wins_flushes_and_leaves_no_tmp() -> Result<()> {
        let tmp = TempDir::new("autosave-worker");
        let repo = PresetRepository::open(tmp.path().to_path_buf())?;
        let mut doc = PresetDocument::new_blank(
            PresetId::new("worker-test")?,
            "Worker Test".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            100,
        );
        let (root, autosave_gen, saved_at) = repo.autosave_params(&doc.meta.id);
        let mut worker = AutosaveWorker::new();
        for rev in 1..=5u64 {
            let obj = PlacedObject {
                id: doc.allocate_object_id(),
                ..Default::default()
            };
            doc.interior.furniture.push(obj);
            worker.enqueue(AutosaveJob {
                root: root.clone(),
                autosave_gen: autosave_gen.clone(),
                saved_at,
                hold_existing: false,
                doc: doc.clone(),
                revision: rev,
                now_unix: 200 + rev,
            });
        }
        worker.flush_and_join();
        let (rev, res) = worker.poll_result().expect("final autosave result");
        assert!(res.is_ok());
        assert_eq!(rev, 5);
        let recovery = repo
            .check_recovery(&doc.meta.id)
            .expect("flushed recovery entry");
        assert_eq!(recovery.document.interior.furniture.len(), 5);
        let autosave_dir = root.join("autosave");
        for ent in std::fs::read_dir(&autosave_dir)?.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            assert!(!name.contains(".tmp."), "unexpected temp file {name}");
        }
        Ok(())
    }
}
