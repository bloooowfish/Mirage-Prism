use std::collections::{HashMap, HashSet};

use glam::Vec3;

use super::EditorRuntime;
use super::commands::CommandDispatchEnv;
use crate::assets::GameAssets;
use crate::catalog::types::PlacementCategory;
use crate::editor::command::{EditOp, MergeKey};
use crate::editor::designs::{CustomDesign, instantiate_design_item_transform};
use crate::editor::document::Transform3D;
use crate::editor::shell_collision::{
    DEFAULT_ITEM_COLLISION_RADIUS, ShellCollisionCheckInput, ShellCollisionStatus,
    check_shell_fixture_collision, plan_design_shell_snap, resolve_forced_shell_snap,
};
use crate::editor_overlay::{GhostPreviewSpec, GhostVisualStatus};
use crate::housing_scene::ids::{ObjectId, ZoneScope};
use crate::renderer::{RenderOptions, Renderer};

impl EditorRuntime {
    pub(super) fn item_category(&self, scope: ZoneScope, catalog_id: u16) -> PlacementCategory {
        if let Some(entry) = self
            .assets
            .catalog
            .as_ref()
            .and_then(|c| c.furniture_by_catalog(scope, catalog_id))
        {
            return entry.category;
        }
        match scope {
            ZoneScope::Interior => PlacementCategory::Floor,
            ZoneScope::Exterior => PlacementCategory::OutdoorFurnishing,
        }
    }

    pub(super) fn check_object_shell_collision(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
        tf: Transform3D,
    ) -> ShellCollisionStatus {
        let radius = self
            .live
            .cached_catalog_collision_radius(scope, catalog_id)
            .unwrap_or(DEFAULT_ITEM_COLLISION_RADIUS);
        let input = ShellCollisionCheckInput {
            pos: Vec3::from_array(tf.pos),
            yaw_rad: tf.rotation_rad,
            scope,
            size: self.session.document.shell.size,
            category: self.item_category(scope, catalog_id),
            radius,
        };
        check_shell_fixture_collision(input, self.live.shell_collision())
    }

    pub(super) fn build_drag_collision_ghosts(&self) -> Vec<GhostPreviewSpec> {
        let drag_ids: &[ObjectId] = if let Some(drag) = self.viewport.active_gizmo_drag.as_ref() {
            &drag.ids
        } else if !self.viewport.active_gesture_ids.is_empty() {
            &self.viewport.active_gesture_ids
        } else {
            return Vec::new();
        };
        let scope = self.session.active_scope();
        let objects = self.session.document.scope_objects(scope);
        let mut ghosts = Vec::new();
        if drag_ids.len() == 1 {
            let id = drag_ids[0];
            if let Some(obj) = objects.iter().find(|o| o.id == id && !o.hidden)
                && self
                    .check_object_shell_collision(scope, obj.catalog_id, obj.transform)
                    .is_colliding()
            {
                ghosts.push(GhostPreviewSpec {
                    catalog_id: obj.catalog_id,
                    scope,
                    world: obj.transform.to_mat4(),
                    status: GhostVisualStatus::Invalid,
                    overlay_existing: true,
                });
            }
            return ghosts;
        }
        let drag_set: HashSet<ObjectId> = drag_ids.iter().copied().collect();
        for obj in objects {
            if obj.hidden || !drag_set.contains(&obj.id) {
                continue;
            }
            if self
                .check_object_shell_collision(scope, obj.catalog_id, obj.transform)
                .is_colliding()
            {
                ghosts.push(GhostPreviewSpec {
                    catalog_id: obj.catalog_id,
                    scope,
                    world: obj.transform.to_mat4(),
                    status: GhostVisualStatus::Invalid,
                    overlay_existing: true,
                });
            }
        }
        ghosts
    }

    pub(super) fn prewarm_catalog_radius(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) {
        if catalog_id != 0 {
            let _ = self
                .live
                .resolve_catalog_collision_radius(renderer, assets, scope, catalog_id);
        }
    }

    pub(super) fn prewarm_radii_for_objects(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        ids: &[ObjectId],
    ) {
        let mut seen = HashSet::new();
        let catalog_ids: Vec<u16> = {
            let objects = self.session.document.scope_objects(scope);
            ids.iter()
                .filter_map(|&id| {
                    objects
                        .iter()
                        .find(|o| o.id == id)
                        .map(|o| o.catalog_id)
                        .filter(|&cid| seen.insert(cid))
                })
                .collect()
        };
        for catalog_id in catalog_ids {
            self.prewarm_catalog_radius(renderer, assets, scope, catalog_id);
        }
    }

