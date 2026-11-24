use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::editor::document::PresetDocument;
use crate::scene::ids::{GroupId, ObjectId, ZoneScope};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionState {
    order: Vec<ObjectId>,
    set: HashSet<ObjectId>,
    primary: Option<ObjectId>,
}

impl SelectionState {
    pub fn snapshot(&self) -> SelectionSnapshot {
        SelectionSnapshot {
            order: self.order.clone(),
            primary: self.primary,
        }
    }

    pub fn restore(&mut self, snap: &SelectionSnapshot) {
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
        let top_group = |mut gid: GroupId| -> GroupId {
            let mut steps = 0usize;
            while steps <= groups.len() {
                if let Some(parent) = groups
                    .iter()
                    .find(|g| g.id == gid)
                    .and_then(|g| g.parent_id)
                {
                    gid = parent;
                    steps += 1;
                } else {
                    break;
                }
            }
            gid
        };
        let mut target_roots = HashSet::new();
        for &id in seed {
            if let Some(gid) = objects.iter().find(|o| o.id == id).and_then(|o| o.group_id) {
                target_roots.insert(top_group(gid));
            }
        }
        if target_roots.is_empty() {
            return seed.to_vec();
        }
        let mut out = seed.to_vec();
        let mut seen: HashSet<ObjectId> = seed.iter().copied().collect();
        for obj in objects {
            if let Some(gid) = obj.group_id
                && target_roots.contains(&top_group(gid))
                && !obj.hidden
                && seen.insert(obj.id)
            {
                out.push(obj.id);
            }
        }
        out
    }

    /// Drops IDs that no longer exist or are now hidden in `doc`.
    pub fn prune(&mut self, doc: &PresetDocument, scope: ZoneScope) {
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
        let locked_groups: HashSet<GroupId> = doc
            .scope_groups(scope)
            .iter()
            .filter(|g| g.locked)
            .map(|g| g.id)
            .collect();
        let mut editable = Vec::with_capacity(self.order.len());
        let mut skipped_locked = 0usize;
        for &id in &self.order {
            if let Some(obj) = objects.iter().find(|o| o.id == id) {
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
