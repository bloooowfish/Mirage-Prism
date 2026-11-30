use std::collections::HashSet;

use anyhow::Result;

use super::EditorSession;
use super::command::EditOp;
use super::delta::SceneDelta;
use super::document::Transform3D;
use crate::housing_scene::ids::ObjectId;

impl EditorSession {
    /// Both transform tools finish through this path. None discards all previews.
    pub(crate) fn finish_placement_gesture(
        &mut self,
        initial: &[(ObjectId, Transform3D)],
        pending_attach: &mut HashSet<ObjectId>,
        corrections: Option<Vec<(ObjectId, Transform3D)>>,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let mut deltas = Vec::new();
        if let Some(entries) = corrections {
            if !entries.is_empty() {
                deltas = self.history.preview_gesture(
                    &mut self.document,
                    vec![EditOp::SetTransforms {
                        scope,
                        entries,
                        teleport: false,
                    }],
                )?;
            }
            self.history.commit_gesture(&self.selection, now_ms)?;
            if initial.len() == 1 {
                let objects = self.document.scope_objects(scope);
                for &(id, start) in initial {
                    if objects
                        .iter()
                        .any(|o| o.id == id && o.group_id.is_none() && o.transform != start)
                    {
                        pending_attach.insert(id);
                    }
                }
            }
        } else {
            deltas = self
                .history
                .cancel_gesture(&mut self.document, &mut self.selection)?;
            for (id, _) in initial {
                pending_attach.remove(id);
            }
        }
        if !initial.is_empty() {
            deltas.push(SceneDelta::EndDrag {
                scope,
                ids: initial.iter().map(|&(id, _)| id).collect(),
            });
        }
        Ok(deltas)
    }
}
