use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::{Result, bail};

use super::{MAX_UNDO_DEPTH, MERGE_WINDOW_MS};
use crate::editor::command::EditTransaction;
use crate::editor::selection::SelectionSnapshot;
use crate::housing_scene::ids::ZoneScope;

fn index(scope: ZoneScope) -> usize {
    match scope {
        ZoneScope::Interior => 0,
        ZoneScope::Exterior => 1,
    }
}

fn other(scope: ZoneScope) -> ZoneScope {
    match scope {
        ZoneScope::Interior => ZoneScope::Exterior,
        ZoneScope::Exterior => ZoneScope::Interior,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undo,
    Redo,
}

impl Direction {
    fn name(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Recorded {
    pub edit: EditTransaction,
    before: [u64; 2],
    after: u64,
    shared: bool,
}

#[derive(Clone, Debug)]
struct ScopeStack {
    undo: VecDeque<Arc<Recorded>>,
    redo: Vec<Arc<Recorded>>,
    current: u64,
    saved: Option<u64>,
}

impl Default for ScopeStack {
    fn default() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            current: 0,
            saved: Some(0),
        }
    }
}

impl ScopeStack {
    fn top(&self, direction: Direction) -> Option<&Arc<Recorded>> {
        match direction {
            Direction::Undo => self.undo.back(),
            Direction::Redo => self.redo.last(),
        }
    }

    fn finish(&mut self, direction: Direction, lane: usize, entry: &Arc<Recorded>) {
        match direction {
            Direction::Undo => {
                self.undo.pop_back();
                self.current = entry.before[lane];
                self.redo.push(Arc::clone(entry));
            }
            Direction::Redo => {
                self.redo.pop();
                self.current = entry.after;
                self.undo.push_back(Arc::clone(entry));
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Timelines {
    lanes: [ScopeStack; 2],
    next_sequence: u64,
}

impl Timelines {
    pub fn mark_saved(&mut self) {
        for lane in &mut self.lanes {
            lane.saved = Some(lane.current);
        }
    }

    pub fn forget_saved(&mut self) {
        for lane in &mut self.lanes {
            lane.saved = None;
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.lanes
            .iter()
            .any(|lane| lane.saved != Some(lane.current))
    }

    pub fn label(&self, scope: ZoneScope, direction: Direction) -> Option<&str> {
        self.lanes[index(scope)]
            .top(direction)
            .map(|entry| entry.edit.label.as_str())
    }

    pub fn labels(&self, scope: ZoneScope, direction: Direction, max: usize) -> Vec<&str> {
        let lane = &self.lanes[index(scope)];
        match direction {
            Direction::Undo => lane
                .undo
                .iter()
                .rev()
                .take(max)
                .map(|entry| entry.edit.label.as_str())
                .collect(),
            Direction::Redo => lane
                .redo
                .iter()
                .rev()
                .take(max)
                .map(|entry| entry.edit.label.as_str())
                .collect(),
        }
    }

    pub fn next(&self, scope: ZoneScope, direction: Direction) -> Result<Option<Arc<Recorded>>> {
        let Some(entry) = self.lanes[index(scope)].top(direction) else {
            return Ok(None);
        };
        let sibling = other(scope);
        if entry.shared {
            let top = self.lanes[index(sibling)].top(direction);
            if top.is_none_or(|op| op.after != entry.after) {
                let blocker = top.map_or("another edit", |op| op.edit.label.as_str());
                bail!(
                    "{} '{blocker}' in {sibling:?} before '{}'",
                    direction.name(),
                    entry.edit.label
                );
            }
        }
        Ok(Some(Arc::clone(entry)))
    }

    pub fn finish(&mut self, scope: ZoneScope, direction: Direction, entry: &Arc<Recorded>) {
        for (lane_index, lane) in self.lanes.iter_mut().enumerate() {
            if entry.shared || lane_index == index(scope) {
                lane.finish(direction, lane_index, entry);
            }
        }
    }

    pub fn update_selection(&mut self, scope: ZoneScope, selection: SelectionSnapshot) {
        let active = index(scope);
        if let Some(last) = self.lanes[active].undo.back_mut() {
            let edit = Arc::make_mut(last);
            edit.edit.selection_after = selection;
            if edit.shared {
                let updated = Arc::clone(last);
                if let Some(other) = self.lanes[index(other(scope))].undo.back_mut()
                    && other.after == updated.after
                {
                    *other = updated;
                }
            }
        }
    }

    pub fn record(&mut self, scope: ZoneScope, edit: EditTransaction) {
        let shared = edit.forward.iter().any(|op| !op.is_local_to(scope));
        self.discard_redo(scope, shared);
        if self.mergeable(scope, &edit, shared) {
            self.merge(scope, edit, shared);
            return;
        }
        self.next_sequence = self.next_sequence.wrapping_add(1);
        let record = Arc::new(Recorded {
            edit,
            before: [self.lanes[0].current, self.lanes[1].current],
            after: self.next_sequence,
            shared,
        });
        for i in 0..2 {
            if shared || i == index(scope) {
                self.push(i, Arc::clone(&record));
            }
        }
    }

    fn discard_redo(&mut self, scope: ZoneScope, shared: bool) {
        let i = index(scope);
        // A new edit branches away from every discarded shared redo and its dependants.
        let barrier = self.lanes[i]
            .redo
            .iter()
            .rev()
            .find(|r| r.shared)
            .map(|r| r.after);
        self.lanes[i].redo.clear();
        let sibling = &mut self.lanes[index(other(scope))];
        if shared {
            sibling.redo.clear();
        } else if let Some(cutoff) = barrier {
            sibling.redo.retain(|r| r.after < cutoff);
        }
    }

    fn mergeable(&self, scope: ZoneScope, edit: &EditTransaction, shared: bool) -> bool {
        let lane = &self.lanes[index(scope)];
        let Some(last) = lane.undo.back() else {
            return false;
        };
        edit.merge_key.is_some()
            && last.edit.merge_key == edit.merge_key
            && last.shared == shared
            && edit.timestamp_ms.saturating_sub(last.edit.timestamp_ms) <= MERGE_WINDOW_MS
            && lane.saved != Some(last.after)
            && (!shared
                || self.lanes[index(other(scope))]
                    .undo
                    .back()
                    .is_some_and(|r| r.after == last.after))
    }

    fn merge(&mut self, scope: ZoneScope, edit: EditTransaction, shared: bool) {
        let last = self.lanes[index(scope)]
            .undo
            .back_mut()
            .expect("mergeable undo entry");
        let tx = &mut Arc::make_mut(last).edit;
        tx.timestamp_ms = edit.timestamp_ms;
        tx.forward.extend(edit.forward);
        let mut inverse = edit.inverse;
        inverse.append(&mut tx.inverse);
        tx.inverse = inverse;
        tx.selection_after = edit.selection_after;
        if shared {
            let updated = Arc::clone(last);
            *self.lanes[index(other(scope))]
                .undo
                .back_mut()
                .expect("shared mergeable entry") = updated;
        }
    }

    fn push(&mut self, i: usize, entry: Arc<Recorded>) {
        let lane = &mut self.lanes[i];
        lane.current = entry.after;
        lane.undo.push_back(entry);
        if lane.undo.len() <= MAX_UNDO_DEPTH {
            return;
        }
        let expired = lane.undo.pop_front().expect("full undo stack");
        if lane.saved == Some(expired.before[i]) {
            lane.saved = None;
        }
        if expired.shared {
            // A shared edit cannot be restored by only one lane after its peer expired.
            self.lanes[1 - i].undo.retain(|r| r.after > expired.after);
        }
    }
}
