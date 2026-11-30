use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::editor::document::{ObjectGroup, PlacedObject, PresetDocument};
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};

pub const CLIPBOARD_FORMAT: &str = "mirage-prism-clipboard-v1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipboardPayload {
    pub format: String,
    pub source_scope: ZoneScope,
    pub pivot: [f32; 3],
    pub objects: Vec<PlacedObject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ObjectGroup>,
}

pub fn build_clipboard_payload(
    doc: &PresetDocument,
    scope: ZoneScope,
    selected_ids: &[ObjectId],
) -> Option<ClipboardPayload> {
    let id_set: HashSet<ObjectId> = selected_ids.iter().copied().collect();
    let objects: Vec<PlacedObject> = doc
        .scope_objects(scope)
        .iter()
        .filter(|o| id_set.contains(&o.id))
        .cloned()
        .collect();
    if objects.is_empty() {
        return None;
    }

    let mut group_ids: HashSet<GroupId> = objects.iter().filter_map(|o| o.group_id).collect();
    let all_groups = doc.scope_groups(scope);
    let mut added = true;
    while added {
        added = false;
        for g in all_groups {
            if group_ids.contains(&g.id)
                && let Some(pid) = g.parent_id
                && group_ids.insert(pid)
            {
                added = true;
            }
        }
    }
    let groups: Vec<ObjectGroup> = all_groups
        .iter()
        .filter(|g| group_ids.contains(&g.id))
        .cloned()
        .collect();

    let mut sum = [0.0f32; 3];
    for o in &objects {
        sum[0] += o.transform.pos[0];
        sum[1] += o.transform.pos[1];
        sum[2] += o.transform.pos[2];
    }
    let n = objects.len() as f32;
    Some(ClipboardPayload {
        format: CLIPBOARD_FORMAT.to_owned(),
        source_scope: scope,
        pivot: [sum[0] / n, sum[1] / n, sum[2] / n],
        objects,
        groups,
    })
}

pub fn decode_clipboard_json(raw: &str) -> Result<ClipboardPayload> {
    let payload: ClipboardPayload = serde_json::from_str(raw)?;
    if payload.format != CLIPBOARD_FORMAT {
        return Err(anyhow::Error::msg(crate::logging::InputContext::new(
            format!("Unsupported clipboard payload format '{}'", payload.format),
            crate::logging::InputDiagnostic {
                operation: "clipboard_decode",
                kind: "unsupported_format",
                field: Some("format"),
                index: None,
                item_id: None,
            },
        )));
    }
    Ok(payload)
}

pub fn instantiate_from_payload(
    ids: &mut crate::editor::document::ReservedIds,
    payload: &ClipboardPayload,
    offset: [f32; 3],
) -> (Vec<PlacedObject>, Vec<ObjectGroup>) {
    let mut group_remap: HashMap<GroupId, GroupId> = HashMap::with_capacity(payload.groups.len());
    for g in &payload.groups {
        group_remap.insert(g.id, ids.allocate_group_id());
    }
    let new_groups: Vec<ObjectGroup> = payload
        .groups
        .iter()
        .map(|g| {
            let mut copy = g.clone();
            copy.id = group_remap[&g.id];
            copy.parent_id = g.parent_id.and_then(|p| group_remap.get(&p).copied());
            copy
        })
        .collect();

    let new_objects: Vec<PlacedObject> = payload
        .objects
        .iter()
        .map(|o| {
            let mut copy = o.clone();
            copy.id = ids.allocate_object_id();
            copy.locked = false;
            copy.hidden = false;
            copy.group_id = o.group_id.and_then(|g| group_remap.get(&g).copied());
            copy.transform.pos[0] += offset[0];
            copy.transform.pos[1] += offset[1];
            copy.transform.pos[2] += offset[2];
            copy.transform = copy.transform.sanitized();
            copy
        })
        .collect();

    (new_objects, new_groups)
}
