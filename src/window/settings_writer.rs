use std::time::{Duration, Instant};

use anyhow::Result;

use crate::settings::AppSettings;

const DEBOUNCE: Duration = Duration::from_millis(300);

pub(crate) struct SettingsWriter {
    saved: Option<AppSettings>,
    dirty_since: Option<Instant>,
    retry_after: Option<Instant>,
}

impl SettingsWriter {
    pub(crate) fn new(settings: &AppSettings, migration_pending: bool) -> Self {
        Self {
            saved: (!migration_pending).then(|| settings.clone()),
            dirty_since: None,
            retry_after: None,
        }
    }

    pub(super) fn retry_pending(&self) -> bool {
        self.retry_after.is_some()
    }

    pub(super) fn has_dirty_pending(&self) -> bool {
        self.dirty_since.is_some()
    }

    /// A background write of the last flushed snapshot failed: forget it and retry after 2 s.
    pub(super) fn mark_write_failed(&mut self, now: Instant) {
        self.saved = None;
        self.dirty_since.get_or_insert(now);
        self.retry_after = Some(now + Duration::from_secs(2));
    }

    pub(crate) fn flush(
        &mut self,
        settings: &AppSettings,
        now: Instant,
        immediate: bool,
        closing: bool,
        write: impl FnOnce(&AppSettings) -> Result<()>,
    ) -> Result<()> {
        if self.saved.as_ref() == Some(settings) {
            self.dirty_since = None;
            self.retry_after = None;
            return Ok(());
        }
        let dirty_since = *self.dirty_since.get_or_insert(now);
        if !closing
            && (self.retry_after.is_some_and(|due| now < due)
                || (!immediate && now.duration_since(dirty_since) < DEBOUNCE))
        {
            return Ok(());
        }
        if let Err(error) = write(settings) {
            self.retry_after = Some(now + Duration::from_secs(2));
            return Err(error);
        }
        self.saved = Some(settings.clone());
        self.dirty_since = None;
        self.retry_after = None;
        Ok(())
    }
}
