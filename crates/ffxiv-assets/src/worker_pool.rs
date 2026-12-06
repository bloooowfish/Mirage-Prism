use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

use crate::sqpack::SqPackReaderPool;

type Job = Box<dyn FnOnce(&mut SqPackReaderPool) + Send + 'static>;

const MAX_WORKER_OPEN_HANDLES: usize = 24;
/// `map_chunks` splits work into this many chunks per worker so fast workers pick up the slack
/// of slow chunks (large textures) instead of idling at the barrier.
const CHUNKS_PER_WORKER: usize = 4;

/// Queue a batch is submitted to. Workers always drain `Foreground` before `Background`, so a
/// long background prefetch never delays synchronous startup work queued behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Foreground,
    Background,
}

struct QueuedJob {
    batch: u64,
    job: Job,
}

#[derive(Default)]
struct QueueState {
    foreground: VecDeque<QueuedJob>,
    background: VecDeque<QueuedJob>,
    shutdown: bool,
}

impl QueueState {
    fn lane_mut(&mut self, lane: Lane) -> &mut VecDeque<QueuedJob> {
        match lane {
            Lane::Foreground => &mut self.foreground,
            Lane::Background => &mut self.background,
        }
    }

    fn pop_next(&mut self) -> Option<QueuedJob> {
        self.foreground
            .pop_front()
            .or_else(|| self.background.pop_front())
    }

    fn is_empty(&self) -> bool {
        self.foreground.is_empty() && self.background.is_empty()
    }
}

static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Reader pool of a submitting thread that helps run its own batch.
    static HELPER_READERS: RefCell<SqPackReaderPool> = RefCell::new({
        let mut pool = SqPackReaderPool::default();
        pool.cap(MAX_WORKER_OPEN_HANDLES);
        pool
    });
}

/// Persistent worker thread pool where each thread keeps its own `SqPackReaderPool` warm.
pub struct WorkerPool {
    queue: Arc<(Mutex<QueueState>, Condvar)>,
    worker_count: usize,
    _threads: Vec<thread::JoinHandle<()>>,
}

static GLOBAL_POOL: OnceLock<WorkerPool> = OnceLock::new();

pub fn global_worker_pool() -> &'static WorkerPool {
    GLOBAL_POOL.get_or_init(WorkerPool::new_default)
}

