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
use crate::renderer::editor_overlay::{GhostPreviewSpec, GhostVisualStatus};
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::ids::{ObjectId, ZoneScope};

impl EditorRuntime {
    pub(super) fn item_category(&self, scope: ZoneScope, catalog_id: u16) -> PlacementCategory {
        if let Some(entry) = self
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
        renderer: &Renderer,
        scope: ZoneScope,
        catalog_id: u16,
        tf: Transform3D,
    ) -> ShellCollisionStatus {
        let radius = renderer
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
        check_shell_fixture_collision(input, renderer.shell_collision())
    }

    pub(super) fn build_drag_collision_ghosts(&self, renderer: &Renderer) -> Vec<GhostPreviewSpec> {
        let drag_ids: &[ObjectId] = if let Some(drag) = self.active_gizmo_drag.as_ref() {
            &drag.ids
        } else if !self.active_gesture_ids.is_empty() {
            &self.active_gesture_ids
        } else {
            return Vec::new();
        };
        let scope = self.session.active_scope();
        let objects = self.session.document.scope_objects(scope);
        let mut ghosts = Vec::new();
        for &id in drag_ids {
            let Some(obj) = objects.iter().find(|o| o.id == id && !o.hidden) else {
                continue;
            };
            if self
                .check_object_shell_collision(renderer, scope, obj.catalog_id, obj.transform)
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
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) {
        if catalog_id != 0 {
            let _ = renderer.resolve_catalog_collision_radius(assets, scope, catalog_id);
        }
    }

    pub(super) fn prewarm_radii_for_objects(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        ids: &[ObjectId],
    ) {
        let mut seen = HashSet::new();
        let objects = self.session.document.scope_objects(scope);
        for &id in ids {
            if let Some(obj) = objects.iter().find(|o| o.id == id)
                && seen.insert(obj.catalog_id)
            {
                self.prewarm_catalog_radius(renderer, assets, scope, obj.catalog_id);
            }
        }
    }

    pub(super) fn prewarm_radii_for_design(
        &self,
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
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
        tf: Transform3D,
        anchor_hint: Option<Vec3>,
    ) -> Option<(Transform3D, bool)> {
        let radius = renderer.resolve_catalog_collision_radius(assets, scope, catalog_id);
        let input = ShellCollisionCheckInput {
            pos: Vec3::from_array(tf.pos),
            yaw_rad: tf.rotation_rad,
            scope,
            size: self.session.document.shell.size,
            category: self.item_category(scope, catalog_id),
            radius,
        };
        let shell = renderer.shell_collision();
        if !check_shell_fixture_collision(input, shell).is_colliding() {
            return Some((tf, false));
        }
        let snapped = resolve_forced_shell_snap(input, shell, anchor_hint)?;
        Some((snapped, true))
    }

    fn snap_entries_if_colliding(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        entries: &[(ObjectId, Transform3D)],
        anchors: &HashMap<ObjectId, Vec3>,
    ) -> Option<Vec<(ObjectId, Transform3D)>> {
        let objects = self.session.document.scope_objects(scope);
        entries
            .iter()
            .map(|&(id, tf)| {
                let object = objects.iter().find(|obj| obj.id == id && !obj.locked)?;
                let (corrected, _) = self.snap_transform_if_colliding(
                    renderer,
                    assets,
                    scope,
                    object.catalog_id,
                    tf,
                    anchors.get(&id).copied(),
                )?;
                Some((id, corrected))
            })
            .collect()
    }

    fn plan_gesture_corrections(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        initial: &[(ObjectId, Transform3D)],
    ) -> Option<Vec<(ObjectId, Transform3D)>> {
        let scope = self.session.active_scope();
        let objects = self.session.document.scope_objects(scope);
        let by_id: HashMap<_, _> = objects.iter().map(|obj| (obj.id, obj)).collect();
        if initial
            .iter()
            .all(|(id, start)| by_id.get(id).is_some_and(|obj| obj.transform == *start))
        {
            return Some(Vec::new());
        }
        let mut corrections = Vec::new();
        for &(id, start) in initial {
            let object = by_id.get(&id).filter(|o| !o.locked)?;
            let (tf, corrected) = self.snap_transform_if_colliding(
                renderer,
                assets,
                scope,
                object.catalog_id,
                object.transform,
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
        let now = self.now_ms();
        let result = self.session.finish_placement_gesture(
            initial,
            &mut self.moved_ids_pending_wall_attach,
            plan,
            now,
        );
        let deltas = match result {
            Ok(deltas) => deltas,
            Err(error) => {
                self.show_warning_toast(format!("{error:#}"));
                let Ok(deltas) = self.session.finish_placement_gesture(
                    initial,
                    &mut self.moved_ids_pending_wall_attach,
                    None,
                    now,
                ) else {
                    return;
                };
                deltas
            }
        };
        self.apply_deltas_and_sync(renderer, assets, options, &deltas);
    }

    pub(super) fn show_placement_failure(&mut self) {
        self.show_warning_toast(self.ui_state.ui_lang.pick(
            "충돌하지 않는 배치 위치를 찾을 수 없습니다.",
            "Could not find a placement clear of the room or plot.",
            "衝突のない配置位置が見つかりません。",
        ));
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
        if let Ok(deltas) = self.session.history.execute(
            &mut self.session.document,
            &self.session.selection,
            label,
            merge_key,
            now_ms,
            vec![EditOp::SetTransforms {
                scope,
                entries,
                teleport,
            }],
        ) {
            self.apply_deltas_and_sync(env.renderer, env.assets, env.options, &deltas);
        }
    }

    pub(super) fn resolve_design_spawn_transforms(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        design: &CustomDesign,
        anchor: [f32; 3],
        yaw_rad: f32,
        camera_pos: Vec3,
    ) -> Option<Vec<Transform3D>> {
        let scope = self.session.active_scope();
        let inputs = design
            .items
            .iter()
            .map(|item| {
                let tf = instantiate_design_item_transform(item, anchor, yaw_rad);
                ShellCollisionCheckInput {
                    pos: tf.pos.into(),
                    yaw_rad: tf.rotation_rad,
                    scope,
                    size: self.session.document.shell.size,
                    category: self.item_category(scope, item.catalog_id),
                    radius: renderer.resolve_catalog_collision_radius(
                        assets,
                        scope,
                        item.catalog_id,
                    ),
                }
            })
            .collect::<Vec<_>>();
        plan_design_shell_snap(&inputs, renderer.shell_collision(), camera_pos)
    }
}
