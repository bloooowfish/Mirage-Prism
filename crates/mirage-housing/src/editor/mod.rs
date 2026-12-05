pub mod arbitration;
pub mod clipboard;
pub mod command;
pub mod delta;
pub mod designs;
pub mod document;
pub mod fixture_sync;
pub mod gizmo;
pub mod group_ops;
pub mod history;
pub mod interchange;
pub mod makeplace;
pub mod modes;
pub mod npc_spec;
pub mod picking;
mod placement_bounds;
mod placement_snap;
pub mod repo;
pub mod scene_adapter;
pub mod selection;
pub mod selection_cache;
pub mod shell_collision;
pub mod shopping;
pub mod shopping_html;
pub mod transforms;
pub mod validation;
pub mod viewport_cursor;

use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};

use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::clipboard::{
    ClipboardPayload, build_clipboard_payload, instantiate_from_payload,
};
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::designs::{CustomDesign, instantiate_design_item_transform};
use crate::editor::document::{
    AtmosphereSettings, EstateShellConfig, ObjectGroup, PlacedObject, PresetDocument, Transform3D,
};
use crate::editor::history::UndoHistory;
use crate::editor::selection::{SelectionGroupSummary, SelectionMode, SelectionState};
use crate::editor::transforms::{
    AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings, align_objects, distribute_objects,
    mirror_objects, rotate_objects, translate_objects,
};
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};

