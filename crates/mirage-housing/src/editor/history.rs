mod stacks;

use anyhow::{Result, bail};

use self::stacks::{Direction, Timelines};
use crate::editor::command::{EditOp, EditTransaction, MergeKey, apply_op};
use crate::editor::delta::SceneDelta;
use crate::editor::document::PresetDocument;
use crate::editor::selection::{SelectionSnapshot, SelectionState};
use crate::housing_scene::ids::ZoneScope;

pub const MAX_UNDO_DEPTH: usize = 200;
const MERGE_WINDOW_MS: u64 = 500;

#[derive(Clone, Debug)]
struct ActiveGesture {
    scope: ZoneScope,
    label: String,
    selection_before: SelectionSnapshot,
    inverse_steps: Vec<EditOp>,
    forward_steps: Vec<EditOp>,
}

#[derive(Clone, Debug, Default)]
pub struct UndoHistory {
    timelines: Timelines,
    active_scope: ZoneScope,
    global_rev: u64,
    gesture: Option<ActiveGesture>,
}

impl UndoHistory {
    pub fn set_active_scope(&mut self, scope: ZoneScope) {
        self.active_scope = scope;
    }

    pub fn reset_saved(&mut self) {
        self.timelines = Timelines::default();
        self.gesture = None;
        self.global_rev = 0;
    }

    pub(super) fn forget_saved_baseline(&mut self) {
        self.timelines.forget_saved();
    }

    pub fn set_last_selection_after(&mut self, selection: &SelectionState) {
        self.timelines
            .update_selection(self.active_scope, selection.snapshot());
    }

    pub fn is_dirty(&self) -> bool {
        self.timelines.is_dirty()
            || self
                .gesture
                .as_ref()
                .is_some_and(|g| !g.forward_steps.is_empty())
    }

    pub fn mark_saved(&mut self) {
        self.timelines.mark_saved();
    }

    pub fn mark_saved_at_revision(&mut self, revision: u64) {
        if self.global_rev == revision {
            self.timelines.mark_saved();
        } else {
            self.timelines.forget_saved();
        }
    }

    pub fn current_revision(&self) -> u64 {
        self.global_rev
    }

    pub fn can_undo(&self) -> bool {
        self.gesture.is_none() && self.undo_label().is_some()
    }
    pub fn can_redo(&self) -> bool {
        self.gesture.is_none() && self.redo_label().is_some()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.timelines.label(self.active_scope, Direction::Undo)
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.timelines.label(self.active_scope, Direction::Redo)
    }
    pub fn undo_labels(&self, max: usize) -> Vec<&str> {
        self.timelines
            .labels(self.active_scope, Direction::Undo, max)
    }
    pub fn redo_labels(&self, max: usize) -> Vec<&str> {
        self.timelines
            .labels(self.active_scope, Direction::Redo, max)
    }
    pub fn gesture_active(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn execute(
        &mut self,
        doc: &mut PresetDocument,
        selection: &SelectionState,
        label: impl Into<String>,
        merge_key: Option<MergeKey>,
        now_ms: u64,
        ops: Vec<EditOp>,
    ) -> Result<Vec<SceneDelta>> {
        if self.gesture.is_some() {
            bail!("Cannot commit standard transaction while an interactive gesture is active");
        }
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let scope = doc.shell.active_scope;
        let (inverse, deltas) = apply_op_list(doc, &ops)?;
        let selected = selection.snapshot();
        self.timelines.record(
            scope,
            EditTransaction {
                label: label.into(),
                merge_key,
                timestamp_ms: now_ms,
                forward: ops,
                inverse,
                selection_before: selected.clone(),
                selection_after: selected,
            },
        );
        self.active_scope = doc.shell.active_scope;
        self.global_rev = self.global_rev.wrapping_add(1);
        Ok(deltas)
    }

    pub fn begin_gesture(
        &mut self,
        label: impl Into<String>,
        selection: &SelectionState,
    ) -> Result<()> {
        if self.gesture.is_some() {
            bail!("Interactive gesture already active");
        }
        self.gesture = Some(ActiveGesture {
            scope: self.active_scope,
            label: label.into(),
            selection_before: selection.snapshot(),
            inverse_steps: Vec::new(),
            forward_steps: Vec::new(),
        });
        Ok(())
    }

    pub fn preview_gesture(
        &mut self,
        doc: &mut PresetDocument,
        ops: Vec<EditOp>,
    ) -> Result<Vec<SceneDelta>> {
        let Some(gesture) = self.gesture.as_mut() else {
            bail!("No active interactive gesture");
        };
        let (inverse, deltas) = apply_op_list(doc, &ops)?;
        coalesce_or_push_gesture_steps(gesture, ops, inverse);
        self.active_scope = doc.shell.active_scope;
        Ok(deltas)
    }

    pub fn commit_gesture(&mut self, selection: &SelectionState, now_ms: u64) -> Result<bool> {
        let Some(mut gesture) = self.gesture.take() else {
            bail!("No active interactive gesture to commit");
        };
        if gesture.forward_steps.is_empty() {
            return Ok(false);
        }
        gesture.inverse_steps.reverse();
        self.timelines.record(
            gesture.scope,
            EditTransaction {
                label: gesture.label,
                merge_key: None,
                timestamp_ms: now_ms,
                forward: gesture.forward_steps,
                inverse: gesture.inverse_steps,
                selection_before: gesture.selection_before,
                selection_after: selection.snapshot(),
            },
        );
        self.global_rev = self.global_rev.wrapping_add(1);
        Ok(true)
    }

    pub fn cancel_gesture(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        let Some(gesture) = &self.gesture else {
            return Ok(Vec::new());
        };
        let inverse: Vec<_> = gesture.inverse_steps.iter().rev().cloned().collect();
        let (_, deltas) = apply_op_list(doc, &inverse)?;
        selection.restore(&gesture.selection_before);
        self.gesture = None;
        self.active_scope = doc.shell.active_scope;
        Ok(deltas)
    }

    pub fn confirmed_document_snapshot<'a>(
        &self,
        doc: &'a PresetDocument,
    ) -> Result<std::borrow::Cow<'a, PresetDocument>> {
        let Some(gesture) = &self.gesture else {
            return Ok(std::borrow::Cow::Borrowed(doc));
        };
        let mut confirmed = doc.clone();
        let inverse: Vec<_> = gesture.inverse_steps.iter().rev().cloned().collect();
        apply_op_list(&mut confirmed, &inverse)?;
        Ok(std::borrow::Cow::Owned(confirmed))
    }

    #[cfg(test)]
    pub(crate) fn active_gesture_step_counts(&self) -> Option<(usize, usize)> {
        self.gesture
            .as_ref()
            .map(|g| (g.forward_steps.len(), g.inverse_steps.len()))
    }

    pub fn undo(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        self.replay(doc, selection, Direction::Undo)
    }

    pub fn redo(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        self.replay(doc, selection, Direction::Redo)
    }

    fn replay(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
        direction: Direction,
    ) -> Result<Vec<SceneDelta>> {
        if self.gesture.is_some() {
            bail!("Finish the active gesture before undo or redo");
        }
        let scope = doc.shell.active_scope;
        let Some(entry) = self.timelines.next(scope, direction)? else {
            return Ok(Vec::new());
        };
        let (ops, selected) = match direction {
            Direction::Undo => (&entry.edit.inverse, &entry.edit.selection_before),
            Direction::Redo => (&entry.edit.forward, &entry.edit.selection_after),
        };
        let (_, deltas) = apply_op_list(doc, ops)?;
        self.timelines.finish(scope, direction, &entry);
        selection.restore(selected);
        self.active_scope = doc.shell.active_scope;
        self.global_rev = self.global_rev.wrapping_add(1);
        Ok(deltas)
    }
}

