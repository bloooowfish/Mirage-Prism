//! Latest-wins background writer for `settings.json`.
//!
//! `save_settings` re-reads the current file (to refuse overwriting a corrupted or newer-version
//! file), serializes, `fsync`s a temp file, and renames it. On antivirus-scanned or synced folders
//! that costs tens of milliseconds, so frame-driven saves run here instead of on the UI thread.
//! Closing and restart paths call [`wait_idle`] and then write synchronously, so a stale queued
//! snapshot can never land after the final write.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;

use anyhow::Result;

use crate::settings::{AppSettings, save_settings};

struct Job {
    root: PathBuf,
    settings: AppSettings,
}

#[derive(Default)]
struct Shared {
    pending: Option<Job>,
    in_flight: bool,
    failure: Option<anyhow::Error>,
}

struct Worker {
    state: Mutex<Shared>,
    changed: Condvar,
    /// False when the thread could not be spawned; jobs then run inline.
    threaded: bool,
}

static WORKER: OnceLock<Arc<Worker>> = OnceLock::new();

fn worker() -> &'static Arc<Worker> {
    WORKER.get_or_init(|| {
        let mut worker = Arc::new(Worker {
            state: Mutex::new(Shared::default()),
            changed: Condvar::new(),
            threaded: true,
        });
        let thread_worker = Arc::clone(&worker);
        let spawned = thread::Builder::new()
            .name("mirage-settings".to_owned())
            .spawn(move || run(&thread_worker));
        if spawned.is_err() {
            tracing::warn!(target: "mirage_prism::editor::io", operation = "settings_worker_spawn", "Settings writer thread unavailable; saving inline");
            if let Some(w) = Arc::get_mut(&mut worker) {
                w.threaded = false;
            }
        }
        worker
    })
}

fn run(worker: &Worker) {
    loop {
        let job = {
            let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
            while state.pending.is_none() {
                state = worker
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            state.in_flight = true;
            state.pending.take()
        };
        let result = job.map_or(Ok(()), |job| save_settings(&job.root, &job.settings));
        let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_flight = false;
        if let Err(error) = result {
            state.failure = Some(error);
        }
        worker.changed.notify_all();
    }
}

/// Queues `settings` for writing, replacing any not-yet-started snapshot.
pub(crate) fn enqueue(root: &Path, settings: AppSettings) {
    let worker = worker();
    let job = Job {
        root: root.to_path_buf(),
        settings,
    };
    if !worker.threaded {
        let result = save_settings(&job.root, &job.settings);
        if let Err(error) = result {
            let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.failure = Some(error);
        }
        return;
    }
    let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.pending = Some(job);
    worker.changed.notify_all();
}

/// Returns (and clears) the most recent background write failure.
pub(crate) fn take_failure() -> Option<anyhow::Error> {
    let worker = WORKER.get()?;
    let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.failure.take()
}

/// Blocks until no snapshot is queued or being written. Returns the pending failure, if any.
pub(crate) fn wait_idle() -> Result<()> {
    let Some(worker) = WORKER.get() else {
        return Ok(());
    };
    let mut state = worker.state.lock().unwrap_or_else(PoisonError::into_inner);
    while state.in_flight || state.pending.is_some() {
        state = worker
            .changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
    state.failure.take().map_or(Ok(()), Err)
}
