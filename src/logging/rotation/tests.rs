use super::*;
use std::sync::{Arc, Barrier};

struct FailingFile {
    file: File,
    remaining: usize,
}

impl Write for FailingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return Err(io::Error::other("injected write failure"));
        }
        let n = self.file.write(&buf[..buf.len().min(self.remaining)])?;
        self.remaining -= n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl DurableWrite for FailingFile {
    fn sync_record(&self) -> io::Result<()> {
        Err(io::Error::other("injected sync failure"))
    }
}

#[test]
fn partial_write_and_sync_failure_charge_only_bytes_actually_written() {
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    for (limit, expected) in [(7, 7), (100, 18)] {
        let result = files.write_independent_with(
            SyncKind::Panic,
            b"abcdefghijk",
            |p| {
                Ok(FailingFile {
                    file: create_private_file(p)?,
                    remaining: limit,
                })
            },
            std::thread::yield_now,
        );
        assert!(result.is_err());
        assert_eq!(tmp.size(), expected);
        let budget = files.lock_budget();
        assert_eq!(budget.sync.committed, expected);
        assert_eq!(budget.sync.reserved, 0);
    }
}

#[test]
fn session_filename_without_ownership_marker_is_never_adopted_or_pruned() {
    let tmp = TempDir::new();
    let user_file = segment_path(&tmp.0, BASE, 4);
    File::create(&user_file)
        .unwrap()
        .set_len(TOTAL_LIMIT + 1)
        .unwrap();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    assert_ne!(files.session_id(), BASE);
    files.write_event(b"session still usable").unwrap();
    assert_eq!(fs::metadata(user_file).unwrap().len(), TOTAL_LIMIT + 1);
    assert_eq!(files.lock_budget().history, 0);
}

const BASE: &str = "1795845600000-4321";
static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mirage-rotation-{}-{seq}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn size(&self) -> u64 {
        fs::read_dir(&self.0)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.path().extension().is_some_and(|s| s == "log"))
            .map(|e| File::open(e.path()).unwrap().metadata().unwrap().len())
            .sum()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn populate(files: &SessionFiles, size: usize) {
    let bytes = vec![b'x'; MAX_EVENT];
    for _ in 0..size / MAX_EVENT {
        files.write_event(&bytes).unwrap();
    }
    if !size.is_multiple_of(MAX_EVENT) {
        files.write_event(&bytes[..size % MAX_EVENT]).unwrap();
    }
}

#[test]
fn next_write_reclaims_30_mib_after_overlap_becomes_single_instance() {
    let tmp = TempDir::new();
    let first = SessionFiles::open(&tmp.0, BASE).unwrap();
    populate(&first, 30 * MIB as usize);
    let survivor = SessionFiles::open(&tmp.0, "1795845633333-111").unwrap();
    assert!(segment_path(&tmp.0, BASE, 1).exists());
    drop(first);
    populate(&survivor, 4 * MIB as usize);
    assert!(tmp.size() <= TOTAL_LIMIT);
    assert_eq!(lock(&survivor.segment).seq, 1);
}

#[test]
fn newer_sibling_start_and_exit_are_seen_without_rotation() {
    let tmp = TempDir::new();
    let survivor = SessionFiles::open(&tmp.0, BASE).unwrap();
    let sibling = SessionFiles::open(&tmp.0, "1795845633333-222").unwrap();
    populate(&sibling, 30 * MIB as usize);
    drop(sibling);
    populate(&survivor, 4 * MIB as usize);
    assert!(tmp.size() <= TOTAL_LIMIT);
}

#[test]
fn idle_survivor_reconciles_on_final_flush() {
    let tmp = TempDir::new();
    let first = SessionFiles::open(&tmp.0, BASE).unwrap();
    populate(&first, 30 * MIB as usize);
    let second = SessionFiles::open(&tmp.0, "1795845633333-333").unwrap();
    populate(&second, 4 * MIB as usize);
    assert_eq!(tmp.size(), 34 * MIB); // both locks still live
    drop(first);
    second.flush().unwrap();
    assert!(tmp.size() <= TOTAL_LIMIT);
}