fn apply_op_list(
    doc: &mut PresetDocument,
    ops: &[EditOp],
) -> Result<(Vec<EditOp>, Vec<SceneDelta>)> {
    match ops {
        [] => Ok((Vec::new(), Vec::new())),
        [op] => {
            // Individual edits validate their fallible lookups before modifying the document.
            let (inverse, deltas) = apply_op(doc, op.clone())?;
            Ok((vec![inverse], deltas))
        }
        _ => {
            let mut staged = doc.clone();
            let mut inverse = Vec::with_capacity(ops.len());
            let mut deltas = Vec::new();
            for op in ops {
                let (inv, changes) = apply_op(&mut staged, op.clone())?;
                inverse.push(inv);
                deltas.extend(changes);
            }
            inverse.reverse();
            *doc = staged;
            Ok((inverse, deltas))
        }
    }
}

fn coalesce_or_push_gesture_steps(
    gesture: &mut ActiveGesture,
    mut ops: Vec<EditOp>,
    inverse: Vec<EditOp>,
) {
    if ops.len() == 1
        && inverse.len() == 1
        && let Some(EditOp::SetTransforms {
            scope,
            entries,
            teleport,
        }) = ops.first_mut()
        && let Some(EditOp::SetTransforms {
            scope: prev_scope,
            entries: prev_fwd,
            teleport: prev_tp,
        }) = gesture.forward_steps.last_mut()
        && *prev_scope == *scope
        && *prev_tp == *teleport
        && let Some(EditOp::SetTransforms {
            scope: inv_prev_scope,
            entries: prev_inv,
            teleport: inv_prev_tp,
        }) = gesture.inverse_steps.last_mut()
        && *inv_prev_scope == *scope
        && *inv_prev_tp == *teleport
    {
        if prev_fwd.len() > 16 || entries.len() > 16 {
            let mut fwd_idx: std::collections::HashMap<_, usize> = prev_fwd
                .iter()
                .enumerate()
                .map(|(idx, (oid, _))| (*oid, idx))
                .collect();
            for (id, new_tf) in entries.drain(..) {
                if let Some(&idx) = fwd_idx.get(&id) {
                    prev_fwd[idx].1 = new_tf;
                } else {
                    let idx = prev_fwd.len();
                    prev_fwd.push((id, new_tf));
                    fwd_idx.insert(id, idx);
                }
            }
        } else {
            for (id, new_tf) in entries.drain(..) {
                if let Some(existing) = prev_fwd.iter_mut().find(|(oid, _)| *oid == id) {
                    existing.1 = new_tf;
                } else {
                    prev_fwd.push((id, new_tf));
                }
            }
        }
        if let Some(EditOp::SetTransforms {
            entries: new_inv_entries,
            ..
        }) = inverse.into_iter().next()
        {
            if prev_inv.len() > 16 || new_inv_entries.len() > 16 {
                let mut inv_seen: std::collections::HashSet<_> =
                    prev_inv.iter().map(|(oid, _)| *oid).collect();
                for (id, old_tf) in new_inv_entries {
                    if inv_seen.insert(id) {
                        prev_inv.push((id, old_tf));
                    }
                }
            } else {
                for (id, old_tf) in new_inv_entries {
                    if !prev_inv.iter().any(|(oid, _)| *oid == id) {
                        prev_inv.push((id, old_tf));
                    }
                }
            }
        }
        return;
    }
    gesture.forward_steps.extend(ops);
    // Keep preview inverses in chronological order while dragging. Reverse once on finish.
    gesture.inverse_steps.extend(inverse.into_iter().rev());
}