    pub(super) fn prewarm_radii_for_design(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        design: &CustomDesign,
    ) {
        let mut seen = HashSet::new();
        for item in &design.items {
            if seen.insert(item.catalog_id) {
                self.prewarm_catalog_radius(renderer, assets, scope, item.catalog_id);
            }
        }
    }

    pub(super) fn snap_transform_if_colliding(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
        tf: Transform3D,
        anchor_hint: Option<Vec3>,
    ) -> Option<(Transform3D, bool)> {
        let radius = self
            .live
            .resolve_catalog_collision_radius(renderer, assets, scope, catalog_id);
        let input = ShellCollisionCheckInput {
            pos: Vec3::from_array(tf.pos),
            yaw_rad: tf.rotation_rad,
            scope,
            size: self.session.document.shell.size,
            category: self.item_category(scope, catalog_id),
            radius,
        };
        let shell = self.live.shell_collision();
        if !check_shell_fixture_collision(input, shell).is_colliding() {
            return Some((tf, false));
        }
        let snapped = resolve_forced_shell_snap(input, shell, anchor_hint)?;
        Some((snapped, true))
    }

    fn snap_multi_entries_rigidly(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        entries: &[(ObjectId, Transform3D)],
        anchor: Vec3,
    ) -> Option<Vec<(ObjectId, Transform3D)>> {
        let size = self.session.document.shell.size;
        let items: Vec<(Transform3D, u16, PlacementCategory)> = {
            let objects = self.session.document.scope_objects(scope);
            let mut out = Vec::with_capacity(entries.len());
            for &(id, tf) in entries {
                let object = objects.iter().find(|obj| obj.id == id && !obj.locked)?;
                out.push((
                    tf,
                    object.catalog_id,
                    self.item_category(scope, object.catalog_id),
                ));
            }
            out
        };
        let mut inputs = Vec::with_capacity(items.len());
        for (tf, catalog_id, category) in items {
            inputs.push(ShellCollisionCheckInput {
                pos: tf.pos.into(),
                yaw_rad: tf.rotation_rad,
                scope,
                size,
                category,
                radius: self
                    .live
                    .resolve_catalog_collision_radius(renderer, assets, scope, catalog_id),
            });
        }
        let snapped = plan_design_shell_snap(&inputs, self.live.shell_collision(), anchor)?;
        Some(
            entries
                .iter()
                .zip(snapped)
                .map(|(&(id, _), tf)| (id, tf))
                .collect(),
        )
    }

    fn snap_entries_if_colliding(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        entries: &[(ObjectId, Transform3D)],
        anchors: &HashMap<ObjectId, Vec3>,
    ) -> Option<Vec<(ObjectId, Transform3D)>> {
        if entries.len() > 1 {
            let anchor_sum: Vec3 = entries
                .iter()
                .map(|(id, tf)| anchors.get(id).copied().unwrap_or_else(|| tf.pos.into()))
                .sum();
            let anchor = anchor_sum / (entries.len() as f32);
            return self.snap_multi_entries_rigidly(renderer, assets, scope, entries, anchor);
        }
        let items: Vec<(ObjectId, Transform3D, u16)> = {
            let objects = self.session.document.scope_objects(scope);
            let mut out = Vec::with_capacity(entries.len());
            for &(id, tf) in entries {
                let object = objects.iter().find(|obj| obj.id == id && !obj.locked)?;
                out.push((id, tf, object.catalog_id));
            }
            out
        };
        items
            .into_iter()
            .map(|(id, tf, catalog_id)| {
                let (corrected, _) = self.snap_transform_if_colliding(
                    renderer,
                    assets,
                    scope,
                    catalog_id,
                    tf,
                    anchors.get(&id).copied(),
                )?;
                Some((id, corrected))
            })
            .collect()
    }

