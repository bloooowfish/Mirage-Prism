use std::collections::VecDeque;

use anyhow::{Result, bail};

use crate::editor::command::{EditOp, EditTransaction, MergeKey, apply_op};
use crate::editor::delta::SceneDelta;
use crate::editor::document::PresetDocument;
use crate::editor::selection::{SelectionSnapshot, SelectionState};

pub const MAX_UNDO_DEPTH: usize = 200;
const MERGE_WINDOW_MS: u64 = 500;

#[derive(Clone, Debug)]
struct ActiveGesture {
    label: String,
    rev_before: u64,
    selection_before: SelectionSnapshot,
    inverse_steps: Vec<EditOp>,
    forward_steps: Vec<EditOp>,
}

#[derive(Clone, Debug)]
pub struct UndoHistory {
    undo_stack: VecDeque<EditTransaction>,
    redo_stack: Vec<EditTransaction>,
    current_rev: u64,
    next_rev: u64,
    saved_rev: Option<u64>,
    gesture: Option<ActiveGesture>,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            current_rev: 0,
            next_rev: 1,
            saved_rev: Some(0),
            gesture: None,
        }
    }
}

impl UndoHistory {
    pub fn reset_saved(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.gesture = None;
        self.current_rev = 0;
        self.next_rev = 1;
        self.saved_rev = Some(0);
    }

    pub fn set_last_selection_after(&mut self, selection: &SelectionState) {
        if let Some(back) = self.undo_stack.back_mut() {
            back.selection_after = selection.snapshot();
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_rev != Some(self.current_rev) || self.gesture_has_edits()
    }

    pub fn mark_saved(&mut self) {
        self.saved_rev = Some(self.current_rev);
    }

    pub fn current_revision(&self) -> u64 {
        self.current_rev
    }

    pub fn can_undo(&self) -> bool {
        self.gesture.is_none() && !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.gesture.is_none() && !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.back().map(|t| t.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|t| t.label.as_str())
    }

    pub fn gesture_active(&self) -> bool {
        self.gesture.is_some()
    }

    fn gesture_has_edits(&self) -> bool {
        self.gesture
            .as_ref()
            .is_some_and(|g| !g.forward_steps.is_empty())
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
        let sel_snap = selection.snapshot();
        let (forward, inverse, deltas) = apply_op_list(doc, ops)?;
        if forward.is_empty() {
            return Ok(deltas);
        }
        self.redo_stack.clear();

        if let Some(key) = &merge_key
            && let Some(back) = self.undo_stack.back_mut()
            && back.merge_key.as_ref() == Some(key)
            && now_ms.saturating_sub(back.timestamp_ms) <= MERGE_WINDOW_MS
            && self.saved_rev != Some(back.rev_after)
        {
            back.timestamp_ms = now_ms;
            back.forward.extend(forward);
            let mut merged_inv = inverse;
            merged_inv.extend(std::mem::take(&mut back.inverse));
            back.inverse = merged_inv;
            back.selection_after = sel_snap;
            return Ok(deltas);
        }

        let rev_before = self.current_rev;
        let rev_after = self.next_rev;
        self.next_rev = self.next_rev.wrapping_add(1);
        self.current_rev = rev_after;
        if self.undo_stack.len() >= MAX_UNDO_DEPTH {
            let popped = self.undo_stack.pop_front();
            if let Some(p) = popped
                && self.saved_rev == Some(p.rev_before)
            {
                self.saved_rev = None;
            }
        }
        self.undo_stack.push_back(EditTransaction {
            label: label.into(),
            merge_key,
            timestamp_ms: now_ms,
            rev_before,
            rev_after,
            forward,
            inverse,
            selection_before: sel_snap.clone(),
            selection_after: sel_snap,
        });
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
            label: label.into(),
            rev_before: self.current_rev,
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
        let (forward, mut inverse_rev, deltas) = apply_op_list(doc, ops)?;
        gesture.forward_steps.extend(forward);
        let mut combined = Vec::with_capacity(inverse_rev.len() + gesture.inverse_steps.len());
        combined.append(&mut inverse_rev);
        combined.append(&mut gesture.inverse_steps);
        gesture.inverse_steps = combined;
        Ok(deltas)
    }

    pub fn commit_gesture(&mut self, selection: &SelectionState, now_ms: u64) -> Result<bool> {
        let Some(gesture) = self.gesture.take() else {
            bail!("No active interactive gesture to commit");
        };
        if gesture.forward_steps.is_empty() {
            return Ok(false);
        }
        self.redo_stack.clear();
        let rev_after = self.next_rev;
        self.next_rev = self.next_rev.wrapping_add(1);
        self.current_rev = rev_after;
        if self.undo_stack.len() >= MAX_UNDO_DEPTH {
            let popped = self.undo_stack.pop_front();
            if let Some(p) = popped
                && self.saved_rev == Some(p.rev_before)
            {
                self.saved_rev = None;
            }
        }
        self.undo_stack.push_back(EditTransaction {
            label: gesture.label,
            merge_key: None,
            timestamp_ms: now_ms,
            rev_before: gesture.rev_before,
            rev_after,
            forward: gesture.forward_steps,
            inverse: gesture.inverse_steps,
            selection_before: gesture.selection_before,
            selection_after: selection.snapshot(),
        });
        Ok(true)
    }

    pub fn cancel_gesture(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        let Some(gesture) = self.gesture.take() else {
            return Ok(Vec::new());
        };
        selection.restore(&gesture.selection_before);
        if gesture.inverse_steps.is_empty() {
            return Ok(Vec::new());
        }
        let (_, _, deltas) = apply_op_list(doc, gesture.inverse_steps)?;
        Ok(deltas)
    }

    pub fn undo(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        if self.gesture.is_some() {
            bail!("Cannot undo while interactive gesture is active");
        }
        let Some(tx) = self.undo_stack.pop_back() else {
            return Ok(Vec::new());
        };
        let (_, _, deltas) = apply_op_list(doc, tx.inverse.clone())?;
        self.current_rev = tx.rev_before;
        selection.restore(&tx.selection_before);
        self.redo_stack.push(tx);
        Ok(deltas)
    }

    pub fn redo(
        &mut self,
        doc: &mut PresetDocument,
        selection: &mut SelectionState,
    ) -> Result<Vec<SceneDelta>> {
        if self.gesture.is_some() {
            bail!("Cannot redo while interactive gesture is active");
        }
        let Some(tx) = self.redo_stack.pop() else {
            return Ok(Vec::new());
        };
        let (_, _, deltas) = apply_op_list(doc, tx.forward.clone())?;
        self.current_rev = tx.rev_after;
        selection.restore(&tx.selection_after);
        self.undo_stack.push_back(tx);
        Ok(deltas)
    }
}

fn apply_op_list(
    doc: &mut PresetDocument,
    ops: Vec<EditOp>,
) -> Result<(Vec<EditOp>, Vec<EditOp>, Vec<SceneDelta>)> {
    let mut forward = Vec::with_capacity(ops.len());
    let mut inverse = Vec::with_capacity(ops.len());
    let mut deltas = Vec::new();
    for op in ops {
        let (inv, op_deltas) = apply_op(doc, op.clone())?;
        forward.push(op);
        inverse.push(inv);
        deltas.extend(op_deltas);
    }
    inverse.reverse();
    Ok((forward, inverse, deltas))
}
