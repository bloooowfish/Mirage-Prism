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
    check_shell_fixture_collision, resolve_forced_shell_snap,
};
use crate::i18n::UiLanguage;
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

    pub(super) fn show_shell_snap_toast(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let msg = match self.ui_state.ui_lang {
            UiLanguage::Ko if count == 1 => {
                "내외장재 충돌 감지 · 정상 설치 위치로 이동했습니다.".to_owned()
            }
            UiLanguage::Ko => {
                format!("내외장재 충돌 감지 · {count}개 항목을 정상 설치 위치로 이동했습니다.")
            }
            UiLanguage::En if count == 1 => {
                "Shell collision detected · Moved to nearest valid position.".to_owned()
            }
            UiLanguage::En => {
                format!("Shell collision detected · Moved {count} item(s) to valid positions.")
            }
            UiLanguage::Ja if count == 1 => {
                "外装・内装との干渉を検知 · 配置可能な位置へ移動しました。".to_owned()
            }
            UiLanguage::Ja => {
                format!("外装・内装との干渉を検知 · {count}件を配置可能な位置へ移動しました。")
            }
        };
        self.show_warning_toast(msg);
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
    ) -> (Transform3D, bool) {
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
            return (tf, false);
        }
        let snapped = resolve_forced_shell_snap(input, shell, anchor_hint);
        (snapped, true)
    }

    pub(super) fn snap_entries_if_colliding(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        entries: Vec<(ObjectId, Transform3D)>,
        anchors: &HashMap<ObjectId, Vec3>,
    ) -> (Vec<(ObjectId, Transform3D)>, usize) {
        let objects = self.session.document.scope_objects(scope);
        let mut out = Vec::with_capacity(entries.len());
        let mut snapped_count = 0usize;
        for (id, tf) in entries {
            let Some(catalog_id) = objects.iter().find(|o| o.id == id).map(|o| o.catalog_id) else {
                out.push((id, tf));
                continue;
            };
            let (next_tf, did_snap) = self.snap_transform_if_colliding(
                renderer,
                assets,
                scope,
                catalog_id,
                tf,
                anchors.get(&id).copied(),
            );
            if did_snap {
                snapped_count += 1;
            }
            out.push((id, next_tf));
        }
        (out, snapped_count)
    }

    pub(super) fn snap_active_gesture_before_commit(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        initial: &[(ObjectId, Transform3D)],
        ids: &[ObjectId],
    ) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let scope = self.session.active_scope();
        let anchors: HashMap<ObjectId, Vec3> = initial
            .iter()
            .map(|&(id, tf)| (id, Vec3::from_array(tf.pos)))
            .collect();
        let current_entries: Vec<(ObjectId, Transform3D)> = {
            let objects = self.session.document.scope_objects(scope);
            ids.iter()
                .filter_map(|&id| {
                    objects
                        .iter()
                        .find(|o| o.id == id && !o.locked)
                        .map(|o| (id, o.transform))
                })
                .collect()
        };
        if current_entries.is_empty() {
            return 0;
        }
        let (snapped_entries, snapped_count) =
            self.snap_entries_if_colliding(renderer, assets, scope, current_entries, &anchors);
        if snapped_count == 0 {
            return 0;
        }
        if let Ok(deltas) = self.session.history.preview_gesture(
            &mut self.session.document,
            vec![EditOp::SetTransforms {
                scope,
                entries: snapped_entries,
                teleport: false,
            }],
        ) {
            self.apply_deltas_and_sync(renderer, assets, options, &deltas);
            self.show_shell_snap_toast(snapped_count);
        }
        snapped_count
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
        let (entries, snapped_count) =
            self.snap_entries_if_colliding(env.renderer, env.assets, scope, raw_entries, &anchors);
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
            if snapped_count > 0 {
                self.show_shell_snap_toast(snapped_count);
            }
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
    ) -> (Vec<Transform3D>, usize) {
        let scope = self.session.active_scope();
        let raw: Vec<Transform3D> = design
            .items
            .iter()
            .map(|item| instantiate_design_item_transform(item, anchor, yaw_rad))
            .collect();

        let mut colliding_indices = Vec::new();
        for (idx, (item, &tf)) in design.items.iter().zip(raw.iter()).enumerate() {
            let radius = renderer.resolve_catalog_collision_radius(assets, scope, item.catalog_id);
            let input = ShellCollisionCheckInput {
                pos: Vec3::from_array(tf.pos),
                yaw_rad: tf.rotation_rad,
                scope,
                size: self.session.document.shell.size,
                category: self.item_category(scope, item.catalog_id),
                radius,
            };
            if check_shell_fixture_collision(input, renderer.shell_collision()).is_colliding() {
                colliding_indices.push((idx, input));
            }
        }
        if colliding_indices.is_empty() {
            return (raw, 0);
        }

        // Try shifting the whole design rigidly by the largest snap delta first.
        let mut best_delta = Vec3::ZERO;
        let mut best_len_sq = 0.0f32;
        for &(_, input) in &colliding_indices {
            let snapped =
                resolve_forced_shell_snap(input, renderer.shell_collision(), Some(camera_pos));
            let d = Vec3::from_array(snapped.pos) - input.pos;
            let len_sq = d.length_squared();
            if len_sq > best_len_sq {
                best_len_sq = len_sq;
                best_delta = d;
            }
        }

        let shifted_anchor = [
            anchor[0] + best_delta.x,
            anchor[1] + best_delta.y,
            anchor[2] + best_delta.z,
        ];
        let shifted: Vec<Transform3D> = design
            .items
            .iter()
            .map(|item| instantiate_design_item_transform(item, shifted_anchor, yaw_rad))
            .collect();
        let shift_valid = design.items.iter().zip(shifted.iter()).all(|(item, &tf)| {
            let radius = renderer.resolve_catalog_collision_radius(assets, scope, item.catalog_id);
            let input = ShellCollisionCheckInput {
                pos: Vec3::from_array(tf.pos),
                yaw_rad: tf.rotation_rad,
                scope,
                size: self.session.document.shell.size,
                category: self.item_category(scope, item.catalog_id),
                radius,
            };
            !check_shell_fixture_collision(input, renderer.shell_collision()).is_colliding()
        });
        if shift_valid {
            return (shifted, colliding_indices.len());
        }

        let mut per_item = raw;
        let mut snapped_count = 0usize;
        for (idx, _) in colliding_indices {
            let catalog_id = design.items[idx].catalog_id;
            let (next_tf, did_snap) = self.snap_transform_if_colliding(
                renderer,
                assets,
                scope,
                catalog_id,
                per_item[idx],
                Some(camera_pos),
            );
            if did_snap {
                per_item[idx] = next_tf;
                snapped_count += 1;
            }
        }
        (per_item, snapped_count)
    }
}
