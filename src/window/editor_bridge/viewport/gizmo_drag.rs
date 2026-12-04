use glam::Vec3;

use super::ViewportEnv;
use crate::editor::document::Transform3D;
use crate::editor::gizmo::{
    GizmoDragInput, axis_dir_for_handle, plane_normal_for_handle, solve_axis_drag,
    solve_gizmo_drag_entries, solve_plane_drag,
};
use crate::housing_scene::ids::ObjectId;
use crate::window::arbitration::GizmoHandle;
use crate::window::drag::End;
use crate::window::editor_bridge::EditorRuntime;
use crate::window::editor_bridge::state::GizmoDragSession;

impl EditorRuntime {
    pub(super) fn begin_gizmo_drag(
        &mut self,
        handle: GizmoHandle,
        start_px: [f32; 2],
        tx_id: u64,
        ctx: &mut ViewportEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let (editable, locked) = self
            .session
            .selection
            .partition_editable(&self.session.document, scope);
        if editable.is_empty() {
            if locked > 0 {
                self.show_warning_toast(
                    self.ui_state
                        .prefs
                        .ui_lang
                        .t("inspector.all_selected_locked"),
                );
            }
            return;
        }
        let Some(basis) = self.compute_gizmo_basis(ctx.camera, ctx.options.scene.show_furniture)
        else {
            return;
        };
        let Some(ray) = self.screen_ray(ctx.camera, start_px) else {
            return;
        };
        let objects = self.session.document.scope_objects(scope);
        let initial_transforms: Vec<(ObjectId, Transform3D)> = editable
            .iter()
            .filter_map(|&id| {
                objects
                    .iter()
                    .find(|o| o.id == id)
                    .map(|o| (id, o.transform))
            })
            .collect();
        if initial_transforms.is_empty() {
            return;
        }
        let anchor_scalar = axis_dir_for_handle(&basis, handle)
            .and_then(|dir| solve_axis_drag(&ray, basis.origin, dir))
            .unwrap_or(0.0);
        let anchor_plane_pt = plane_normal_for_handle(&basis, handle)
            .and_then(|n| solve_plane_drag(&ray, basis.origin, n))
            .unwrap_or(basis.origin);
        let anchor_yaw_vec = solve_plane_drag(&ray, basis.origin, Vec3::Y)
            .map(|p| p - basis.origin)
            .filter(|v| Vec3::new(v.x, 0.0, v.z).length_squared() > 1e-6)
            .unwrap_or(Vec3::X);

        let label = if handle == GizmoHandle::RotateYaw {
            "Rotate furniture"
        } else {
            "Move furniture"
        };
        if !self.begin_transform(ctx.renderer, ctx.assets, ctx.options, label, &editable) {
            return;
        }
        self.prewarm_radii_for_objects(ctx.renderer, ctx.assets, scope, &editable);

        self.viewport.active_gizmo_drag = Some(GizmoDragSession {
            tx_id,
            handle,
            basis,
            ids: editable,
            initial_transforms,
            anchor_scalar,
            anchor_plane_pt,
            anchor_yaw_vec,
            current_yaw_delta: (handle == GizmoHandle::RotateYaw).then_some(0.0),
            current_pos_delta: (handle != GizmoHandle::RotateYaw).then_some([0.0, 0.0, 0.0]),
        });
    }

    pub(super) fn update_gizmo_drag(
        &mut self,
        handle: GizmoHandle,
        cur_px: [f32; 2],
        tx_id: u64,
        ctx: &mut ViewportEnv<'_>,
    ) {
        if !ctx.options.scene.show_furniture {
            self.cancel_gizmo_drag(tx_id, ctx);
            return;
        }
        let Some(ray) = self.screen_ray(ctx.camera, cur_px) else {
            return;
        };
        let snap = self.session.snap;
        let entries = {
            let Some(drag) = self.viewport.active_gizmo_drag.as_mut() else {
                return;
            };
            if drag.tx_id != tx_id {
                return;
            }
            let input = GizmoDragInput {
                basis: &drag.basis,
                initial_transforms: &drag.initial_transforms,
                anchor_scalar: drag.anchor_scalar,
                anchor_plane_pt: drag.anchor_plane_pt,
                anchor_yaw_vec: drag.anchor_yaw_vec,
            };
            let Some(sol) = solve_gizmo_drag_entries(&input, handle, &ray, snap) else {
                return;
            };
            drag.current_yaw_delta = sol.yaw_delta;
            drag.current_pos_delta = sol.pos_delta;
            sol.entries
        };
        self.preview_transform(ctx.renderer, ctx.assets, ctx.options, entries);
        if self.viewport.active_gizmo_drag.is_none() {
            ctx.drag.end(ctx.hwnd, End::Cancelled);
        }
    }

    pub(super) fn commit_gizmo_drag(&mut self, tx_id: u64, ctx: &mut ViewportEnv<'_>) {
        if !ctx.options.scene.show_furniture {
            self.cancel_gizmo_drag(tx_id, ctx);
            return;
        }
        let Some(drag) = self.viewport.active_gizmo_drag.take() else {
            return;
        };
        if drag.tx_id != tx_id {
            self.viewport.active_gizmo_drag = Some(drag);
            return;
        }
        self.finish_transform_drag(
            ctx.renderer,
            ctx.assets,
            ctx.options,
            &drag.initial_transforms,
            true,
        );
    }

    pub(super) fn cancel_gizmo_drag(&mut self, tx_id: u64, ctx: &mut ViewportEnv<'_>) {
        let Some(drag) = self.viewport.active_gizmo_drag.take() else {
            return;
        };
        if drag.tx_id != tx_id {
            self.viewport.active_gizmo_drag = Some(drag);
            return;
        }
        self.finish_transform_drag(
            ctx.renderer,
            ctx.assets,
            ctx.options,
            &drag.initial_transforms,
            false,
        );
    }
}
