use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const RETRY_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(crate) enum SceneRecovery {
    Rebuild { started: Instant, due: Instant },
    ReplaceDevice(DeviceIncident),
}

#[derive(Clone, Copy)]
pub(crate) struct DeviceIncident {
    pub id: u64,
    pub source: &'static str,
    pub started: Instant,
    pub due: Instant,
    pub attempts: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct DeviceLoss {
    pub source: &'static str,
    pub trigger_hresult: Option<i32>,
    pub removed_reason: Option<i32>,
}

impl DeviceLoss {
    pub fn during(source: &'static str) -> Self {
        Self {
            source,
            trigger_hresult: None,
            removed_reason: None,
        }
    }
}

impl SceneRecovery {
    /// Start an incident once, including escalation from a scene rebuild. Repeated reports
    /// before recovery retain the original trigger, retry deadline and attempt count.
    pub fn schedule_device(
        slot: &mut Option<Self>,
        loss: DeviceLoss,
        now: Instant,
        due: Instant,
    ) -> Option<DeviceIncident> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        if matches!(slot, Some(Self::ReplaceDevice(_))) {
            return None;
        }
        let incident = DeviceIncident {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            source: loss.source,
            started: now,
            due,
            attempts: 0,
        };
        *slot = Some(Self::ReplaceDevice(incident));
        Some(incident)
    }

    pub fn schedule_rebuild(slot: &mut Option<Self>, now: Instant, due: Instant) -> bool {
        match slot {
            Some(Self::Rebuild { due: next, .. }) => {
                *next = due;
                false
            }
            Some(Self::ReplaceDevice(_)) => false,
            None => {
                *slot = Some(Self::Rebuild { started: now, due });
                true
            }
        }
    }
}

impl DeviceIncident {
    pub fn attempt(&mut self, now: Instant) -> bool {
        if now < self.due {
            return false;
        }
        self.attempts = self.attempts.saturating_add(1);
        self.due = now + RETRY_INTERVAL;
        true
    }

    pub fn log_failed_attempt(&self) -> bool {
        matches!(self.attempts, 1 | 2 | 5)
            || (self.attempts >= 10 && self.attempts.is_multiple_of(10))
    }
}
