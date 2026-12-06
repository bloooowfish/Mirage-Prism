//! Per-selection derived data reused across frames.
//!
//! The outliner, the multi-selection inspector and the gizmo all derive the same facts from the
//! selection every frame: which selected objects are editable, how they group, and where they
//! sit in the scope's object list. Each derivation hashes the whole selection and scans the
//! scope. [`SelectionSummaryCache`] computes them once per (document, revision, selection
//! generation, scope) and hands out the cached summary until one of those changes.
//!
//! Object slots are positions in `scope_objects(scope)`. They are checked against the object
//! IDs on every lookup, so a document edit that reorders or removes objects without a revision
//! bump falls back to a fresh scan instead of reading the wrong object. Per-object state that
//! changes during gestures (transforms) is always read live through the slots, never cached.

use std::hash::{Hash, Hasher};

use crate::editor::EditorSession;
use crate::editor::document::PlacedObject;
use crate::editor::selection::SelectionGroupSummary;
use crate::housing_scene::ids::{ObjectId, ZoneScope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SummaryKey {
    doc_id_hash: u64,
    revision: u64,
    selection_generation: u64,
    scope: ZoneScope,
    objects_len: usize,
    groups_len: usize,
}

impl SummaryKey {
    fn new(session: &EditorSession) -> Self {
        let scope = session.active_scope();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        session.document.meta.id.as_str().hash(&mut hasher);
        Self {
            doc_id_hash: hasher.finish(),
            revision: session.history.current_revision(),
            selection_generation: session.selection.generation(),
            scope,
            objects_len: session.document.scope_objects(scope).len(),
            groups_len: session.document.scope_groups(scope).len(),
        }
    }
}

/// Selection facts derived from one (document revision, selection) pair.
#[derive(Clone, Debug, Default)]
pub struct SelectionSummary {
    /// Editable selected IDs (neither item- nor group-locked), in selection order.
    pub editable: Vec<ObjectId>,
    /// Selected objects skipped because they or their group are locked.
    pub locked_count: usize,
    /// Group memberships of the selection.
    pub groups: SelectionGroupSummary,
    /// `(slot, id)` of every selected object present in the scope, in scope order.
    selected_slots: Vec<(usize, ObjectId)>,
    /// `(slot, id)` of the editable objects, in scope order.
    editable_slots: Vec<(usize, ObjectId)>,
}

impl SelectionSummary {
    /// Derives the summary from scratch.
    pub fn compute(session: &EditorSession) -> Self {
        let scope = session.active_scope();
        let selection = &session.selection;
        let (editable, locked_count) = selection.partition_editable(&session.document, scope);
        let groups = SelectionGroupSummary::from_selection(
            &session.document,
            scope,
            selection.ordered_ids(),
        );
        let editable_set: std::collections::HashSet<ObjectId> = editable.iter().copied().collect();
        let mut selected_slots = Vec::with_capacity(selection.len());
        let mut editable_slots = Vec::with_capacity(editable.len());
        for (slot, obj) in session.document.scope_objects(scope).iter().enumerate() {
            if selection.contains(obj.id) {
                selected_slots.push((slot, obj.id));
                if editable_set.contains(&obj.id) {
                    editable_slots.push((slot, obj.id));
                }
            }
        }
        Self {
            editable,
            locked_count,
            groups,
            selected_slots,
            editable_slots,
        }
    }

    /// Selected objects of `objects` (the scope's object list) in scope order, or `None` when
    /// the cached slots no longer match it.
    pub fn selected_objects<'a>(
        &'a self,
        objects: &'a [PlacedObject],
    ) -> Option<impl Iterator<Item = &'a PlacedObject> + 'a> {
        resolve_slots(&self.selected_slots, objects)
    }

    /// Editable objects of `objects` in scope order, or `None` when the slots are stale.
    pub fn editable_objects<'a>(
        &'a self,
        objects: &'a [PlacedObject],
    ) -> Option<impl Iterator<Item = &'a PlacedObject> + 'a> {
        resolve_slots(&self.editable_slots, objects)
    }

    /// Mean position of the selected, non-locked objects (same order and arithmetic as
    /// [`crate::editor::transforms::selection_centroid`]), or `None` when the slots are stale.
    /// `Some(None)` means the slots are valid but no object qualifies.
    pub fn centroid(&self, objects: &[PlacedObject]) -> Option<Option<[f32; 3]>> {
        let mut sum = glam::Vec3::ZERO;
        let mut count = 0usize;
        for obj in self.selected_objects(objects)?.filter(|o| !o.locked) {
            sum += glam::Vec3::from_array(obj.transform.pos);
            count += 1;
        }
        Some((count > 0).then(|| (sum / count as f32).to_array()))
    }
}

fn slots_match(slots: &[(usize, ObjectId)], objects: &[PlacedObject]) -> bool {
    slots
        .iter()
        .all(|&(slot, id)| objects.get(slot).is_some_and(|o| o.id == id))
}

fn resolve_slots<'a>(
    slots: &'a [(usize, ObjectId)],
    objects: &'a [PlacedObject],
) -> Option<impl Iterator<Item = &'a PlacedObject> + 'a> {
    slots_match(slots, objects).then(|| slots.iter().map(|&(slot, _)| &objects[slot]))
}

/// [`SelectionSummary`] cached until the document, its revision, the selection or the scope
/// changes.
#[derive(Clone, Debug, Default)]
pub struct SelectionSummaryCache {
    key: Option<SummaryKey>,
    summary: SelectionSummary,
}

impl SelectionSummaryCache {
    /// The summary for the current session state, recomputed only when its key changed or the
    /// cached slots no longer match the scope's objects.
    pub fn get(&mut self, session: &EditorSession) -> &SelectionSummary {
        let key = SummaryKey::new(session);
        let objects = session.document.scope_objects(key.scope);
        let fresh = self.key == Some(key) && slots_match(&self.summary.selected_slots, objects);
        if !fresh {
            self.summary = SelectionSummary::compute(session);
            self.key = Some(key);
        }
        &self.summary
    }
}