pub const HARD_SAFETY_MAX_OBJECTS: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BudgetPolicy {
    #[default]
    SoftWarn,
    EnforceLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetStatus {
    pub used: usize,
    pub limit: usize,
    pub hidden_count: usize,
    pub near_limit: bool,
    pub over_limit: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DyeSelectionOutcome {
    pub applied: usize,
    pub skipped_undyeable: usize,
}

pub fn is_furniture_dyeable(
    catalog: Option<&crate::catalog::HousingCatalog>,
    scope: ZoneScope,
    catalog_id: u16,
) -> bool {
    catalog
        .and_then(|cat| cat.furniture_by_catalog(scope, catalog_id))
        .is_none_or(|entry| entry.dye_count > 0)
}

#[derive(Clone, Debug, Default)]
pub struct EditorSession {
    pub document: PresetDocument,
    pub selection: SelectionState,
    pub history: UndoHistory,
    pub budget_policy: BudgetPolicy,
    pub snap: SnapSettings,
}

impl EditorSession {
    pub fn new(document: PresetDocument) -> Self {
        let mut history = UndoHistory::default();
        history.set_active_scope(document.shell.active_scope);
        Self {
            document,
            selection: SelectionState::default(),
            history,
            budget_policy: BudgetPolicy::SoftWarn,
            snap: SnapSettings::default(),
        }
    }

    pub fn from_recovery(document: PresetDocument) -> Self {
        let mut session = Self::new(document);
        session.history.forget_saved_baseline();
        session
    }

    /// Switches `active_scope` without pushing an undo transaction or dirtying the document,
    /// preserving independent indoor and outdoor undo/redo stacks.
    pub fn switch_active_scope(&mut self, scope: ZoneScope) -> Result<Vec<SceneDelta>> {
        if self.history.gesture_active() {
            bail!("Cannot switch scope while an interactive gesture is active");
        }
        if scope == ZoneScope::Exterior && self.document.shell.size.is_single_room() {
            bail!("Single-room housing has no exterior yard");
        }
        if self.document.shell.active_scope == scope {
            self.history.set_active_scope(scope);
            return Ok(Vec::new());
        }
        self.document.shell.active_scope = scope;
        self.history.set_active_scope(scope);
        self.selection.clear();
        Ok(vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::ActiveScopeChanged,
        }])
    }

    pub fn active_scope(&self) -> ZoneScope {
        self.document.shell.active_scope
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    pub fn budget_status(&self, scope: ZoneScope) -> BudgetStatus {
        let objects = self.document.scope_objects(scope);
        let used = objects.len();
        let hidden_count = objects.iter().filter(|o| o.hidden).count();
        let limit = match scope {
            ZoneScope::Interior => self.document.shell.size.interior_slot_cap(),
            ZoneScope::Exterior => self.document.shell.size.exterior_slot_cap(),
        };
        let near_limit = limit > 0 && used.saturating_mul(10) >= limit.saturating_mul(9);
        let over_limit = used > limit;
        BudgetStatus {
            used,
            limit,
            hidden_count,
            near_limit,
            over_limit,
        }
    }

    pub fn select(&mut self, ids: &[ObjectId], mode: SelectionMode, drill_down: bool) {
        let expanded = SelectionState::expand_with_groups(
            &self.document,
            self.active_scope(),
            ids,
            drill_down,
        );
        self.selection.apply(&expanded, mode);
        self.selection.prune(&self.document, self.active_scope());
    }

    pub fn spawn_object(
        &mut self,
        catalog_id: u16,
        item_id: u32,
        transform: Transform3D,
        now_ms: u64,
    ) -> Result<(ObjectId, Vec<SceneDelta>)> {
        let scope = self.active_scope();
        self.check_spawn_budget(scope, 1)?;
        let mut reserved = self.document.reserve_ids();
        let id = reserved.allocate_object_id();
        let obj = PlacedObject {
            id,
            catalog_id,
            item_id,
            transform: transform.sanitized(),
            ..PlacedObject::default()
        };
        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Place furniture",
            None,
            now_ms,
            vec![EditOp::SpawnObjects {
                scope,
                objects: vec![obj],
            }],
        )?;
        reserved.commit(&mut self.document);
        self.selection.apply(&[id], SelectionMode::Replace);
        self.history.set_last_selection_after(&self.selection);
        Ok((id, deltas))
    }

    pub fn delete_selected(&mut self, now_ms: u64) -> Result<(usize, usize, Vec<SceneDelta>)> {
        let scope = self.active_scope();
        let (editable, skipped_locked) = self.selection.partition_editable(&self.document, scope);
        if editable.is_empty() {
            return Ok((0, skipped_locked, Vec::new()));
        }
        let count = editable.len();
        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Delete furniture",
            None,
            now_ms,
            vec![EditOp::RemoveObjects {
                scope,
                ids: editable,
            }],
        )?;
        self.selection.prune(&self.document, scope);
        self.history.set_last_selection_after(&self.selection);
        Ok((count, skipped_locked, deltas))
    }

    pub fn duplicate_selected(&mut self, offset: [f32; 3], now_ms: u64) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let Some(payload) =
            build_clipboard_payload(&self.document, scope, self.selection.ordered_ids())
        else {
            return Ok(Vec::new());
        };
        self.paste_payload(&payload, offset, now_ms)
    }

    pub fn paste_payload(
        &mut self,
        payload: &ClipboardPayload,
        offset: [f32; 3],
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        anyhow::ensure!(
            payload.source_scope == scope,
            "Cannot paste {:?} furniture into {scope:?}",
            payload.source_scope
        );
        self.check_spawn_budget(scope, payload.objects.len())?;
        let mut reserved = self.document.reserve_ids();
        let (objects, groups) = instantiate_from_payload(&mut reserved, payload, offset);
        let new_ids: Vec<ObjectId> = objects.iter().map(|o| o.id).collect();
        let mut ops: Vec<EditOp> = groups
            .into_iter()
            .map(|group| EditOp::UpsertGroup { scope, group })
            .collect();
        ops.push(EditOp::SpawnObjects { scope, objects });
        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Paste furniture",
            None,
            now_ms,
            ops,
        )?;
        reserved.commit(&mut self.document);
        self.selection.apply(&new_ids, SelectionMode::Replace);
        self.history.set_last_selection_after(&self.selection);
        Ok(deltas)
    }

    pub fn spawn_design(
        &mut self,
        design: &CustomDesign,
        anchor_pos: [f32; 3],
        yaw_rad: f32,
        now_ms: u64,
    ) -> Result<(Vec<ObjectId>, Option<GroupId>, Vec<SceneDelta>)> {
        let transforms: Vec<Transform3D> = design
            .items
            .iter()
            .map(|item| instantiate_design_item_transform(item, anchor_pos, yaw_rad))
            .collect();
        self.spawn_design_with_transforms(design, &transforms, now_ms)
    }

    pub fn spawn_design_with_transforms(
        &mut self,
        design: &CustomDesign,
        transforms: &[Transform3D],
        now_ms: u64,
    ) -> Result<(Vec<ObjectId>, Option<GroupId>, Vec<SceneDelta>)> {
        design.require_scope(self.active_scope())?;
        if design.items.is_empty() {
            bail!("Cannot spawn an empty custom design");
        }
        if design.items.len() != transforms.len() {
            bail!("Design transform count mismatch");
        }
        if self.history.gesture_active() {
            bail!("Cannot spawn custom design while an interactive gesture is active");
        }
        let scope = self.active_scope();
        self.check_spawn_budget(scope, design.items.len())?;

        let mut reserved = self.document.reserve_ids();
        let created_group_id = (design.items.len() >= 2).then(|| reserved.allocate_group_id());
        let mut spawned_ids = Vec::with_capacity(design.items.len());
        let mut objects = Vec::with_capacity(design.items.len());
        for (item, &tf) in design.items.iter().zip(transforms.iter()) {
            let id = reserved.allocate_object_id();
            spawned_ids.push(id);
            objects.push(PlacedObject {
                id,
                catalog_id: item.catalog_id,
                item_id: item.item_id,
                transform: tf.sanitized(),
                stain: item.stain,
                material_item_key: item.material_item_key,
                sgb_state: item.sgb_state,
                object_data: item.object_data.clone(),
                vfx_disabled: item.vfx_disabled,
                group_id: created_group_id,
                ..PlacedObject::default()
            });
        }

        let mut ops = Vec::with_capacity(2);
        if let Some(gid) = created_group_id {
            ops.push(EditOp::UpsertGroup {
                scope,
                group: ObjectGroup {
                    id: gid,
                    name: design.name.clone(),
                    ..ObjectGroup::default()
                },
            });
        }
        ops.push(EditOp::SpawnObjects { scope, objects });

        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Place custom design",
            None,
            now_ms,
            ops,
        )?;
        reserved.commit(&mut self.document);
        self.selection.apply(&spawned_ids, SelectionMode::Replace);
        self.history.set_last_selection_after(&self.selection);
        Ok((spawned_ids, created_group_id, deltas))
    }

    pub fn translate_selected(
        &mut self,
        delta_world: [f32; 3],
        space: CoordSpace,
        merge: bool,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        let entries = translate_objects(
            &self.document,
            scope,
            &editable,
            delta_world,
            space,
            self.selection.primary(),
        );
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let merge_key = merge.then_some(MergeKey::Nudge(editable));
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Move furniture",
            merge_key,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport: false,
            }],
        )
    }

    pub fn rotate_selected(
        &mut self,
        delta_rad: f32,
        pivot: RotationPivot,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        let entries = rotate_objects(
            &self.document,
            scope,
            &editable,
            delta_rad,
            pivot,
            self.selection.primary(),
            self.snap,
        );
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Rotate furniture",
            None,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport: false,
            }],
        )
    }

    pub fn align_selected(
        &mut self,
        axis: Axis,
        mode: AlignMode,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        let entries = align_objects(
            &self.document,
            scope,
            &editable,
            axis,
            mode,
            self.selection.primary(),
        );
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Align furniture",
            None,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport: true,
            }],
        )
    }

    pub fn distribute_selected(&mut self, axis: Axis, now_ms: u64) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        let entries = distribute_objects(&self.document, scope, &editable, axis);
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Distribute furniture",
            None,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport: true,
            }],
        )
    }

    pub fn mirror_selected(
        &mut self,
        axis: Axis,
        mirror_rotation: bool,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        let entries = mirror_objects(&self.document, scope, &editable, axis, mirror_rotation);
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Mirror furniture",
            None,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport: true,
            }],
        )
    }

    pub fn dye_selected(&mut self, stain: u8, now_ms: u64) -> Result<Vec<SceneDelta>> {
        self.dye_selected_with_catalog(stain, None, now_ms)
            .map(|(_, deltas)| deltas)
    }

    pub fn dye_selected_with_catalog(
        &mut self,
        stain: u8,
        catalog: Option<&crate::catalog::HousingCatalog>,
        now_ms: u64,
    ) -> Result<(DyeSelectionOutcome, Vec<SceneDelta>)> {
        let scope = self.active_scope();
        let (editable, _) = self.selection.partition_editable(&self.document, scope);
        if editable.is_empty() {
            return Ok((DyeSelectionOutcome::default(), Vec::new()));
        }
        let objects = self.document.scope_objects(scope);
        let mut entries = Vec::with_capacity(editable.len());
        let mut skipped_undyeable = 0usize;
        for id in editable {
            let Some(obj) = objects.iter().find(|o| o.id == id) else {
                continue;
            };
            let dyeable = is_furniture_dyeable(catalog, scope, obj.catalog_id);
            if dyeable || (stain == 0 && obj.stain != 0) {
                entries.push((id, stain));
            } else if stain != 0 {
                skipped_undyeable += 1;
            }
        }
        if entries.is_empty() {
            return Ok((
                DyeSelectionOutcome {
                    applied: 0,
                    skipped_undyeable,
                },
                Vec::new(),
            ));
        }
        let applied = entries.len();
        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Dye furniture",
            None,
            now_ms,
            vec![EditOp::SetStains { scope, entries }],
        )?;
        Ok((
            DyeSelectionOutcome {
                applied,
                skipped_undyeable,
            },
            deltas,
        ))
    }

    pub fn group_selected(&mut self, name: String, now_ms: u64) -> Result<Option<GroupId>> {
        if self.history.gesture_active() {
            bail!("Cannot group while gesture is active");
        }
        let scope = self.active_scope();
        let ids = self.selection.ordered_ids().to_vec();
        if ids.is_empty() {
            return Ok(None);
        }
        let summary = SelectionGroupSummary::from_selection(&self.document, scope, &ids);
        if summary.ungrouped_count == 0 && summary.selected_groups.len() == 1 {
            return Ok(Some(summary.selected_groups[0]));
        }

        let mut reserved = None;
        let (target_gid, created_group, history_label) =
            if let Some(&existing_gid) = summary.selected_groups.first() {
                (existing_gid, None, "Merge into group")
            } else {
                let mut res = self.document.reserve_ids();
                let gid = res.allocate_group_id();
                let group = ObjectGroup {
                    id: gid,
                    name,
                    ..ObjectGroup::default()
                };
                reserved = Some(res);
                (gid, Some(group), "Group furniture")
            };

        let objects = self.document.scope_objects(scope);
        let mut patches = Vec::new();
        let mut reassigned = HashMap::new();
        for &id in &ids {
            if let Some(obj) = objects.iter().find(|o| o.id == id)
                && obj.group_id != Some(target_gid)
            {
                reassigned.insert(id, Some(target_gid));
                patches.push(ObjectFlagsPatch {
                    id,
                    locked: None,
                    hidden: None,
                    vfx_disabled: None,
                    label: None,
                    group_id: Some(Some(target_gid)),
                });
            }
        }
        if created_group.is_none() && patches.is_empty() {
            return Ok(Some(target_gid));
        }

        let emptied = collect_emptied_groups(&self.document, scope, &reassigned, Some(target_gid));
        let target_has_visible = objects.iter().any(|o| {
            let post_gid = reassigned.get(&o.id).copied().unwrap_or(o.group_id);
            post_gid == Some(target_gid) && !o.hidden
        });
        let unhide_target_group = if created_group.is_none() && target_has_visible {
            self.document
                .scope_groups(scope)
                .iter()
                .find(|g| g.id == target_gid && g.hidden)
                .cloned()
                .map(|mut g| {
                    g.hidden = false;
                    g
                })
        } else {
            None
        };
        let mut ops = Vec::new();
        if let Some(group) = created_group.or(unhide_target_group) {
            ops.push(EditOp::UpsertGroup { scope, group });
        }
        if !patches.is_empty() {
            ops.push(EditOp::SetEditorFlags {
                scope,
                entries: patches,
            });
        }
        for gid in emptied {
            ops.push(EditOp::RemoveGroup { scope, id: gid });
        }
        let _ = self.history.execute(
            &mut self.document,
            &self.selection,
            history_label,
            None,
            now_ms,
            ops,
        )?;
        if let Some(res) = reserved {
            res.commit(&mut self.document);
        }
        Ok(Some(target_gid))
    }

    pub fn ungroup_selected(&mut self, now_ms: u64) -> Result<()> {
        let scope = self.active_scope();
        let ids = self.selection.ordered_ids().to_vec();
        if ids.is_empty() {
            return Ok(());
        }
        let objects = self.document.scope_objects(scope);
        let mut patches = Vec::new();
        let mut reassigned = HashMap::new();
        for &id in &ids {
            if let Some(obj) = objects.iter().find(|o| o.id == id)
                && obj.group_id.is_some()
            {
                reassigned.insert(id, None);
                patches.push(ObjectFlagsPatch {
                    id,
                    locked: None,
                    hidden: None,
                    vfx_disabled: None,
                    label: None,
                    group_id: Some(None),
                });
            }
        }
        if patches.is_empty() {
            return Ok(());
        }
        let emptied = collect_emptied_groups(&self.document, scope, &reassigned, None);
        let label = if emptied.is_empty() {
            "Remove from group"
        } else {
            "Ungroup furniture"
        };
        let mut ops = vec![EditOp::SetEditorFlags {
            scope,
            entries: patches,
        }];
        for gid in emptied {
            ops.push(EditOp::RemoveGroup { scope, id: gid });
        }
        let _ = self.history.execute(
            &mut self.document,
            &self.selection,
            label,
            None,
            now_ms,
            ops,
        )?;
        Ok(())
    }

    pub fn set_custom_data(
        &mut self,
        id: ObjectId,
        material_item_key: u16,
        sgb_state: u8,
        object_data: FurnitureObjectData,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let scope = self.active_scope();
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Update item state",
            None,
            now_ms,
            vec![EditOp::SetCustomData {
                scope,
                id,
                material_item_key,
                sgb_state,
                object_data,
            }],
        )
    }

    pub fn set_interior_fixtures(
        &mut self,
        fixtures: StoredHouseInterior,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Change interior fixtures",
            None,
            now_ms,
            vec![EditOp::SetInteriorFixtures {
                fixtures: Box::new(fixtures),
            }],
        )
    }

    pub fn set_exterior_fixtures(
        &mut self,
        fixtures: StoredHouseExterior,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        self.set_exterior_fixtures_with_interior(fixtures, None, now_ms)
    }

    pub fn set_exterior_fixtures_with_interior(
        &mut self,
        fixtures: StoredHouseExterior,
        interior: Option<StoredHouseInterior>,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let mut ops = vec![EditOp::SetExteriorFixtures {
            fixtures: Box::new(fixtures),
        }];
        if let Some(int_fixtures) = interior {
            ops.push(EditOp::SetInteriorFixtures {
                fixtures: Box::new(int_fixtures),
            });
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Change exterior fixtures",
            None,
            now_ms,
            ops,
        )
    }

    pub fn set_exterior_entrance(
        &mut self,
        entrance: crate::housing_scene::ids::ExteriorEntrance,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Change exterior entrance",
            None,
            now_ms,
            vec![EditOp::SetExteriorEntrance { entrance }],
        )
    }

    pub fn set_exterior_surroundings(
        &mut self,
        surroundings: crate::housing_scene::ids::ExteriorSurroundings,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Change exterior surroundings",
            None,
            now_ms,
            vec![EditOp::SetExteriorSurroundings { surroundings }],
        )
    }

    pub fn reset_for_house_size(
        &mut self,
        size: crate::housing_scene::ids::HouseSize,
        district: crate::housing_scene::ids::HousingDistrict,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let deltas = self.history.execute(
            &mut self.document,
            &self.selection,
            "Change house size and reset layout",
            None,
            now_ms,
            vec![EditOp::ResetForHouseSize { size, district }],
        )?;
        self.selection.prune(&self.document, self.active_scope());
        Ok(deltas)
    }

    pub fn set_shell_config(
        &mut self,
        shell: EstateShellConfig,
        adjusted_fixtures: Option<StoredHouseInterior>,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Change house layout",
            None,
            now_ms,
            vec![EditOp::SetShellConfig {
                shell,
                adjusted_fixtures: adjusted_fixtures.map(Box::new),
            }],
        )
    }

    pub fn set_atmosphere(
        &mut self,
        atmosphere: AtmosphereSettings,
        merge: bool,
        now_ms: u64,
    ) -> Result<Vec<SceneDelta>> {
        let changes = command::AtmospherePatch::between(self.document.atmosphere, atmosphere);
        if changes == command::AtmospherePatch::default() {
            return Ok(Vec::new());
        }
        self.history.execute(
            &mut self.document,
            &self.selection,
            "Adjust atmosphere",
            merge.then(|| changes.merge_key()),
            now_ms,
            vec![EditOp::SetAtmosphere { changes }],
        )
    }

    pub fn undo(&mut self) -> Result<Vec<SceneDelta>> {
        let deltas = self.history.undo(&mut self.document, &mut self.selection)?;
        self.selection.prune(&self.document, self.active_scope());
        Ok(deltas)
    }

    pub fn redo(&mut self) -> Result<Vec<SceneDelta>> {
        let deltas = self.history.redo(&mut self.document, &mut self.selection)?;
        self.selection.prune(&self.document, self.active_scope());
        Ok(deltas)
    }

    fn check_spawn_budget(&self, scope: ZoneScope, adding: usize) -> Result<()> {
        let status = self.budget_status(scope);
        let next = status.used.saturating_add(adding);
        if next > HARD_SAFETY_MAX_OBJECTS {
            bail!("Object count ({next}) exceeds hard safety limit ({HARD_SAFETY_MAX_OBJECTS})");
        }
        if self.budget_policy == BudgetPolicy::EnforceLimit && next > status.limit {
            bail!(
                "Object count ({next}) exceeds {} slot cap ({})",
                self.document.shell.size.dir_name(),
                status.limit
            );
        }
        Ok(())
    }
}

