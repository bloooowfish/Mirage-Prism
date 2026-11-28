use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::HISTORY_LIMIT;

const PREFIX: &str = "mirage-prism-";
const MAX_SESSIONS: usize = 7;
pub(super) const MARKER_SIGNATURE: &[u8] = b"Mirage Prism log session v1\n";

pub(super) fn valid_base(id: &str) -> bool {
    id.split_once('-').is_some_and(|(millis, pid)| {
        millis.len() == 13 && millis.bytes().all(|c| c.is_ascii_digit()) && decimal(pid)
    })
}

fn decimal(n: &str) -> bool {
    !n.is_empty()
        && !n.starts_with('0')
        && n.bytes().all(|c| c.is_ascii_digit())
        && n.parse::<u64>().is_ok()
}

fn valid_session(id: &str) -> bool {
    valid_base(id)
        || id
            .rsplit_once('-')
            .is_some_and(|(base, suffix)| valid_base(base) && decimal(suffix))
}

#[derive(Clone, Copy)]
enum LogFile {
    Segment(u64),
    Independent,
}

fn parse(name: &str) -> Option<(&str, LogFile)> {
    let stem = name.strip_prefix(PREFIX)?.strip_suffix(".log")?;
    if let Some(id) = stem.strip_prefix("fatal-") {
        return valid_session(id).then_some((id, LogFile::Independent));
    }
    if let Some(panic) = stem.strip_prefix("panic-") {
        let (id, seq) = panic.rsplit_once('-')?;
        return (valid_session(id) && decimal(seq)).then_some((id, LogFile::Independent));
    }
    let (id, seq) = stem.rsplit_once('-')?;
    let n = seq.parse::<u64>().ok()?;
    (valid_session(id) && n > 0 && format!("{n:03}") == seq).then_some((id, LogFile::Segment(n)))
}

fn marker_id(name: &str) -> Option<&str> {
    let id = name.strip_prefix(PREFIX)?.strip_suffix(".lock")?;
    valid_session(id).then_some(id)
}

pub(super) fn has_session_files(dir: &Path, id: &str) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        if entry?
            .file_name()
            .to_str()
            .and_then(parse)
            .is_some_and(|(owner, _)| owner == id)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn lock_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{PREFIX}{id}.lock"))
}

pub(super) fn segment_path(dir: &Path, id: &str, n: u64) -> PathBuf {
    dir.join(format!("{PREFIX}{id}-{n:03}.log"))
}

pub(super) fn create_private_file(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1); // FILE_SHARE_READ
    }
    opts.open(path)
}

fn regular(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            // FILE_ATTRIBUTE_REPARSE_POINT
            return false;
        }
    }
    metadata.file_type().is_file()
}

enum Owner {
    Active,
    Ended(File),
    Unmanaged,
    Inaccessible,
}

fn owner(dir: &Path, id: &str) -> Owner {
    let marker = lock_path(dir, id);
    match fs::symlink_metadata(&marker) {
        Ok(md) if !regular(&md) => return Owner::Unmanaged,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Owner::Unmanaged,
        Err(_) => return Owner::Inaccessible,
        Ok(_) => {}
    }
    let mut probe = OpenOptions::new();
    probe.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // An ended marker must not be replaced while its data is being pruned.
        // Permit the live owner's read/write access during the lock probe.
        probe.share_mode(3); // FILE_SHARE_READ | FILE_SHARE_WRITE
    }
    let Ok(mut file) = probe.open(marker) else {
        return Owner::Inaccessible;
    };
    match file.try_lock_shared() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Owner::Active,
        Err(TryLockError::Error(_)) => return Owner::Inaccessible,
    }
    let Ok(md) = file.metadata() else {
        return Owner::Inaccessible;
    };
    if md.len() != MARKER_SIGNATURE.len() as u64 {
        return Owner::Unmanaged;
    }
    let mut signature = [0; MARKER_SIGNATURE.len()];
    match file.read_exact(&mut signature) {
        Ok(()) if signature == MARKER_SIGNATURE => Owner::Ended(file),
        Ok(()) => Owner::Unmanaged,
        Err(_) => Owner::Inaccessible,
    }
}

struct Entry {
    path: PathBuf,
    size: u64,
    seq: u64,
}

#[derive(Default)]
struct Group {
    entries: Vec<Entry>,
    ended_marker: Option<File>,
}

// A marker stays with an ended session so later runs can distinguish its files
// from lookalikes. The exclusive file lock disappears automatically on a crash.
pub(super) fn prune(dir: &Path, own_id: &str, active_seq: u64) -> io::Result<Inventory> {
    let history = History::discover(dir, own_id)?;
    history.prune_snapshot(dir, own_id, active_seq)
}

