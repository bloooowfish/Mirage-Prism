//! Status toast scheduling (pure; no Win32/D3D11).
//!
//! Rules:
//! - An info toast replaces a showing info toast immediately (rapid status
//!   updates such as "Eorzea time changed" never lag behind).
//! - A warning replaces a showing info toast, but never the other way round:
//!   info and warnings that arrive while a warning is up wait in line, so a
//!   failure is not wiped out by the routine message that follows it.
//! - Identical queued messages are collapsed and the line is capped.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) const TOAST_TTL: Duration = Duration::from_secs(4);
pub(crate) const TOAST_WARNING_TTL: Duration = Duration::from_secs(7);
/// Toasts kept waiting behind the one on screen.
const MAX_WAITING: usize = 3;

#[derive(Clone, Debug)]
struct ToastEntry {
    message: String,
    is_warning: bool,
    /// Earliest moment this entry may start showing.
    ready_at: Instant,
}

impl ToastEntry {
    fn ttl(&self) -> Duration {
        if self.is_warning {
            TOAST_WARNING_TTL
        } else {
            TOAST_TTL
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ToastQueue {
    entries: VecDeque<ToastEntry>,
}

impl ToastQueue {
    /// Index, start and end time of the entry on screen at `now`. Entries
    /// show one after another, each starting when the previous one ends.
    fn current(&self, now: Instant) -> Option<(usize, Instant, Instant)> {
        let mut prev_end: Option<Instant> = None;
        for (idx, entry) in self.entries.iter().enumerate() {
            let start = prev_end.map_or(entry.ready_at, |end| end.max(entry.ready_at));
            let end = start + entry.ttl();
            if now < start {
                return None;
            }
            if now < end {
                return Some((idx, start, end));
            }
            prev_end = Some(end);
        }
        None
    }

    /// Drops everything that already finished showing; the entry on screen
    /// becomes the front of the queue.
    fn prune(&mut self, now: Instant) {
        match self.current(now) {
            Some((idx, start, _)) => {
                self.entries.drain(..idx);
                // Pin its real start so it keeps its full display time once
                // the entries it waited behind are gone.
                if let Some(front) = self.entries.front_mut() {
                    front.ready_at = start;
                }
            }
            None => self.entries.clear(),
        }
    }

    pub(crate) fn push(&mut self, message: String, is_warning: bool, now: Instant) {
        self.prune(now);
        let entry = ToastEntry {
            message,
            is_warning,
            ready_at: now,
        };
        let Some(front) = self.entries.front_mut() else {
            self.entries.push_back(entry);
            return;
        };
        if !front.is_warning {
            // Info on screen: anything new takes its place right away.
            *front = entry;
            return;
        }
        if self
            .entries
            .iter()
            .any(|e| e.message == entry.message && e.is_warning == entry.is_warning)
        {
            return;
        }
        if self.entries.len() > MAX_WAITING {
            // Keep the one on screen; make room by dropping the oldest waiter.
            self.entries.remove(1);
        }
        self.entries.push_back(entry);
    }

    /// Message on screen at `now` and whether it is a warning.
    pub(crate) fn active(&self, now: Instant) -> Option<(&str, bool)> {
        let (idx, _, _) = self.current(now)?;
        let entry = &self.entries[idx];
        Some((entry.message.as_str(), entry.is_warning))
    }

    /// Time until the toast on screen changes (ends or hands over).
    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        let (_, _, end) = self.current(now)?;
        Some(end - now).filter(|d| !d.is_zero())
    }

    /// Closes the toast on screen; the next waiting one shows immediately.
    pub(crate) fn dismiss(&mut self, now: Instant) {
        self.prune(now);
        self.entries.pop_front();
        if let Some(next) = self.entries.front_mut() {
            next.ready_at = now;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}
