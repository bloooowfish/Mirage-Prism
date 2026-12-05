use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::editor::document::PresetDocument;
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Replace,
    Add,
    Toggle,
    Remove,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionSnapshot {
    pub order: Vec<ObjectId>,
    pub primary: Option<ObjectId>,
}

/// Source of selection generations, shared by every [`SelectionState`] so a generation names
/// one selection content even across replaced states.
static NEXT_SELECTION_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default)]
pub struct SelectionState {
    order: Vec<ObjectId>,
    set: HashSet<ObjectId>,
    primary: Option<ObjectId>,
    /// Changes on every mutation (`0` only for a never-modified empty selection); caches of
    /// selection-derived data key on it.
    generation: u64,
}

impl PartialEq for SelectionState {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order && self.primary == other.primary
    }
}

impl Eq for SelectionState {}

impl SelectionState {
    /// Identifies the current selection content; different after any mutation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn touch(&mut self) {
        self.generation = NEXT_SELECTION_GENERATION.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> SelectionSnapshot {
        SelectionSnapshot {
            order: self.order.clone(),
            primary: self.primary,
        }
    }

    pub fn restore(&mut self, snap: &SelectionSnapshot) {
        self.touch();
        self.order.clear();
        self.set.clear();
        for &id in &snap.order {
            if self.set.insert(id) {
                self.order.push(id);
            }
        }
        self.primary = snap.primary.filter(|id| self.set.contains(id));
        if self.primary.is_none() {
            self.primary = self.order.last().copied();
        }
    }

    pub fn clear(&mut self) {
        self.touch();
        self.order.clear();
        self.set.clear();
        self.primary = None;
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.set.contains(&id)
    }

    pub fn primary(&self) -> Option<ObjectId> {
        self.primary
    }

    pub fn ordered_ids(&self) -> &[ObjectId] {
        &self.order
    }

    pub fn apply(&mut self, ids: &[ObjectId], mode: SelectionMode) {
        self.touch();
        match mode {
            SelectionMode::Replace => {
                self.clear();
                for &id in ids {
                    if self.set.insert(id) {
                        self.order.push(id);
                        self.primary = Some(id);
                    }
                }
            }
            SelectionMode::Add => {
                for &id in ids {
                    if self.set.insert(id) {
                        self.order.push(id);
                    }
                    self.primary = Some(id);
                }
            }
            SelectionMode::Toggle => {
                for &id in ids {
                    if self.set.remove(&id) {
                        self.order.retain(|&x| x != id);
                    } else {
                        self.set.insert(id);
                        self.order.push(id);
                        self.primary = Some(id);
                    }
                }
                if let Some(p) = self.primary
                    && !self.set.contains(&p)
                {
                    self.primary = self.order.last().copied();
                }
            }
            SelectionMode::Remove => {
                for &id in ids {
                    self.set.remove(&id);
                }
                self.order.retain(|id| self.set.contains(id));
                if let Some(p) = self.primary
                    && !self.set.contains(&p)
                {
                    self.primary = self.order.last().copied();
                }
            }
        }
    }

    /// Returns the outermost valid ancestor group for `id`, or `None` if ungrouped.
    pub fn root_group_of(doc: &PresetDocument, scope: ZoneScope, id: ObjectId) -> Option<GroupId> {
        let obj = doc.scope_objects(scope).iter().find(|o| o.id == id)?;
        let gid = obj.group_id?;
        let groups = doc.scope_groups(scope);
        groups.iter().any(|g| g.id == gid).then_some(())?;
        let mut cur = gid;
        for _ in 0..=groups.len() {
            if let Some(parent) = groups
                .iter()
                .find(|g| g.id == cur)
                .and_then(|g| g.parent_id)
                && groups.iter().any(|g| g.id == parent)
            {
                cur = parent;
            } else {
                break;
            }
        }
        Some(cur)
    }

    /// Expands `seed` to include siblings in the same group (or root group) unless `drill_down` is true.
    pub fn expand_with_groups(
        doc: &PresetDocument,
        scope: ZoneScope,
        seed: &[ObjectId],
        drill_down: bool,
    ) -> Vec<ObjectId> {
        if drill_down || seed.is_empty() {
            return seed.to_vec();
        }
        let objects = doc.scope_objects(scope);
        let groups = doc.scope_groups(scope);
        if groups.is_empty() {
            return seed.to_vec();
        }
        let parent_by_group: std::collections::HashMap<GroupId, Option<GroupId>> =
            groups.iter().map(|g| (g.id, g.parent_id)).collect();
        let obj_group: std::collections::HashMap<ObjectId, Option<GroupId>> =
            objects.iter().map(|o| (o.id, o.group_id)).collect();
        let resolve_root = |id: ObjectId| -> Option<GroupId> {
            let mut cur = obj_group.get(&id).copied().flatten()?;
            let mut visited = 0usize;
            while let Some(Some(parent)) = parent_by_group.get(&cur).copied() {
                visited += 1;
                if parent == cur || visited > parent_by_group.len() {
                    break;
                }
                cur = parent;
            }
            Some(cur)
        };
        let mut target_roots = HashSet::new();
        for &id in seed {
            if let Some(root) = resolve_root(id) {
                target_roots.insert(root);
            }
        }
        if target_roots.is_empty() {
            return seed.to_vec();
        }
        let mut out = seed.to_vec();
        let mut seen: HashSet<ObjectId> = seed.iter().copied().collect();
        for obj in objects {
            if !obj.hidden
                && let Some(root) = resolve_root(obj.id)
                && target_roots.contains(&root)
                && seen.insert(obj.id)
            {
                out.push(obj.id);
            }
        }
        out
    }

