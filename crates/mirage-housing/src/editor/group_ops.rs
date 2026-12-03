use std::collections::{HashMap, HashSet};

use crate::editor::EditorSession;
use crate::editor::command::{EditOp, ObjectFlagsPatch};
use crate::editor::delta::SceneDelta;
use crate::editor::document::{PresetDocument, group_subtree_ids};
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};

pub fn build_flag_patches(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    hidden: Option<bool>,
    locked: Option<bool>,
    vfx_disabled: Option<bool>,
) -> Vec<ObjectFlagsPatch> {
    let id_set: HashSet<ObjectId> = ids.iter().copied().collect();
    if id_set.is_empty() {
        return Vec::new();
    }
    doc.scope_objects(scope)
        .iter()
        .filter(|obj| {
            id_set.contains(&obj.id)
                && (hidden.is_some_and(|h| obj.hidden != h)
                    || locked.is_some_and(|l| obj.locked != l)
                    || vfx_disabled.is_some_and(|v| obj.vfx_disabled != v))
        })
        .map(|obj| ObjectFlagsPatch {
            id: obj.id,
            locked,
            hidden,
            vfx_disabled,
            label: None,
            group_id: None,
        })
        .collect()
}

pub fn sync_group_hidden_ops(
    doc: &PresetDocument,
    scope: ZoneScope,
    patches: &[ObjectFlagsPatch],
) -> Vec<EditOp> {
    let patched_hidden: HashMap<ObjectId, bool> = patches
        .iter()
        .filter_map(|p| p.hidden.map(|h| (p.id, h)))
        .collect();
    if patched_hidden.is_empty() {
        return Vec::new();
    }
    let groups = doc.scope_groups(scope);
    let objects = doc.scope_objects(scope);
    let mut touched_direct_groups = HashSet::new();
    for obj in objects {
        if patched_hidden.contains_key(&obj.id)
            && let Some(gid) = obj.group_id
        {
            touched_direct_groups.insert(gid);
        }
    }
    let mut ops = Vec::new();
    for group in groups {
        let subtree = group_subtree_ids(groups, group.id);
        if subtree.is_disjoint(&touched_direct_groups) {
            continue;
        }
        let mut member_count = 0usize;
        let mut all_hidden = true;
        for obj in objects {
            if obj.group_id.is_some_and(|gid| subtree.contains(&gid)) {
                member_count += 1;
                let post_hidden = patched_hidden.get(&obj.id).copied().unwrap_or(obj.hidden);
                if !post_hidden {
                    all_hidden = false;
                }
            }
        }
        if member_count > 0 && group.hidden != all_hidden {
            let mut next = group.clone();
            next.hidden = all_hidden;
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    ops
}

pub fn build_toggle_group_hidden_ops(
    doc: &PresetDocument,
    scope: ZoneScope,
    gid: GroupId,
    hidden: bool,
) -> Vec<EditOp> {
    let groups = doc.scope_groups(scope);
    if !groups.iter().any(|g| g.id == gid) {
        return Vec::new();
    }
    let subtree = group_subtree_ids(groups, gid);
    let patches: Vec<ObjectFlagsPatch> = doc
        .scope_objects(scope)
        .iter()
        .filter(|o| o.group_id.is_some_and(|g| subtree.contains(&g)) && o.hidden != hidden)
        .map(|o| ObjectFlagsPatch {
            id: o.id,
            locked: None,
            hidden: Some(hidden),
            vfx_disabled: None,
            label: None,
            group_id: None,
        })
        .collect();

    let mut ops = Vec::new();
    let mut updated_ids = HashSet::new();
    for g in groups {
        if subtree.contains(&g.id) && g.hidden != hidden {
            let mut next = g.clone();
            next.hidden = hidden;
            updated_ids.insert(next.id);
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    for op in sync_group_hidden_ops(doc, scope, &patches) {
        if let EditOp::UpsertGroup { group, .. } = &op
            && updated_ids.insert(group.id)
        {
            ops.push(op);
        }
    }
    if !patches.is_empty() {
        ops.push(EditOp::SetEditorFlags {
            scope,
            entries: patches,
        });
    }
    ops
}

pub fn build_unhide_all_ops(doc: &PresetDocument, scope: ZoneScope) -> Vec<EditOp> {
    let mut ops = Vec::new();
    let patches: Vec<ObjectFlagsPatch> = doc
        .scope_objects(scope)
        .iter()
        .filter(|o| o.hidden)
        .map(|o| ObjectFlagsPatch {
            id: o.id,
            locked: None,
            hidden: Some(false),
            vfx_disabled: None,
            label: None,
            group_id: None,
        })
        .collect();
    if !patches.is_empty() {
        ops.push(EditOp::SetEditorFlags {
            scope,
            entries: patches,
        });
    }
    for g in doc.scope_groups(scope) {
        if g.hidden {
            let mut next = g.clone();
            next.hidden = false;
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    ops
}

pub fn partition_delete_targets(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
) -> (Vec<ObjectId>, usize) {
    let id_set: HashSet<ObjectId> = ids.iter().copied().collect();
    if id_set.is_empty() {
        return (Vec::new(), 0);
    }
    let locked_groups: HashSet<GroupId> = doc
        .scope_groups(scope)
        .iter()
        .filter(|g| g.locked)
        .map(|g| g.id)
        .collect();
    let mut unlocked = Vec::new();
    let mut skipped = 0usize;
    for obj in doc.scope_objects(scope) {
        if !id_set.contains(&obj.id) {
            continue;
        }
        let group_locked = obj.group_id.is_some_and(|gid| locked_groups.contains(&gid));
        if obj.locked || group_locked {
            skipped += 1;
        } else {
            unlocked.push(obj.id);
        }
    }
    (unlocked, skipped)
}

pub fn delete_unlocked_objects(
    session: &mut EditorSession,
    ids: &[ObjectId],
    now_ms: u64,
) -> (usize, usize, Vec<SceneDelta>) {
    let scope = session.active_scope();
    let (unlocked, skipped) = partition_delete_targets(&session.document, scope, ids);
    if unlocked.is_empty() {
        return (0, skipped, Vec::new());
    }
    let deleted = unlocked.len();
    let Ok(deltas) = session.history.execute(
        &mut session.document,
        &session.selection,
        "Delete furniture",
        None,
        now_ms,
        vec![EditOp::RemoveObjects {
            scope,
            ids: unlocked,
        }],
    ) else {
        return (0, skipped, Vec::new());
    };
    session.selection.prune(&session.document, scope);
    session.history.set_last_selection_after(&session.selection);
    (deleted, skipped, deltas)
}