#[test]
fn fatal_reconciles_ended_sibling_even_with_session_writer_stalled() {
    let tmp = TempDir::new();
    let first = SessionFiles::open(&tmp.0, BASE).unwrap();
    populate(&first, 30 * MIB as usize);
    let second = SessionFiles::open(&tmp.0, "1795845633333-444").unwrap();
    populate(&second, 2 * MIB as usize);
    drop(first);
    let _stalled = lock(&second.segment);
    second
        .write_independent(SyncKind::Fatal, b"diagnostic")
        .unwrap();
    assert!(tmp.size() <= TOTAL_LIMIT);
}

#[test]
fn panic_writes_after_first_attempt_finds_a_briefly_held_budget() {
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    let mut holder = Some(files.lock_budget());
    let mut conflicts = 0;
    files
        .write_independent_with(
            SyncKind::Panic,
            b"short contention",
            create_private_file,
            || {
                conflicts += 1;
                // Release only after the actual panic path sees WouldBlock.
                drop(holder.take().unwrap());
            },
        )
        .unwrap();
    assert_eq!(conflicts, 1);
    assert_eq!(
        fs::read(tmp.0.join(format!("mirage-prism-panic-{BASE}-1.log"))).unwrap(),
        b"short contention"
    );
}

#[test]
fn sustained_contention_returns_would_block_before_the_budget_is_released() {
    use std::sync::mpsc::channel;
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    let busy = files.lock_budget();
    let (tx, rx) = channel();
    std::thread::scope(|scope| {
        let files = &files;
        scope.spawn(move || {
            let start = Instant::now();
            let result = files.write_independent(SyncKind::Panic, b"cannot reserve");
            tx.send((result, start.elapsed())).unwrap();
        });
        let observed = rx.recv_timeout(Duration::from_secs(2));
        drop(busy);
        let (result, elapsed) = observed.unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(elapsed >= PANIC_LOCK_WAIT);
    });
    assert_eq!(files.lock_budget().sync.total(), 0);
    assert_eq!(tmp.size(), 0);
}

#[test]
fn panic_can_finish_while_another_thread_holds_the_budget() {
    use std::sync::mpsc::channel;
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    let (reserved_tx, reserved_rx) = channel();
    let (locked_tx, locked_rx) = channel();
    let (done_tx, done_rx) = channel();
    std::thread::scope(|scope| {
        let files = &files;
        scope.spawn(move || {
            let result = files.write_independent_with(
                SyncKind::Panic,
                b"0123456789",
                |path| {
                    let file = create_private_file(path)?;
                    reserved_tx.send(()).unwrap();
                    locked_rx.recv().unwrap();
                    Ok(FailingFile { file, remaining: 7 })
                },
                std::thread::yield_now,
            );
            done_tx.send(result).unwrap();
        });
        reserved_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let busy = files.lock_budget();
        locked_tx.send(()).unwrap();
        let result = done_rx.recv_timeout(Duration::from_secs(2));
        drop(busy);
        assert!(result.unwrap().is_err());
    });
    let budget = files.lock_budget();
    assert_eq!((budget.sync.committed, budget.sync.reserved), (7, 0));
}

#[test]
fn sibling_finishing_during_pruning_keeps_its_last_fatal_and_marker_together() {
    let tmp = TempDir::new();
    let old = Arc::new(SessionFiles::open(&tmp.0, BASE).unwrap());
    let worker = Arc::clone(&old);
    let next = SessionFiles::open(&tmp.0, "1795845633333-441").unwrap();
    let classified = retention::History::discover(&tmp.0, next.session_id()).unwrap();
    drop(old); // The final sink outlives its GUI's guard.
    populate(&worker, 21 * MIB as usize);
    worker
        .write_independent(SyncKind::Fatal, b"last diagnostic")
        .unwrap();
    drop(worker);
    assert_eq!(
        classified
            .prune_snapshot(&tmp.0, next.session_id(), 1)
            .unwrap()
            .external,
        0
    );
    let fatal = tmp.0.join(format!("mirage-prism-fatal-{BASE}.log"));
    assert_eq!(fs::read(&fatal).unwrap(), b"last diagnostic");
    assert!(lock_path(&tmp.0, BASE).exists());
    // A fresh pass now sees all 21 MiB plus the fatal and retires them together.
    assert_eq!(prune(&tmp.0, next.session_id(), 1).unwrap().external, 0);
    assert!(!fatal.exists());
    assert!(!lock_path(&tmp.0, BASE).exists());
}

