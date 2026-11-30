use std::collections::{HashMap, VecDeque};

/// Coalesces later edits in place so a constantly moving light cannot jump the queue,
/// while serving urgent bakes (new/resized/moved lights) ahead of dynamic-caster refreshes.
#[derive(Default)]
pub(super) struct RefreshQueue {
    urgent: VecDeque<(usize, u64)>,
    deferred: VecDeque<(usize, u64)>,
    baked: HashMap<usize, u64>,
}

impl RefreshQueue {
    pub(super) fn request(&mut self, slot: usize, revision: u64) {
        if let Some(work) = self.urgent.iter_mut().find(|(id, _)| *id == slot) {
            work.1 = revision;
            return;
        }
        if let Some(index) = self.deferred.iter().position(|(id, _)| *id == slot) {
            self.deferred.remove(index);
            self.urgent.push_back((slot, revision));
        } else if self.baked.get(&slot) != Some(&revision) {
            self.urgent.push_back((slot, revision));
        }
    }

    pub(super) fn request_deferred(&mut self, slot: usize, revision: u64) {
        if let Some(work) = self.urgent.iter_mut().find(|(id, _)| *id == slot) {
            work.1 = revision;
        } else if let Some(work) = self.deferred.iter_mut().find(|(id, _)| *id == slot) {
            work.1 = revision;
        } else if self.baked.get(&slot) != Some(&revision) {
            self.deferred.push_back((slot, revision));
        }
    }

    pub(super) fn cancel(&mut self, slot: usize) {
        self.urgent.retain(|(id, _)| *id != slot);
        self.deferred.retain(|(id, _)| *id != slot);
        self.baked.remove(&slot);
    }

    pub(super) fn next(&self) -> Option<(usize, u64)> {
        self.urgent
            .front()
            .copied()
            .or_else(|| self.deferred.front().copied())
    }

    /// Call only after every face for this slot has been submitted successfully.
    pub(super) fn completed(&mut self, slot: usize, revision: u64) {
        debug_assert_eq!(self.next(), Some((slot, revision)));
        if self.urgent.front() == Some(&(slot, revision)) {
            self.urgent.pop_front();
        } else {
            self.deferred.pop_front();
        }
        self.baked.insert(slot, revision);
    }
}

#[cfg(test)]
mod tests {
    use super::RefreshQueue;

    fn step(queue: &mut RefreshQueue, budget: usize) -> Vec<(usize, u64)> {
        let mut done = Vec::new();
        while done.len() < budget {
            let Some((id, version)) = queue.next() else {
                break;
            };
            queue.completed(id, version);
            done.push((id, version));
        }
        done
    }

    impl crate::tests::logic::core_regressions::ShadowQueue {
        pub(crate) fn paused_shadow_work_completes_and_stays_idle() {
            let mut queue = RefreshQueue::default();
            for expected in [2, 1, 0, 0].into_iter().chain([0; 120]) {
                for id in 0..3 {
                    queue.request(id, 7);
                }
                assert_eq!(step(&mut queue, 2).len(), expected);
            }
        }
        pub(crate) fn newest_pose_keeps_its_place_and_failed_work_can_retry() {
            let mut queue = RefreshQueue::default();
            for id in 0..3 {
                queue.request(id, 7);
            }
            assert_eq!(step(&mut queue, 2), [(0, 7), (1, 7)]);
            for id in 0..3 {
                queue.request(id, 8);
            }
            let failed = queue.next();
            assert_eq!(failed, Some((2, 8)));
            assert_eq!(step(&mut queue, 2), [(2, 8), (0, 8)]);
            assert_eq!(step(&mut queue, 2), [(1, 8)]);
        }
        pub(crate) fn urgent_bakes_preempt_and_promote_deferred_caster_refreshes() {
            let mut queue = RefreshQueue::default();
            for id in 0..4 {
                queue.request_deferred(id, 1);
            }
            // A newly admitted or resized slot preempts queued caster_dirty refreshes,
            // and promoting an already-deferred slot moves it into the urgent lane.
            queue.request(5, 1);
            queue.request_deferred(5, 2); // Must not demote an urgent entry.
            queue.request(2, 2);
            assert_eq!(step(&mut queue, 2), [(5, 2), (2, 2)]);
            assert_eq!(step(&mut queue, 2), [(0, 1), (1, 1)]);
            assert_eq!(step(&mut queue, 2), [(3, 1)]);
            assert_eq!(queue.next(), None);
        }
    }
}