pub(super) struct Inventory {
    pub(super) external: u64,
    pub(super) own: u64,
    pub(super) siblings: Vec<String>,
}

pub(super) struct History {
    groups: BTreeMap<String, Group>,
    siblings: Vec<String>,
}

pub(super) fn sibling_ended(dir: &Path, siblings: &[String]) -> bool {
    siblings
        .iter()
        .any(|id| !matches!(owner(dir, id), Owner::Active))
}

impl History {
    pub(super) fn discover(dir: &Path, own_id: &str) -> io::Result<Self> {
        let mut groups = BTreeMap::new();
        let mut siblings = Vec::new();
        // Classify sessions BEFORE enumerating their data. A sibling may append
        // its final diagnostic and exit during discovery. Skip the whole live
        // session, or observe every final file after its lifetime lock is gone.
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let Some(id) = name.to_str().and_then(marker_id) else {
                continue;
            };
            let ended_marker = if id == own_id {
                None
            } else {
                match owner(dir, id) {
                    Owner::Ended(marker) => Some(marker),
                    Owner::Active => {
                        siblings.push(id.to_owned());
                        continue;
                    }
                    Owner::Unmanaged => continue,
                    Owner::Inaccessible => None,
                }
            };
            groups.insert(
                id.to_owned(),
                Group {
                    entries: Vec::new(),
                    ended_marker,
                },
            );
        }
        Ok(Self { groups, siblings })
    }

    pub(super) fn prune_snapshot(
        self,
        dir: &Path,
        own_id: &str,
        active_seq: u64,
    ) -> io::Result<Inventory> {
        self.prune_to(dir, own_id, active_seq, HISTORY_LIMIT)
    }

    pub(super) fn prune_to(
        self,
        dir: &Path,
        own_id: &str,
        active_seq: u64,
        limit: u64,
    ) -> io::Result<Inventory> {
        let mut groups = self.groups;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some((id, kind)) = name.to_str().and_then(parse) else {
                continue;
            };
            let Some(group) = groups.get_mut(id) else {
                continue;
            };
            if id == own_id && !matches!(kind, LogFile::Segment(n) if n < active_seq) {
                continue;
            }
            let md = match fs::symlink_metadata(entry.path()) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            if !regular(&md) {
                continue;
            }
            let seq = match kind {
                LogFile::Segment(n) => n,
                LogFile::Independent => 0,
            };
            group.entries.push(Entry {
                path: entry.path(),
                size: md.len(),
                seq,
            });
        }
        let own = groups.remove(own_id).unwrap_or_default();
        groups.retain(|id, group| {
            if !group.entries.is_empty() {
                return true;
            }
            if group.ended_marker.take().is_some() {
                let _ = fs::remove_file(lock_path(dir, id));
            }
            false
        });
        let mut inactive = groups
            .values()
            .chain(std::iter::once(&own))
            .flat_map(|g| &g.entries)
            .fold(0u64, |sum, e| sum.saturating_add(e.size));
        let mut sessions = groups.len() + 1;
        for (id, group) in groups {
            if sessions <= MAX_SESSIONS && inactive <= limit {
                break;
            }
            if group.ended_marker.is_none() {
                continue;
            }
            let mut emptied = true;
            for entry in group.entries {
                emptied &= remove_counted(&entry, &mut inactive);
            }
            if emptied {
                sessions -= 1;
                drop(group.ended_marker);
                // No session ever claims an existing marker. This is the last step
                // after all of its data has gone; a concurrent cleaner may win.
                let _ = fs::remove_file(lock_path(dir, &id));
            }
        }
        let mut own_files = own.entries;
        let own_total = own_files
            .iter()
            .fold(0u64, |sum, e| sum.saturating_add(e.size));
        let external = inactive.saturating_sub(own_total);
        own_files.sort_by_key(|e| e.seq);
        for entry in own_files {
            if inactive <= limit {
                break;
            }
            remove_counted(&entry, &mut inactive);
        }
        Ok(Inventory {
            own: inactive.saturating_sub(external),
            external,
            siblings: self.siblings,
        })
    }
}

fn remove_counted(entry: &Entry, remaining: &mut u64) -> bool {
    // Recheck the kind before deletion; never follow a reparse point.
    if fs::symlink_metadata(&entry.path).is_ok_and(|md| !regular(&md)) {
        return false;
    }
    match fs::remove_file(&entry.path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    *remaining = remaining.saturating_sub(entry.size);
    true
}