fn collect_emptied_groups(
    doc: &PresetDocument,
    scope: ZoneScope,
    reassigned: &HashMap<ObjectId, Option<GroupId>>,
    keep_gid: Option<GroupId>,
) -> Vec<GroupId> {
    let groups = doc.scope_groups(scope);
    let valid_groups: HashSet<GroupId> = groups.iter().map(|g| g.id).collect();
    let objects = doc.scope_objects(scope);

    let mut candidates = HashSet::new();
    let mut member_counts: HashMap<GroupId, usize> = HashMap::new();
    for obj in objects {
        if reassigned.contains_key(&obj.id)
            && let Some(old_gid) = obj.group_id
            && Some(old_gid) != keep_gid
            && valid_groups.contains(&old_gid)
        {
            candidates.insert(old_gid);
        }
        let post_gid = reassigned.get(&obj.id).copied().unwrap_or(obj.group_id);
        if let Some(gid) = post_gid
            && valid_groups.contains(&gid)
        {
            *member_counts.entry(gid).or_insert(0) += 1;
        }
    }

    let mut removed = HashSet::new();
    loop {
        let mut changed = false;
        for &gid in &candidates {
            if removed.contains(&gid) || member_counts.get(&gid).copied().unwrap_or(0) > 0 {
                continue;
            }
            let has_surviving_child = groups
                .iter()
                .any(|g| g.id != gid && !removed.contains(&g.id) && g.parent_id == Some(gid));
            if !has_surviving_child {
                removed.insert(gid);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    groups
        .iter()
        .filter(|g| removed.contains(&g.id))
        .map(|g| g.id)
        .collect()
}
