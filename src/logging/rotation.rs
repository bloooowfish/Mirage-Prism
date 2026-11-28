//! Session files, rolling segments and reservations shared by normal and crash writers.
mod membership;
mod retention;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use retention::{create_private_file, lock_path, prune, segment_path};

const MIB: u64 = 1024 * 1024;
const TOTAL_LIMIT: u64 = 32 * MIB;
const HISTORY_LIMIT: u64 = 20 * MIB;
const SEGMENT_LIMIT: u64 = 10 * MIB;
const SYNC_LIMIT: u64 = 2 * MIB;
const MAX_EVENT: usize = 64 * 1024;
const MAX_SYNC: usize = 256 * 1024;
const RETRY_CLEANUP: Duration = Duration::from_secs(5);
const PANIC_LOCK_WAIT: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncKind {
    Fatal,
    Panic,
}

#[derive(Debug)]
struct DiskBudgetFull;

impl fmt::Display for DiskBudgetFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("session log budget exhausted")
    }
}

impl std::error::Error for DiskBudgetFull {}

fn exhausted() -> io::Error {
    io::Error::new(io::ErrorKind::StorageFull, DiskBudgetFull)
}

pub(crate) fn is_budget_error(err: &io::Error) -> bool {
    err.get_ref().is_some_and(|e| e.is::<DiskBudgetFull>())
}

#[derive(Clone, Copy)]
enum Bucket {
    Segment,
    Sync,
}

#[derive(Default)]
struct Usage {
    committed: u64,
    reserved: u64,
}

impl Usage {
    fn total(&self) -> u64 {
        self.committed + self.reserved
    }
}

#[derive(Default)]
struct Budget {
    history: u64,
    own_history: u64,
    inventory_version: u64,
    segment: Usage,
    sync: Usage,
}

impl Budget {
    fn usage(&mut self, bucket: Bucket) -> &mut Usage {
        match bucket {
            Bucket::Segment => &mut self.segment,
            Bucket::Sync => &mut self.sync,
        }
    }

    fn available(&self, bucket: Bucket) -> u64 {
        let free = TOTAL_LIMIT.saturating_sub(self.history);
        let sync_limit = SYNC_LIMIT.min(free);
        let segment_limit = SEGMENT_LIMIT.min(free - sync_limit);
        let total_left = free.saturating_sub(self.segment.total() + self.sync.total());
        let bucket_left = match bucket {
            Bucket::Segment => segment_limit.saturating_sub(self.segment.total()),
            Bucket::Sync => sync_limit.saturating_sub(self.sync.total()),
        };
        bucket_left.min(total_left)
    }
}

struct Segment {
    file: File,
    seq: u64,
    last_cleanup: Instant,
    directory_changes: membership::DirectoryChanges,
    siblings: Vec<String>,
    inventory_dirty: bool,
}

