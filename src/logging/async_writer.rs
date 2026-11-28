use std::io::{self, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::redact::{EVENT_LIMIT, RedactionConfig};
use super::rotation::{SessionFiles, is_budget_error};

const QUEUE_SLOTS: usize = 2048;
const QUEUE_BYTES: usize = 8 * 1024 * 1024;
const CLOSED: usize = 1 << (usize::BITS - 1);
const WAKE_INTERVAL: Duration = Duration::from_millis(5);
const SHUTDOWN_LIMIT: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Shared {
    // High bit closes admission; remaining bits count producers that may
    // still send. The worker can drain and exit once only CLOSED remains.
    admission: AtomicUsize,
    bytes: AtomicUsize,
    queue_full: AtomicU64,
    byte_full: AtomicU64,
    disconnected: AtomicU64,
    budget_drops: AtomicU64,
    io_errors: AtomicU64,
    warned: AtomicBool,
}

impl Shared {
    fn report_error(&self, err: &io::Error) {
        let counter = if is_budget_error(err) {
            &self.budget_drops
        } else {
            &self.io_errors
        };
        counter.fetch_add(1, Ordering::Relaxed);
        if !self.warned.swap(true, Ordering::Relaxed) {
            let _ = writeln!(
                io::stderr().lock(),
                "[mirage-prism] Log file write unavailable ({:?})",
                err.kind()
            );
        }
    }

    fn summary(&self, session: &str) -> Option<String> {
        let full = self.queue_full.load(Ordering::Relaxed);
        let bytes = self.byte_full.load(Ordering::Relaxed);
        let closed = self.disconnected.load(Ordering::Relaxed);
        let budget = self.budget_drops.load(Ordering::Relaxed);
        let io = self.io_errors.load(Ordering::Relaxed);
        (full | bytes | closed | budget | io != 0).then(|| format!(
            "utc_ms={} level=WARN target=mirage_prism::startup session_id={session} event=log_drops queue_full={full} byte_full={bytes} disconnected={closed} budget_drops={budget} io_errors={io}\n",
            super::utc_millis()
        ))
    }
}

struct Admission<'a>(&'a AtomicUsize);

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

struct Record {
    bytes: Box<[u8]>,
    shared: Arc<Shared>,
}

enum QueueItem {
    Record(Record),
    Wake,
}

impl Drop for Record {
    fn drop(&mut self) {
        self.shared
            .bytes
            .fetch_sub(self.bytes.len(), Ordering::Relaxed);
    }
}

trait Sink: Send + 'static {
    fn write_event(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
}

impl Sink for Arc<SessionFiles> {
    fn write_event(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.as_ref().write_event(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.as_ref().flush()
    }
}

struct Worker {
    handle: JoinHandle<()>,
    done: Receiver<io::Result<()>>,
}

pub(super) struct BoundedAsyncWriter {
    sender: SyncSender<QueueItem>,
    shared: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
}

impl BoundedAsyncWriter {
    pub(super) fn new(
        files: Arc<SessionFiles>,
        redaction: Arc<RedactionConfig>,
    ) -> io::Result<Self> {
        let session = files.session_id().to_owned();
        Self::start(files, redaction, session)
    }

    #[cfg(test)]
    pub(super) fn new_with_sink(
        sink: impl io::Write + Send + 'static,
        redaction: Arc<RedactionConfig>,
        session: String,
    ) -> io::Result<Self> {
        struct TestSink<W>(W);
        impl<W: io::Write + Send + 'static> Sink for TestSink<W> {
            fn write_event(&mut self, bytes: &[u8]) -> io::Result<()> {
                self.0.write_all(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        Self::start(TestSink(sink), redaction, session)
    }

    fn start(
        sink: impl Sink,
        redaction: Arc<RedactionConfig>,
        session: String,
    ) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(QUEUE_SLOTS);
        let (complete, done) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("session-log".into())
            .spawn(move || {
                let result = run_worker(sink, receiver, &worker_shared, &redaction, &session);
                let _ = complete.send(result);
            })?;
        Ok(Self {
            sender,
            shared,
            worker: Mutex::new(Some(Worker { handle, done })),
        })
    }

    pub(super) fn send(&self, text: String) {
        let shared = &self.shared;
        if shared
            .admission
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n & CLOSED == 0).then_some(n + 1)
            })
            .is_err()
        {
            shared.disconnected.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let _admitted = Admission(&shared.admission);
        let len = text.len();
        if len > EVENT_LIMIT
            || shared
                .bytes
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                    (len <= QUEUE_BYTES - used).then_some(used + len)
                })
                .is_err()
        {
            shared.byte_full.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let record = Record {
            bytes: text.into_bytes().into_boxed_slice(),
            shared: Arc::clone(shared),
        };
        if let Err(error) = self.sender.try_send(QueueItem::Record(record)) {
            let reason = match error {
                TrySendError::Full(_) => &shared.queue_full,
                TrySendError::Disconnected(_) => &shared.disconnected,
            };
            reason.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn shutdown(&self) {
        if self.shared.admission.fetch_or(CLOSED, Ordering::AcqRel) & CLOSED == 0 {
            // An empty worker sleeps indefinitely while the app is idle. A full
            // queue already guarantees that it will revisit the admission gate.
            let _ = self.sender.try_send(QueueItem::Wake);
        }
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(worker) = worker
            && worker.done.recv_timeout(SHUTDOWN_LIMIT).is_ok()
        {
            // The worker acknowledges only after the writer and its final flush are done.
            let _ = worker.handle.join();
        }
    }
}

impl Drop for BoundedAsyncWriter {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(
    mut sink: impl Sink,
    receiver: Receiver<QueueItem>,
    shared: &Shared,
    redaction: &RedactionConfig,
    session: &str,
) -> io::Result<()> {
    loop {
        let admission = shared.admission.load(Ordering::Acquire);
        let item = if admission == CLOSED {
            match receiver.try_recv() {
                Ok(record) => record,
                Err(_) => break,
            }
        } else if admission & CLOSED != 0 {
            // Producers admitted before close can still be reserving/sending.
            match receiver.recv_timeout(WAKE_INTERVAL) {
                Ok(record) => record,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match receiver.recv() {
                Ok(item) => item,
                Err(_) => break,
            }
        };
        let QueueItem::Record(record) = item else {
            continue;
        };
        // Sender accepts only String, so invalid UTF-8 is structurally impossible.
        if let Ok(text) = std::str::from_utf8(&record.bytes) {
            let checked = redaction.bounded_record(text, EVENT_LIMIT);
            if let Err(err) = sink.write_event(checked.as_bytes()) {
                shared.report_error(&err);
            }
        }
    }
    if let Some(summary) = shared.summary(session) {
        let summary = redaction.bounded_record(&summary, EVENT_LIMIT);
        if let Err(err) = sink.write_event(summary.as_bytes()) {
            shared.report_error(&err);
        }
    }
    sink.flush().inspect_err(|err| shared.report_error(err))
}

#[cfg(test)]
mod tests;
