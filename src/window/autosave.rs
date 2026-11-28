use anyhow::Result;
use std::time::{Duration, Instant};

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
    pub(crate) fn reset(&mut self, rev: u64) {
        *self = Self {
            last_seen_rev: rev,
            last_saved_rev: Some(rev),
            ..Default::default()
        };
    }

    pub(crate) fn tick(
        &mut self,
        now: Instant,
        rev: u64,
        dirty: bool,
        gesture_active: bool,
        write: impl FnOnce() -> Result<()>,
    ) -> Option<AutosaveEvent> {
        if !dirty {
            self.reset(rev);
            return None;
        }
        if gesture_active {
            return None;
        }
        if rev != self.last_seen_rev {
            self.last_seen_rev = rev;
            self.last_edit_at = Some(now);
            self.first_dirty_at.get_or_insert(now);
        }
        if self.last_saved_rev == Some(rev) {
            return None;
        }
        let due = match self.next_retry_at {
            Some(next) => now >= next,
            None => {
                self.last_edit_at
                    .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(30))
                    || self
                        .first_dirty_at
                        .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(60))
            }
        };
        if !due {
            return None;
        }
        if let Err(err) = write() {
            self.failures = self.failures.saturating_add(1);
            let delay = match self.failures {
                1 => 5,
                2 => 15,
                3 => 30,
                _ => 60,
            };
            self.next_retry_at = Some(now + Duration::from_secs(delay));
            return (self.failures == 1)
                .then(|| AutosaveEvent::Failed(crate::logging::error_kind(&err)));
        }
        let failures = self.failures;
        self.reset(rev);
        (failures > 0).then_some(AutosaveEvent::Recovered {
            failures,
            suppressed: failures.saturating_sub(1),
        })
    }
}