impl WorkerPool {
    fn new_default() -> Self {
        let count = thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 8);
        Self::new(count)
    }

    pub fn new(worker_count: usize) -> Self {
        let count = worker_count.max(1);
        let queue = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));
        let mut threads = Vec::with_capacity(count);
        for idx in 0..count {
            let shared = Arc::clone(&queue);
            let handle = thread::Builder::new()
                .name(format!("mp-asset-worker-{idx}"))
                .spawn(move || worker_loop(&shared))
                .expect("failed to spawn worker pool thread");
            threads.push(handle);
        }
        Self {
            queue,
            worker_count: count,
            _threads: threads,
        }
    }

    pub fn worker_count(&self) -> usize {
        self.worker_count
    }

    /// Runs independent tasks on the persistent worker pool and returns outputs in input order.
    ///
    /// Note: Never call this from inside another task executing on the same `WorkerPool`.
    pub fn run_all<R, F>(&self, tasks: Vec<F>) -> Vec<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut SqPackReaderPool) -> R + Send + 'static,
    {
        self.run_all_in(Lane::Foreground, tasks)
    }

    /// [`Self::run_all`] on the background lane: workers take it only when no foreground work
    /// is queued. Use for speculative prefetch running alongside synchronous startup work.
    pub fn run_all_background<R, F>(&self, tasks: Vec<F>) -> Vec<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut SqPackReaderPool) -> R + Send + 'static,
    {
        self.run_all_in(Lane::Background, tasks)
    }

    fn run_all_in<R, F>(&self, lane: Lane, tasks: Vec<F>) -> Vec<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut SqPackReaderPool) -> R + Send + 'static,
    {
        let total = tasks.len();
        if total == 0 {
            return Vec::new();
        }
        if total == 1 {
            let task = tasks.into_iter().next().expect("checked non-empty");
            let mut local_pool = SqPackReaderPool::default();
            local_pool.cap(MAX_WORKER_OPEN_HANDLES);
            return vec![task(&mut local_pool)];
        }

        let slots: Arc<Mutex<Vec<Option<R>>>> =
            Arc::new(Mutex::new((0..total).map(|_| None).collect()));
        let barrier = Arc::new(BatchBarrier::new(total));
        let batch = NEXT_BATCH.fetch_add(1, Ordering::Relaxed);

        {
            let (lock, cv) = &*self.queue;
            let mut state = lock.lock().expect("worker pool mutex poisoned");
            let queue = state.lane_mut(lane);
            for (idx, task) in tasks.into_iter().enumerate() {
                let slots_ref = Arc::clone(&slots);
                let barrier_ref = Arc::clone(&barrier);
                let job: Job = Box::new(move |reader_pool| {
                    let guard = PanicGuard {
                        barrier: &barrier_ref,
                    };
                    let out = catch_unwind(AssertUnwindSafe(|| task(reader_pool)));
                    reader_pool.cap(MAX_WORKER_OPEN_HANDLES);
                    match out {
                        Ok(val) => {
                            if let Ok(mut s) = slots_ref.lock() {
                                s[idx] = Some(val);
                            }
                        }
                        Err(_) => {
                            barrier_ref.panicked.store(true, Ordering::Release);
                        }
                    }
                    drop(guard);
                });
                queue.push_back(QueuedJob { batch, job });
            }
            cv.notify_all();
        }

        // A synchronous foreground caller is on the critical path; background submitters are
        // dedicated prefetch threads and leave the CPU to foreground work.
        if lane == Lane::Foreground {
            self.help_with_batch(lane, batch);
        }
        barrier.wait();
        assert!(
            !barrier.panicked.load(Ordering::Acquire),
            "WorkerPool task panicked"
        );

        let mut locked = slots.lock().expect("slots mutex poisoned");
        locked
            .iter_mut()
            .map(|slot| slot.take().expect("completed slot populated"))
            .collect()
    }

    /// Runs this batch's queued jobs on the submitting thread while they sit at the front of
    /// their lane, instead of idling at the barrier.
    fn help_with_batch(&self, lane: Lane, batch: u64) {
        let (lock, _) = &*self.queue;
        loop {
            let job = {
                let Ok(mut state) = lock.lock() else {
                    return;
                };
                let queue = state.lane_mut(lane);
                if queue.front().is_none_or(|q| q.batch != batch) {
                    return;
                }
                queue.pop_front().map(|q| q.job)
            };
            let Some(job) = job else {
                return;
            };
            HELPER_READERS.with(|readers| match readers.try_borrow_mut() {
                Ok(mut pool) => job(&mut pool),
                Err(_) => job(&mut SqPackReaderPool::default()),
            });
        }
    }

    /// Splits `items` into contiguous chunks (several per worker, so faster workers take more)
    /// and processes them across workers, returning outputs in input order.
    ///
    /// Note: Never call this from inside another task executing on the same `WorkerPool`.
    pub fn map_chunks<T, R, F>(&self, items: Vec<T>, f: F) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>, &mut SqPackReaderPool) -> Vec<R> + Send + Sync + 'static,
    {
        self.map_chunks_in(Lane::Foreground, items, f)
    }

    /// [`Self::map_chunks`] on the background lane (see [`Self::run_all_background`]).
    pub fn map_chunks_background<T, R, F>(&self, items: Vec<T>, f: F) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>, &mut SqPackReaderPool) -> Vec<R> + Send + Sync + 'static,
    {
        self.map_chunks_in(Lane::Background, items, f)
    }

    fn map_chunks_in<T, R, F>(&self, lane: Lane, items: Vec<T>, f: F) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>, &mut SqPackReaderPool) -> Vec<R> + Send + Sync + 'static,
    {
        if items.is_empty() {
            return Vec::new();
        }
        let chunk_count = (self.worker_count * CHUNKS_PER_WORKER).min(items.len());
        let chunk_size = items.len().div_ceil(chunk_count);
        let shared_fn = Arc::new(f);

        let mut chunks: Vec<Vec<T>> = Vec::with_capacity(chunk_count);
        let mut iter = items.into_iter();
        loop {
            let chunk: Vec<T> = iter.by_ref().take(chunk_size).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(chunk);
        }

        let tasks: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let func = Arc::clone(&shared_fn);
                move |pool: &mut SqPackReaderPool| func(chunk, pool)
            })
            .collect();

        let grouped = self.run_all_in(lane, tasks);
        let total: usize = grouped.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        for part in grouped {
            out.extend(part);
        }
        out
    }
}

struct BatchBarrier {
    remaining: AtomicUsize,
    panicked: AtomicBool,
    done: Mutex<()>,
    cv: Condvar,
}

impl BatchBarrier {
    fn new(count: usize) -> Self {
        Self {
            remaining: AtomicUsize::new(count),
            panicked: AtomicBool::new(false),
            done: Mutex::new(()),
            cv: Condvar::new(),
        }
    }

    fn arrive(&self) {
        if self.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _guard = self.done.lock().expect("barrier mutex poisoned");
            self.cv.notify_all();
        }
    }

    fn wait(&self) {
        let mut guard = self.done.lock().expect("barrier mutex poisoned");
        while self.remaining.load(Ordering::Acquire) > 0 {
            guard = self.cv.wait(guard).expect("barrier wait poisoned");
        }
    }
}

struct PanicGuard<'a> {
    barrier: &'a BatchBarrier,
}

impl Drop for PanicGuard<'_> {
    fn drop(&mut self) {
        self.barrier.arrive();
    }
}

fn worker_loop(shared: &(Mutex<QueueState>, Condvar)) {
    let mut reader_pool = SqPackReaderPool::default();
    reader_pool.cap(MAX_WORKER_OPEN_HANDLES);
    let (lock, cv) = shared;
    loop {
        let job = {
            let mut state = match lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            while state.is_empty() && !state.shutdown {
                state = match cv.wait(state) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if state.shutdown && state.is_empty() {
                return;
            }
            state.pop_next()
        };
        if let Some(queued) = job {
            (queued.job)(&mut reader_pool);
        }
    }
}