pub(crate) struct SessionFiles {
    dir: PathBuf,
    id: String,
    segment: Mutex<Segment>,
    budget: Mutex<Budget>,
    panic_seq: AtomicU64,
    panic_written: AtomicU64,
    panic_unused: AtomicU64,
    // Drop after every data handle. Persistent marker + kernel lock distinguish
    // an ended/crashed session from a live sibling, including its closed files.
    _session_lock: File,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl SessionFiles {
    pub(crate) fn open(dir: &Path, base_id: &str) -> io::Result<Self> {
        if !retention::valid_base(base_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid session identifier",
            ));
        }
        fs::create_dir_all(dir)?;
        for collision in 0..=u64::MAX {
            let id = if collision == 0 {
                base_id.to_owned()
            } else {
                format!("{base_id}-{collision}")
            };
            // Never temporarily claim a marker for an existing, unowned file.
            if retention::has_session_files(dir, &id)? {
                continue;
            }
            let marker = lock_path(dir, &id);
            let mut session_lock = match create_private_file(&marker) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                result => result?,
            };
            let segment_path = segment_path(dir, &id, 1);
            let result = (|| {
                session_lock.lock()?;
                session_lock.write_all(retention::MARKER_SIGNATURE)?;
                create_private_file(&segment_path)
            })();
            let file = match result {
                Ok(file) => file,
                Err(e) => {
                    drop(session_lock);
                    let _ = fs::remove_file(&marker);
                    if e.kind() == io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(e);
                }
            };
            let directory_changes = membership::DirectoryChanges::new(dir);
            let inventory = match prune(dir, &id, 1) {
                Ok(inventory) => inventory,
                Err(error) => {
                    drop(file);
                    let _ = fs::remove_file(&segment_path);
                    drop(session_lock);
                    let _ = fs::remove_file(marker);
                    return Err(error);
                }
            };
            return Ok(Self {
                dir: dir.to_owned(),
                id,
                segment: Mutex::new(Segment {
                    file,
                    seq: 1,
                    last_cleanup: Instant::now(),
                    directory_changes,
                    siblings: inventory.siblings,
                    inventory_dirty: false,
                }),
                budget: Mutex::new(Budget {
                    history: inventory.external.saturating_add(inventory.own),
                    own_history: inventory.own,
                    ..Default::default()
                }),
                panic_seq: AtomicU64::new(0),
                panic_written: AtomicU64::new(0),
                panic_unused: AtomicU64::new(0),
                _session_lock: session_lock,
            });
        }
        Err(io::Error::other("no unique session identifier"))
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.id
    }

    pub(crate) fn write_event(&self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > MAX_EVENT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "oversize session event",
            ));
        }
        let mut seg = lock(&self.segment);
        if seg.inventory_dirty
            || seg.directory_changes.changed()
            || retention::sibling_ended(&self.dir, &seg.siblings)
        {
            self.recount(&mut seg)?;
        }
        let len = bytes.len() as u64;
        if !self.reserve_event(len) {
            self.make_room(&mut seg, len)?;
            if !self.reserve_event(len) {
                return Err(exhausted());
            }
        }
        let mut writer = CountedWrite::new(&mut seg.file);
        let result = writer.write_all(bytes);
        self.settle(Bucket::Segment, len, writer.written);
        result
    }

    fn reserve_event(&self, len: u64) -> bool {
        let mut budget = self.lock_budget();
        if len > budget.available(Bucket::Segment) {
            return false;
        }
        budget.segment.reserved += len;
        true
    }

    fn make_room(&self, seg: &mut Segment, len: u64) -> io::Result<()> {
        let (written, blocked_by_history) = {
            let budget = self.lock_budget();
            (budget.segment.committed, budget.history > HISTORY_LIMIT)
        };
        if blocked_by_history && written == 0 {
            // With no segment bytes to reclaim, throttle retries of locked
            // history. A full, nonempty clamped segment can be rotated now.
            if seg.last_cleanup.elapsed() < RETRY_CLEANUP {
                return Err(exhausted());
            }
            self.recount(seg)?;
            if len <= self.lock_budget().available(Bucket::Segment) {
                return Ok(());
            }
        }
        if written == 0 {
            return Err(exhausted());
        }
        let next = seg
            .seq
            .checked_add(1)
            .ok_or_else(|| io::Error::other("segment sequence exhausted"))?;
        seg.file.flush()?;
        let file = create_private_file(&segment_path(&self.dir, &self.id, next))?;
        seg.file = file;
        seg.seq = next;
        {
            let mut budget = self.lock_budget();
            budget.history = budget.history.saturating_add(budget.segment.committed);
            budget.own_history = budget.own_history.saturating_add(budget.segment.committed);
            budget.segment.committed = 0;
        }
        self.recount(seg)
    }

    fn recount(&self, seg: &mut Segment) -> io::Result<()> {
        seg.last_cleanup = Instant::now();
        // The notification may already be re-armed. If scanning fails, the
        // next write must not spend a stale allowance based on the old group.
        seg.inventory_dirty = true;
        let inventory = prune(&self.dir, &self.id, seg.seq)?;
        seg.siblings = inventory.siblings;
        seg.inventory_dirty = false;
        let mut budget = self.lock_budget();
        budget.own_history = inventory.own;
        budget.history = inventory.external.saturating_add(inventory.own);
        budget.inventory_version = budget.inventory_version.wrapping_add(1);
        Ok(())
    }

    pub(crate) fn flush(&self) -> io::Result<()> {
        // The session worker calls this at orderly shutdown, including when no
        // regular event followed the departure of an overlapping instance.
        let mut seg = lock(&self.segment);
        let result = seg.file.flush();
        let cleanup = self.recount(&mut seg);
        result.and(cleanup)
    }

    fn sync_budget(
        &self,
        kind: SyncKind,
        remaining: &mut Duration,
        on_contention: &mut impl FnMut(),
    ) -> io::Result<MutexGuard<'_, Budget>> {
        if kind == SyncKind::Fatal {
            return Ok(self.lock_budget());
        }
        let start = Instant::now();
        let mut budget = loop {
            match self.budget.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) if start.elapsed() < *remaining => on_contention(),
                Err(TryLockError::WouldBlock) => return Err(io::ErrorKind::WouldBlock.into()),
            }
        };
        *remaining = remaining.saturating_sub(start.elapsed());
        self.apply_panic_settlements(&mut budget);
        Ok(budget)
    }

    fn lock_budget(&self) -> MutexGuard<'_, Budget> {
        let mut budget = lock(&self.budget);
        self.apply_panic_settlements(&mut budget);
        budget
    }

    fn apply_panic_settlements(&self, budget: &mut Budget) {
        // Both parts release disjoint ranges of the initial reservation. It
        // remains charged until each part is observed, even across two drains.
        let written = self.panic_written.swap(0, Ordering::AcqRel);
        let unused = self.panic_unused.swap(0, Ordering::AcqRel);
        budget.sync.reserved -= written + unused;
        budget.sync.committed += written;
    }

    pub(crate) fn write_independent(&self, kind: SyncKind, bytes: &[u8]) -> io::Result<()> {
        self.write_independent_with(kind, bytes, create_private_file, std::thread::yield_now)
    }

    fn write_independent_with<F: DurableWrite>(
        &self,
        kind: SyncKind,
        bytes: &[u8],
        create: impl FnOnce(&Path) -> io::Result<F>,
        mut on_contention: impl FnMut(),
    ) -> io::Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_SYNC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid independent record length",
            ));
        }
        let shortened = compact_record(bytes);
        // Share the short retry window across both acquisitions. Time spent
        // in the directory scan is independent and never holds the mutex.
        let mut remaining = PANIC_LOCK_WAIT;
        // This rare synchronous path must work if the ordinary segment mutex
        // or writer is stuck. Inspect ended external sessions independently;
        // only the worker retires/deletes segments from our current session.
        let (own_history, version) = {
            let budget = self.sync_budget(kind, &mut remaining, &mut on_contention)?;
            (budget.own_history, budget.inventory_version)
        };
        let external = retention::History::discover(&self.dir, &self.id)?
            .prune_to(
                &self.dir,
                &self.id,
                0,
                HISTORY_LIMIT.saturating_sub(own_history),
            )?
            .external;
        let chosen = {
            let mut budget = self.sync_budget(kind, &mut remaining, &mut on_contention)?;
            let fresh = budget.own_history.saturating_add(external);
            budget.history = if budget.inventory_version == version {
                fresh
            } else {
                budget.history.max(fresh)
            };
            budget.inventory_version = budget.inventory_version.wrapping_add(1);
            let available = budget.available(Bucket::Sync);
            let record = if bytes.len() as u64 <= available {
                bytes
            } else {
                shortened
                    .as_deref()
                    .filter(|b| b.len() as u64 <= available)
                    .ok_or_else(exhausted)?
            };
            budget.sync.reserved += record.len() as u64;
            record
        };
        let name = match kind {
            SyncKind::Fatal => format!("mirage-prism-fatal-{}.log", self.id),
            SyncKind::Panic => {
                let seq = self.panic_seq.fetch_add(1, Ordering::Relaxed) + 1;
                format!("mirage-prism-panic-{}-{seq}.log", self.id)
            }
        };
        let mut written = 0;
        let result = (|| {
            let mut file = create(&self.dir.join(name))?;
            let mut writer = CountedWrite::new(&mut file);
            let write_result = writer.write_all(chosen);
            written = writer.written;
            write_result?;
            file.sync_record()
        })();
        let reserved = chosen.len() as u64;
        if kind == SyncKind::Panic {
            // A hook cannot wait for another thread at settlement, either.
            self.panic_written.fetch_add(written, Ordering::Release);
            self.panic_unused
                .fetch_add(reserved - written, Ordering::Release);
        } else {
            self.settle(Bucket::Sync, reserved, written);
        }
        result
    }

    fn settle(&self, bucket: Bucket, reserved: u64, written: u64) {
        let mut budget = self.lock_budget();
        let usage = budget.usage(bucket);
        usage.reserved -= reserved;
        usage.committed += written;
    }
}

trait DurableWrite: Write {
    fn sync_record(&self) -> io::Result<()>;
}

impl DurableWrite for File {
    fn sync_record(&self) -> io::Result<()> {
        self.sync_data()
    }
}

fn compact_record(bytes: &[u8]) -> Option<Vec<u8>> {
    const NOTICE: &[u8] = b"[truncated: disk budget]\n";
    let end = bytes.iter().position(|b| *b == b'\n')? + 1;
    if end == 1 || end + NOTICE.len() >= bytes.len() {
        return None;
    }
    let mut compact = bytes[..end].to_vec();
    compact.extend_from_slice(NOTICE);
    Some(compact)
}

// File::write reports the number of bytes accepted. On error that write
// accepts zero; preceding successful partial writes remain accounted for.
struct CountedWrite<'a, W> {
    inner: &'a mut W,
    written: u64,
}

impl<'a, W: Write> CountedWrite<'a, W> {
    fn new(inner: &'a mut W) -> Self {
        Self { inner, written: 0 }
    }
}

impl<W: Write> Write for CountedWrite<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests;