#[cfg(windows)]
#[test]
fn positive_clamped_segment_can_rotate_immediately() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = TempDir::new();
    drop(SessionFiles::open(&tmp.0, BASE).unwrap());
    let historical = fs::OpenOptions::new()
        .write(true)
        .share_mode(1)
        .open(segment_path(&tmp.0, BASE, 1))
        .unwrap();
    historical.set_len(25 * MIB).unwrap();
    let files = SessionFiles::open(&tmp.0, "1795845644444-441").unwrap();
    populate(&files, 5 * MIB as usize);
    files.write_event(b"next").unwrap();
    assert_eq!(lock(&files.segment).seq, 2);
    assert_eq!(tmp.size(), 25 * MIB + 4);
}

#[test]
fn reclaims_verified_orphan_marker_but_preserves_unowned_lock_file() {
    let tmp = TempDir::new();
    drop(SessionFiles::open(&tmp.0, BASE).unwrap());
    fs::remove_file(segment_path(&tmp.0, BASE, 1)).unwrap();
    let unmatched = lock_path(&tmp.0, "1795845611111-333");
    fs::write(&unmatched, b"user marker").unwrap();
    let _live = SessionFiles::open(&tmp.0, "1795845622222-444").unwrap();
    assert!(!lock_path(&tmp.0, BASE).exists());
    assert_eq!(fs::read(&unmatched).unwrap(), b"user marker");
}

