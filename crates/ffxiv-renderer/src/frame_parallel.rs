//! Frame-time data parallelism on a small persistent pool.
//!
//! Outdoors, evaluating ~12,600 animated instances and frustum-testing ~120,000 opaque instances
//! were the two largest CPU costs of a frame. Both read shared scene data and write only their
//! own outputs, so they split into chunks run by the calling thread and the pool:
//! - [`par_map_into`] writes every result to the slot of its input;
//! - [`par_chunks_with`] gives each contiguous range its own output, which the caller merges in
//!   range order.
//!
//! Either way the result is the same as a serial pass. Spawning threads every frame cost about
//! as much as it saved, hence the persistent pool. Small inputs stay on the calling thread.

use std::ops::Range;

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

/// Inputs below this length are mapped on the calling thread.
pub(crate) const MIN_PARALLEL_ITEMS: usize = 2048;
/// Upper bound on threads one map uses, the calling thread included.
const MAX_FRAME_THREADS: usize = 8;
/// Chunks per thread, so threads that wake late or run slow chunks still balance out.
const CHUNKS_PER_THREAD: usize = 4;

/// Threads a frame-time map may use: the calling thread plus spare cores, at most
/// [`MAX_FRAME_THREADS`].
pub(crate) fn frame_thread_count() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        thread::available_parallelism()
            .map_or(1, |n| n.get().saturating_sub(1))
            .clamp(1, MAX_FRAME_THREADS)
    })
}

/// Sets `out` to `items.iter().map(f)`, splitting the work into chunks for `threads` threads
/// (usually [`frame_thread_count`]) when there are at least [`MIN_PARALLEL_ITEMS`] items. `out`
/// keeps its allocation across calls. Concurrent calls take turns; `f` must not call this.
pub(crate) fn par_map_into<T, R, F>(items: &[T], out: &mut Vec<R>, threads: usize, f: F)
where
    T: Sync,
    R: Send + Copy + Default,
    F: Fn(&T) -> R + Sync,
{
    if threads <= 1 || items.len() < MIN_PARALLEL_ITEMS {
        out.clear();
        out.extend(items.iter().map(&f));
        return;
    }
    // Every slot is overwritten below, so only a length change needs filling.
    out.resize(items.len(), R::default());
    let chunk = items.len().div_ceil(threads * CHUNKS_PER_THREAD);
    let parts: Vec<Mutex<(&[T], &mut [R])>> = items
        .chunks(chunk)
        .zip(out.chunks_mut(chunk))
        .map(Mutex::new)
        .collect();
    frame_pool().run(parts.len(), &|idx| {
        let mut part = lock(&parts[idx]);
        let (src, dst) = &mut *part;
        for (item, slot) in src.iter().zip(dst.iter_mut()) {
            *slot = f(item);
        }
    });
}

/// Runs `f(range, out)` over contiguous ranges covering `0..len`, each with its own `outs`
/// entry, splitting the work for `threads` threads when `len >= min_len`. Returns how many
/// leading `outs` entries were used, in range order; later entries keep stale data. `outs`
/// keeps its entries (and their allocations) across calls. Concurrent calls take turns; `f`
/// must not call this.
pub(crate) fn par_chunks_with<S, F>(
    len: usize,
    outs: &mut Vec<S>,
    threads: usize,
    min_len: usize,
    f: F,
) -> usize
where
    S: Send + Default,
    F: Fn(Range<usize>, &mut S) + Sync,
{
    if len == 0 {
        return 0;
    }
    let chunk = if threads <= 1 || len < min_len {
        len
    } else {
        len.div_ceil(threads * CHUNKS_PER_THREAD)
    };
    let count = len.div_ceil(chunk);
    if outs.len() < count {
        outs.resize_with(count, S::default);
    }
    if count == 1 {
        f(0..len, &mut outs[0]);
        return 1;
    }
    let parts: Vec<Mutex<&mut S>> = outs[..count].iter_mut().map(Mutex::new).collect();
    frame_pool().run(count, &|idx| {
        let start = idx * chunk;
        f(start..(start + chunk).min(len), &mut lock(&parts[idx]));
    });
    count
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Chunk job shared with the workers for the duration of one [`FramePool::run`].
type ChunkJob = dyn Fn(usize) + Sync;

#[derive(Clone, Copy)]
struct JobPtr(*const ChunkJob);
// SAFETY: The pointee is `Sync`, and `FramePool::run` keeps it alive until every worker that
// read the pointer has finished its chunk (see `run`).
unsafe impl Send for JobPtr {}

#[derive(Default)]
struct RunState {
    job: Option<JobPtr>,
    next_chunk: usize,
    chunks: usize,
    /// Claimed or unclaimed chunks not yet finished.
    pending: usize,
    panic: Option<Box<dyn std::any::Any + Send>>,
}

impl RunState {
    fn claim(&mut self) -> Option<(JobPtr, usize)> {
        let job = self.job?;
        (self.next_chunk < self.chunks).then(|| {
            self.next_chunk += 1;
            (job, self.next_chunk - 1)
        })
    }
}

struct FramePool {
    /// Held for a whole run, so concurrent callers take turns.
    runs: Mutex<()>,
    state: Mutex<RunState>,
    work: Condvar,
    done: Condvar,
}

fn frame_pool() -> &'static FramePool {
    static POOL: OnceLock<&'static FramePool> = OnceLock::new();
    POOL.get_or_init(|| {
        let pool: &'static FramePool = Box::leak(Box::new(FramePool {
            runs: Mutex::new(()),
            state: Mutex::new(RunState::default()),
            work: Condvar::new(),
            done: Condvar::new(),
        }));
        for idx in 0..frame_thread_count() - 1 {
            // A pool that failed to start a worker still completes every run on the caller.
            let _ = thread::Builder::new()
                .name(format!("mp-frame-worker-{idx}"))
                .spawn(move || pool.worker_loop());
        }
        pool
    })
}