    /// Drops IDs that no longer exist or are now hidden in `doc`.
    pub fn prune(&mut self, doc: &PresetDocument, scope: ZoneScope) {
        self.touch();
        let visible: HashSet<ObjectId> = doc
            .scope_objects(scope)
            .iter()
            .filter(|o| !o.hidden)
            .map(|o| o.id)
            .collect();
        self.set.retain(|id| visible.contains(id));
        self.order.retain(|id| visible.contains(id));
        if let Some(p) = self.primary
            && !self.set.contains(&p)
        {
            self.primary = self.order.last().copied();
        }
    }

    /// Splits selected IDs into `(editable, skipped_locked_count)` honoring both item and group locks.
    pub fn partition_editable(
        &self,
        doc: &PresetDocument,
        scope: ZoneScope,
    ) -> (Vec<ObjectId>, usize) {
        let objects = doc.scope_objects(scope);
        let obj_by_id: std::collections::HashMap<ObjectId, &crate::editor::document::PlacedObject> =
            objects.iter().map(|o| (o.id, o)).collect();
        let locked_groups: HashSet<GroupId> = doc
            .scope_groups(scope)
            .iter()
            .filter(|g| g.locked)
            .map(|g| g.id)
            .collect();
        let mut editable = Vec::with_capacity(self.order.len());
        let mut skipped_locked = 0usize;
        for &id in &self.order {
            if let Some(&obj) = obj_by_id.get(&id) {
                let group_locked = obj.group_id.is_some_and(|g| locked_groups.contains(&g));
                if obj.locked || group_locked {
                    skipped_locked += 1;
                } else {
                    editable.push(id);
                }
            }
        }
        (editable, skipped_locked)
    }
}

/// Summary of group memberships within an object selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionGroupSummary {
    /// Distinct existing `GroupId`s present among selected objects (in selection order).
    pub selected_groups: Vec<GroupId>,
    /// Number of selected objects belonging to an existing group.
    pub grouped_count: usize,
    /// Number of selected objects not belonging to any existing group.
    pub ungrouped_count: usize,
    /// True when at least one selected group still has unselected members remaining in `scope`.
    pub is_partial_group_selection: bool,
}

impl SelectionGroupSummary {
    /// Summarizes group memberships and partial-group selection state for `selected_ids`.
    pub fn from_selection(
        doc: &PresetDocument,
        scope: ZoneScope,
        selected_ids: &[ObjectId],
    ) -> Self {
        let objects = doc.scope_objects(scope);
        let valid_groups: HashSet<GroupId> = doc.scope_groups(scope).iter().map(|g| g.id).collect();
        let selected_set: HashSet<ObjectId> = selected_ids.iter().copied().collect();
        let obj_group: std::collections::HashMap<ObjectId, Option<GroupId>> =
            objects.iter().map(|o| (o.id, o.group_id)).collect();
        let mut out = Self::default();
        let mut seen_groups: HashSet<GroupId> = HashSet::new();
        for &id in selected_ids {
            let Some(&gid_opt) = obj_group.get(&id) else {
                continue;
            };
            if let Some(gid) = gid_opt
                && valid_groups.contains(&gid)
            {
                out.grouped_count += 1;
                if seen_groups.insert(gid) {
                    out.selected_groups.push(gid);
                }
            } else {
                out.ungrouped_count += 1;
            }
        }
        out.is_partial_group_selection = !seen_groups.is_empty()
            && objects.iter().any(|o| {
                o.group_id.is_some_and(|gid| seen_groups.contains(&gid))
                    && !selected_set.contains(&o.id)
            });
        out
    }

    /// Returns true when grouping/merging the selection creates a new group or changes membership.
    pub fn can_group(&self) -> bool {
        self.grouped_count + self.ungrouped_count >= 2
            && !(self.ungrouped_count == 0 && self.selected_groups.len() == 1)
    }

    /// Returns true when at least one selected object currently belongs to a group.
    pub const fn can_ungroup(&self) -> bool {
        self.grouped_count > 0
    }
}