#[test]
fn simultaneous_fatal_and_panic_share_the_last_256_kib() {
    let tmp = TempDir::new();
    let files = Arc::new(SessionFiles::open(&tmp.0, BASE).unwrap());
    populate(&files, 30 * MIB as usize);
    let record = vec![b'x'; MAX_SYNC];
    for _ in 0..7 {
        files.write_independent(SyncKind::Panic, &record).unwrap();
    }
    let gate = Arc::new(Barrier::new(2));
    let accepted = std::thread::scope(|scope| {
        let threads: Vec<_> = [SyncKind::Panic, SyncKind::Fatal]
            .into_iter()
            .map(|kind| {
                let (files, gate, record) = (&files, &gate, &record);
                scope.spawn(move || {
                    gate.wait();
                    files.write_independent(kind, record)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(Result::is_ok)
            .count()
    });
    assert_eq!(accepted, 1);
    assert_eq!(tmp.size(), TOTAL_LIMIT);
    assert_eq!(files.lock_budget().sync.reserved, 0);
}

#[test]
fn rotates_at_whole_record_boundary_and_reclaims_own_history() {
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    populate(&files, 30 * MIB as usize);
    let last = segment_path(&tmp.0, BASE, 3);
    assert_eq!(fs::metadata(last).unwrap().len(), SEGMENT_LIMIT);
    files.write_event(b"next record\n").unwrap();
    assert!(!segment_path(&tmp.0, BASE, 1).exists());
    assert_eq!(
        fs::read(segment_path(&tmp.0, BASE, 4)).unwrap(),
        b"next record\n"
    );
    assert!(tmp.size() <= TOTAL_LIMIT);
    files.flush().unwrap();
}

#[test]
fn sibling_lock_protects_closed_files_and_reused_start_gets_new_id() {
    let tmp = TempDir::new();
    let live = SessionFiles::open(&tmp.0, BASE).unwrap();
    populate(&live, 11 * MIB as usize);
    let live_first = segment_path(&tmp.0, BASE, 1);
    let second = SessionFiles::open(&tmp.0, BASE).unwrap();
    assert_eq!(second.session_id(), format!("{BASE}-1"));
    assert_eq!(second.lock_budget().history, 0);
    for i in 1..10 {
        let id = format!("179584561{i:04}-6789");
        let short = SessionFiles::open(&tmp.0, &id).unwrap();
        short.write_event(b"history").unwrap();
    }
    assert!(live_first.exists());
    live.write_event(b"still active").unwrap();
    assert!(
        fs::read(segment_path(&tmp.0, BASE, 2))
            .unwrap()
            .ends_with(b"still active")
    );

    let lookalike = tmp.0.join("mirage-prism-my-report-001.log");
    fs::write(&lookalike, b"mine").unwrap();
    drop(live);
    let _last = SessionFiles::open(&tmp.0, "1795845620000-999").unwrap();
    assert!(!live_first.exists());
    assert_eq!(fs::read(lookalike).unwrap(), b"mine");
}

#[test]
fn smaller_sync_record_keeps_header_and_failed_create_returns_reservation() {
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    files
        .write_independent(SyncKind::Fatal, b"first\n")
        .unwrap();
    let before = files.lock_budget().sync.total();
    assert_eq!(
        files
            .write_independent(SyncKind::Fatal, b"second\n")
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(files.lock_budget().sync.total(), before);
    let header = b"session=example build=abcdef op=read\n";
    let mut huge = header.to_vec();
    huge.resize(MAX_SYNC, b'X');
    for _ in 0..7 {
        files.write_independent(SyncKind::Panic, &huge).unwrap();
    }
    files.write_independent(SyncKind::Panic, &huge).unwrap();
    let short = fs::read(tmp.0.join(format!("mirage-prism-panic-{BASE}-8.log"))).unwrap();
    assert!(short.starts_with(header));
    assert!(short.ends_with(b"[truncated: disk budget]\n"));
    assert!(short.len() < MAX_SYNC);
}

#[cfg(windows)]
#[test]
fn undeletable_ended_file_consumes_budget_and_retry_recovers() {
    let tmp = TempDir::new();
    let old = SessionFiles::open(&tmp.0, BASE).unwrap();
    drop(old);
    let held_path = segment_path(&tmp.0, BASE, 1);
    // Denying delete-sharing simulates an ACL/reader preventing reclamation
    // without changing the temp directory's actual ACL.
    use std::os::windows::fs::OpenOptionsExt;
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(1)
        .open(&held_path)
        .unwrap();
    held.set_len(TOTAL_LIMIT + 1).unwrap();
    let files = SessionFiles::open(&tmp.0, "1795845699999-5678").unwrap();
    assert!(is_budget_error(&files.write_event(b"dropped").unwrap_err()));
    assert!(is_budget_error(
        &files
            .write_independent(SyncKind::Fatal, b"dropped")
            .unwrap_err()
    ));
    assert_eq!(tmp.size(), TOTAL_LIMIT + 1);
    drop(held);
    lock(&files.segment).last_cleanup = Instant::now() - RETRY_CLEANUP;
    files.write_event(b"recovered").unwrap();
    assert_eq!(tmp.size(), 9);
}

#[test]
fn counts_bytes_before_partial_failure_and_rejects_oversized_records() {
    struct FailAfter(usize);
    impl Write for FailAfter {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("failed"));
            }
            let n = self.0.min(b.len());
            self.0 -= n;
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut failing = FailAfter(7);
    let mut out = CountedWrite::new(&mut failing);
    assert!(out.write_all(b"too long to finish").is_err());
    assert_eq!(out.written, 7);
    let tmp = TempDir::new();
    let files = SessionFiles::open(&tmp.0, BASE).unwrap();
    assert!(files.write_event(&vec![0; MAX_EVENT + 1]).is_err());
    assert!(
        files
            .write_independent(SyncKind::Panic, &vec![0; MAX_SYNC + 1])
            .is_err()
    );
    assert_eq!(tmp.size(), 0);
}