/// Marks one claimed chunk finished, also when its job unwinds.
struct ChunkDone<'a>(&'a FramePool);

impl Drop for ChunkDone<'_> {
    fn drop(&mut self) {
        let mut st = lock(&self.0.state);
        st.pending -= 1;
        if st.pending == 0 {
            self.0.done.notify_all();
        }
    }
}

impl FramePool {
    fn worker_loop(&self) {
        loop {
            let (job, idx) = {
                let mut st = lock(&self.state);
                loop {
                    if let Some(claim) = st.claim() {
                        break claim;
                    }
                    st = self.work.wait(st).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let _done = ChunkDone(self);
            // SAFETY: `run` does not return (or unwind past its wait) while `pending > 0`, and
            // this chunk is counted in `pending` until `_done` drops after the call.
            let out = catch_unwind(AssertUnwindSafe(|| unsafe { (*job.0)(idx) }));
            if let Err(payload) = out {
                lock(&self.state).panic.get_or_insert(payload);
            }
        }
    }

    /// Runs `job(0..chunks)` on the calling thread and the workers; returns when every chunk
    /// has finished, resuming the first panic a chunk raised.
    fn run<'job>(&self, chunks: usize, job: &'job (dyn Fn(usize) + Sync + 'job)) {
        // SAFETY: Only the lifetime is erased. The pointer is published below and withdrawn by
        // `Wait` before this function returns or unwinds, after every chunk that read it has
        // finished, so no worker dereferences it after `job` goes out of scope.
        let ptr = JobPtr(unsafe {
            std::mem::transmute::<*const (dyn Fn(usize) + Sync + 'job), *const ChunkJob>(job)
        });
        let _turn = lock(&self.runs);
        {
            let mut st = lock(&self.state);
            *st = RunState {
                job: Some(ptr),
                next_chunk: 0,
                chunks,
                pending: chunks,
                panic: None,
            };
            self.work.notify_all();
        }
        let wait = Wait(self);
        loop {
            let Some((_, idx)) = lock(&self.state).claim() else {
                break;
            };
            let _done = ChunkDone(self);
            job(idx);
        }
        drop(wait);
        if let Some(payload) = lock(&self.state).panic.take() {
            resume_unwind(payload);
        }
    }
}

/// Waits for every chunk of the current run and withdraws its job, also when the caller's own
/// chunk unwinds.
struct Wait<'a>(&'a FramePool);

impl Drop for Wait<'_> {
    fn drop(&mut self) {
        let mut st = lock(&self.0.state);
        // Withdraw unclaimed chunks (only left when the caller's chunk unwound), so the wait
        // below counts just the chunks still running on workers.
        let unclaimed = st.chunks - st.next_chunk;
        st.chunks = st.next_chunk;
        st.pending -= unclaimed;
        while st.pending > 0 {
            st = self.0.done.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
        st.job = None;
    }
}
