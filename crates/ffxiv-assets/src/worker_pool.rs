use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

use crate::sqpack::SqPackReaderPool;

type Job = Box<dyn FnOnce(&mut SqPackReaderPool) + Send + 'static>;

const MAX_WORKER_OPEN_HANDLES: usize = 24;

#[derive(Default)]
struct QueueState {
    jobs: VecDeque<Job>,
    shutdown: bool,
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

        {
            let (lock, cv) = &*self.queue;
            let mut state = lock.lock().expect("worker pool mutex poisoned");
            for (idx, task) in tasks.into_iter().enumerate() {
                let slots_ref = Arc::clone(&slots);
                let barrier_ref = Arc::clone(&barrier);
                state.jobs.push_back(Box::new(move |reader_pool| {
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
                }));
            }
            cv.notify_all();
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

    /// Splits `items` into up to `worker_count()` balanced chunks and processes them across workers.
    ///
    /// Note: Never call this from inside another task executing on the same `WorkerPool`.
    pub fn map_chunks<T, R, F>(&self, items: Vec<T>, f: F) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>, &mut SqPackReaderPool) -> Vec<R> + Send + Sync + 'static,
    {
        if items.is_empty() {
            return Vec::new();
        }
        let chunk_count = self.worker_count.min(items.len());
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

        let grouped = self.run_all(tasks);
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
            while state.jobs.is_empty() && !state.shutdown {
                state = match cv.wait(state) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if state.shutdown && state.jobs.is_empty() {
                return;
            }
            state.jobs.pop_front()
        };
        if let Some(job) = job {
            job(&mut reader_pool);
        }
    }
}
