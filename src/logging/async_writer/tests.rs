use super::*;
use std::time::Instant;

struct GateSink {
    started: Option<mpsc::Sender<()>>,
    release: Receiver<()>,
    flushed: mpsc::Sender<()>,
    writes: Arc<AtomicUsize>,
    fail: bool,
}

impl io::Write for GateSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(started) = self.started.take() {
            started.send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        self.writes.fetch_add(1, Ordering::Relaxed);
        if self.fail {
            Err(io::Error::other("test sink failed"))
        } else {
            Ok(bytes.len())
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        let _ = self.flushed.send(());
        Ok(())
    }
}

struct Fixture {
    writer: Arc<BoundedAsyncWriter>,
    release: mpsc::Sender<()>,
    flushed: Receiver<()>,
    writes: Arc<AtomicUsize>,
}

fn stalled(len: usize, fail: bool) -> Fixture {
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (finished, flushed) = mpsc::channel();
    let writes = Arc::new(AtomicUsize::new(0));
    let sink = GateSink {
        started: Some(entered),
        release: wait,
        flushed: finished,
        writes: writes.clone(),
        fail,
    };
    let writer = Arc::new(
        BoundedAsyncWriter::new_with_sink(
            sink,
            Arc::new(RedactionConfig::default()),
            "session".to_owned(),
        )
        .unwrap(),
    );
    writer.send("a".repeat(len));
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    Fixture {
        writer,
        release,
        flushed,
        writes,
    }
}

#[test]
fn entry_limit_keeps_processing_record_and_releases_bytes_after_failed_writes() {
    let f = stalled(2, true);
    for _ in 0..QUEUE_SLOTS + 3 {
        f.writer.send("a\n".into());
    }
    let shared = &f.writer.shared;
    assert_eq!(shared.queue_full.load(Ordering::Relaxed), 3);
    assert_eq!(shared.bytes.load(Ordering::Relaxed), (QUEUE_SLOTS + 1) * 2);
    f.release.send(()).unwrap();
    f.writer.shutdown();
    f.flushed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(shared.io_errors.load(Ordering::Relaxed) >= (QUEUE_SLOTS + 1) as u64);
    assert_eq!(shared.bytes.load(Ordering::Relaxed), 0);
    assert!(f.writes.load(Ordering::Relaxed) > QUEUE_SLOTS);
}

#[test]
fn byte_limit_is_atomic_for_concurrent_producers_and_stalled_shutdown_is_bounded() {
    let f = stalled(EVENT_LIMIT, false);
    thread::scope(|scope| {
        for _ in 0..4 {
            let w = &f.writer;
            scope.spawn(move || {
                for _ in 0..40 {
                    w.send("a".repeat(EVENT_LIMIT));
                }
            });
        }
    });
    let shared = &f.writer.shared;
    assert_eq!(shared.bytes.load(Ordering::Relaxed), QUEUE_BYTES);
    assert_eq!(
        shared.byte_full.load(Ordering::Relaxed),
        161 - (QUEUE_BYTES / EVENT_LIMIT) as u64
    );
    assert_eq!(shared.queue_full.load(Ordering::Relaxed), 0);
    let now = Instant::now();
    f.writer.shutdown();
    assert!(now.elapsed() < Duration::from_secs(2));
    f.writer.send("late\n".into());
    assert_eq!(shared.disconnected.load(Ordering::Relaxed), 1);
    f.release.send(()).unwrap();
    f.flushed.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(shared.bytes.load(Ordering::Relaxed), 0);
}

#[test]
fn shutdown_joins_a_worker_that_acknowledged_before_exiting() {
    let (complete, done) = mpsc::sync_channel(0);
    let (acknowledged, handshake) = mpsc::channel();
    let (release, exit) = mpsc::channel();
    let handle = thread::spawn(move || {
        complete.send(Ok(())).unwrap();
        acknowledged.send(()).unwrap();
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let (sender, _queue) = mpsc::sync_channel(1);
    let writer = BoundedAsyncWriter {
        sender,
        shared: Arc::default(),
        worker: Mutex::new(Some(Worker { handle, done })),
    };
    let (shutdown_done, returned) = mpsc::channel();
    let caller = thread::spawn(move || {
        writer.shutdown();
        shutdown_done.send(()).unwrap();
    });
    // The acknowledgement has reached shutdown(), but the OS thread is still live.
    handshake.recv_timeout(Duration::from_secs(5)).unwrap();
    let early = returned.recv_timeout(Duration::from_millis(30));
    release.send(()).unwrap();
    caller.join().unwrap();
    assert!(matches!(early, Err(RecvTimeoutError::Timeout)));
}

#[test]
fn disconnected_worker_returns_reservation_and_idle_worker_flushes_without_sender_drop() {
    let (sender, receiver) = mpsc::sync_channel(1);
    drop(receiver);
    let writer = BoundedAsyncWriter {
        sender,
        shared: Arc::default(),
        worker: Mutex::default(),
    };
    writer.send("unused".into());
    assert_eq!(writer.shared.bytes.load(Ordering::Relaxed), 0);
    assert_eq!(writer.shared.disconnected.load(Ordering::Relaxed), 1);
    let writer = BoundedAsyncWriter::new_with_sink(
        io::sink(),
        Arc::new(RedactionConfig::default()),
        "session".into(),
    )
    .unwrap();
    writer.shutdown();
    assert!(writer.worker.lock().unwrap().is_none());
}