    fn plan_gesture_corrections(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        initial: &[(ObjectId, Transform3D)],
    ) -> Option<Vec<(ObjectId, Transform3D)>> {
        let scope = self.session.active_scope();
        let (unchanged, multi_plan, single_items) = {
            let objects = self.session.document.scope_objects(scope);
            let by_id: HashMap<_, _> = objects.iter().map(|obj| (obj.id, obj)).collect();
            if initial
                .iter()
                .all(|(id, start)| by_id.get(id).is_some_and(|obj| obj.transform == *start))
            {
                (true, None, Vec::new())
            } else if initial.len() > 1 {
                let mut entries = Vec::with_capacity(initial.len());
                let mut anchor_sum = Vec3::ZERO;
                for &(id, start) in initial {
                    let object = by_id.get(&id).filter(|o| !o.locked)?;
                    entries.push((id, object.transform));
                    anchor_sum += Vec3::from_array(start.pos);
                }
                let anchor = anchor_sum / (initial.len() as f32);
                (false, Some((entries, anchor)), Vec::new())
            } else {
                let mut singles = Vec::with_capacity(initial.len());
                for &(id, start) in initial {
                    let object = by_id.get(&id).filter(|o| !o.locked)?;
                    singles.push((id, object.catalog_id, object.transform, start));
                }
                (false, None, singles)
            }
        };
        if unchanged {
            return Some(Vec::new());
        }
        if let Some((entries, anchor)) = multi_plan {
            let snapped =
                self.snap_multi_entries_rigidly(renderer, assets, scope, &entries, anchor)?;
            return Some(
                entries
                    .into_iter()
                    .zip(snapped)
                    .filter_map(|((_, current), (id, next))| {
                        (next != current).then_some((id, next))
                    })
                    .collect(),
            );
        }
        let mut corrections = Vec::new();
        for (id, catalog_id, current_tf, start) in single_items {
            let (tf, corrected) = self.snap_transform_if_colliding(
                renderer,
                assets,
                scope,
                catalog_id,
                current_tf,
                Some(start.pos.into()),
            )?;
            if corrected {
                corrections.push((id, tf));
            }
        }
        Some(corrections)
    }

    pub(super) fn finish_transform_drag(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        initial: &[(ObjectId, Transform3D)],
        commit: bool,
    ) {
        let plan = if commit {
            self.plan_gesture_corrections(renderer, assets, initial)
        } else {
            None
        };
        if commit && plan.is_none() {
            self.show_placement_failure();
        }
        let mut pending_attach = self.viewport.moved_ids_pending_wall_attach.clone();
        let now = self.now_ms();
        let result = self
            .session
            .finish_placement_gesture(initial, &mut pending_attach, plan, now)
            .and_then(|deltas| self.sync_session_deltas(renderer, assets, options, &deltas));
        match result {
            Ok(()) => {
                self.gesture_checkpoint = None;
                self.viewport.moved_ids_pending_wall_attach = pending_attach;
            }
            Err(error) => self.abandon_transform(renderer, assets, error),
        }
    }

    pub(super) fn show_placement_failure(&mut self) {
        self.show_warning_toast(
            self.ui_state
                .prefs
                .ui_lang
                .t("shell_snap.placement_out_of_bounds"),
        );
    }

    pub(super) fn execute_snapped_transforms(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        label: &str,
        merge_key: Option<MergeKey>,
        teleport: bool,
        raw_entries: Vec<(ObjectId, Transform3D)>,
    ) {
        if raw_entries.is_empty() {
            return;
        }
        let scope = self.session.active_scope();
        let anchors: HashMap<ObjectId, Vec3> = self
            .session
            .document
            .scope_objects(scope)
            .iter()
            .map(|o| (o.id, Vec3::from_array(o.transform.pos)))
            .collect();
        let Some(entries) =
            self.snap_entries_if_colliding(env.renderer, env.assets, scope, &raw_entries, &anchors)
        else {
            self.show_placement_failure();
            return;
        };
        let now_ms = self.now_ms();
        self.edit_scene(env.renderer, env.assets, env.options, |session| {
            session.history.execute(
                &mut session.document,
                &session.selection,
                label,
                merge_key,
                now_ms,
                vec![EditOp::SetTransforms {
                    scope,
                    entries,
                    teleport,
                }],
            )
        });
    }

    pub(super) fn resolve_design_spawn_transforms(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        design: &CustomDesign,
        anchor: [f32; 3],
        yaw_rad: f32,
        camera_pos: Vec3,
    ) -> Option<Vec<Transform3D>> {
        let scope = self.session.active_scope();
        let size = self.session.document.shell.size;
        let items: Vec<(Transform3D, u16, PlacementCategory)> = design
            .items
            .iter()
            .map(|item| {
                (
                    instantiate_design_item_transform(item, anchor, yaw_rad),
                    item.catalog_id,
                    self.item_category(scope, item.catalog_id),
                )
            })
            .collect();
        let inputs = items
            .into_iter()
            .map(|(tf, catalog_id, category)| ShellCollisionCheckInput {
                pos: tf.pos.into(),
                yaw_rad: tf.rotation_rad,
                scope,
                size,
                category,
                radius: self
                    .live
                    .resolve_catalog_collision_radius(renderer, assets, scope, catalog_id),
            })
            .collect::<Vec<_>>();
        plan_design_shell_snap(&inputs, self.live.shell_collision(), camera_pos)
    }
}
