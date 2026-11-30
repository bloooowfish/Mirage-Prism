use crate::editor::designs::PlacementTarget;
use egui::PointerButton;
use glam::{Mat4, Vec3};
use windows::Win32::Foundation::HWND;

use super::{EditorRuntime, GhostHoverState, GizmoDragSession};
use crate::assets::GameAssets;
use crate::editor::document::{Transform3D, normalize_yaw};
use crate::editor::gizmo::{
    GizmoBasis, hit_test_gizmo_2d, solve_axis_drag, solve_plane_drag, solve_yaw_drag,
};
use crate::editor::picking::PickRay;
use crate::editor::selection::{SelectionMode, SelectionState};
use crate::editor::transforms::{selection_centroid, snap_position, snap_yaw};
use crate::housing_scene::ids::{
    ExteriorSurroundings, FixtureSlot, HouseSize, ObjectId, SceneOwner, ZoneScope,
};
use crate::renderer::camera::{Camera, MOVE_SPEED_MAX, MOVE_SPEED_MIN, MOVE_SPEED_STEP};
use crate::renderer::{RenderOptions, Renderer};
use crate::ui::UiOverlay;
use crate::ui::editor::fixtures_drawer::floors_for_size;
use crate::ui::editor::{BottomDockTab, EditorUiState, FixtureFloorTab};
use crate::window::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CaptureMode, GhostState, GizmoHandle, InteractionState,
    KeyMods, MouseBtn, PickSelectOp, WorkspaceMode,
};
use crate::window::drag::{Button, DragState, End};

#[cfg(test)]
#[path = "../../tests/sqpack/viewport_visibility.rs"]
mod visibility_tests;

pub(in crate::window) struct ViewportEnv<'a> {
    pub hwnd: HWND,
    pub drag: &'a DragState,
    pub renderer: &'a mut Renderer,
    pub assets: &'a mut GameAssets,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub ui: &'a mut UiOverlay,
    pub camera_locked: bool,
}

impl EditorRuntime {
    pub(in crate::window) fn handle_mouse_button(
        &mut self,
        px: [f32; 2],
        btn: MouseBtn,
        down: bool,
        mods: KeyMods,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.last_mouse_px = px;
        let ptr_btn = mouse_to_pointer_btn(btn);
        let event = if down {
            let ui_wants_pointer = ctx.ui.wants_pointer_at(px);
            let (gizmo_hit, object_hit) = if self.arbitrator.mode() == WorkspaceMode::Edit
                && !ui_wants_pointer
                && btn == MouseBtn::Left
                && !mods.alt
                && matches!(self.arbitrator.state(), InteractionState::Idle)
            {
                self.pick_viewport_lmb_down(px, ctx)
            } else {
                (None, None)
            };
            let (orbit_pivot, orbit_distance) = self.compute_orbit_pivot(ctx.camera);
            ArbitrationEvent::MouseDown {
                btn,
                px,
                mods,
                ui_wants_pointer,
                gizmo_hit,
                object_hit,
                orbit_pivot,
                orbit_distance,
            }
        } else {
            ArbitrationEvent::MouseUp { btn, px, mods }
        };
        let forward_click = Some((px, ptr_btn, down));
        self.handle_arbitration_event(event, Some(btn), forward_click, ctx);
    }

    pub(in crate::window) fn handle_mouse_move(&mut self, px: [f32; 2], ctx: &mut ViewportEnv<'_>) {
        self.last_mouse_px = px;
        self.handle_arbitration_event(ArbitrationEvent::MouseMove { px }, None, None, ctx);
        if self.arbitrator.mode() == WorkspaceMode::Edit
            && matches!(self.arbitrator.state(), InteractionState::Idle)
            && !ctx.ui.wants_pointer_at(px)
        {
            self.update_idle_hover(px, ctx);
        } else if !matches!(self.arbitrator.state(), InteractionState::GizmoDrag { .. }) {
            self.hovered_gizmo_handle = None;
            self.hovered_owner = None;
        }
    }

    pub(in crate::window) fn handle_raw_mouse_delta(
        &mut self,
        dx: f32,
        dy: f32,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.handle_arbitration_event(ArbitrationEvent::RawMouseDelta { dx, dy }, None, None, ctx);
    }

    pub(in crate::window) fn handle_mouse_wheel(
        &mut self,
        px: [f32; 2],
        delta: f32,
        mods: KeyMods,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.last_mouse_px = px;
        let ui_wants_pointer = ctx.ui.wants_pointer_at(px);
        let effects = self.arbitrator.handle(ArbitrationEvent::Wheel {
            delta,
            mods,
            ui_wants_pointer,
        });
        for effect in effects {
            if matches!(effect, ArbitrationEffect::ForwardToUi) {
                ctx.ui.on_mouse_move(px[0], px[1]);
                ctx.ui.on_mouse_wheel(delta);
            } else {
                self.apply_effect(effect, None, None, ctx);
            }
        }
    }

    pub(in crate::window) fn handle_arbitration_event(
        &mut self,
        event: ArbitrationEvent,
        trigger_btn: Option<MouseBtn>,
        forward_click: Option<([f32; 2], PointerButton, bool)>,
        ctx: &mut ViewportEnv<'_>,
    ) {
        let effects = self.arbitrator.handle(event);
        for effect in effects {
            self.apply_effect(effect, trigger_btn, forward_click, ctx);
        }
    }

    fn apply_effect(
        &mut self,
        effect: ArbitrationEffect,
        trigger_btn: Option<MouseBtn>,
        forward_click: Option<([f32; 2], PointerButton, bool)>,
        ctx: &mut ViewportEnv<'_>,
    ) {
        match effect {
            ArbitrationEffect::SetCapture(mode) => {
                apply_capture_mode(ctx.hwnd, ctx.drag, mode, trigger_btn);
            }
            ArbitrationEffect::ForwardToUi => {
                if let Some((px, btn, down)) = forward_click {
                    ctx.ui.on_mouse_button(px[0], px[1], btn, down);
                }
            }
            ArbitrationEffect::BeginGizmoTx {
                handle,
                start_px,
                tx_id,
            } => {
                self.begin_gizmo_drag(handle, start_px, tx_id, ctx);
                if self.active_gizmo_drag.is_none() {
                    self.arbitrator.handle(ArbitrationEvent::CaptureLost);
                    ctx.drag.end(ctx.hwnd, End::Cancelled);
                }
            }
            ArbitrationEffect::UpdateGizmoDrag {
                handle,
                cur_px,
                tx_id,
            } => self.update_gizmo_drag(handle, cur_px, tx_id, ctx),
            ArbitrationEffect::CommitGizmoTx(tx_id) => self.commit_gizmo_drag(tx_id, ctx),
            ArbitrationEffect::CancelGizmoTx(tx_id) => self.cancel_gizmo_drag(tx_id, ctx),
            ArbitrationEffect::PickClick {
                hit,
                op,
                cycle_index,
                ..
            } => self.apply_pick_click(hit, op, cycle_index, ctx),
            ArbitrationEffect::UpdateMarquee { start_px, cur_px } => {
                self.active_marquee = Some((start_px, cur_px));
            }
            ArbitrationEffect::CommitMarquee {
                start_px,
                end_px,
                mods,
            } => self.commit_marquee(start_px, end_px, mods, ctx),
            ArbitrationEffect::UpdateGhostHover { px, ghost } => {
                self.update_ghost_hover(px, ghost, ctx);
            }
            ArbitrationEffect::GhostResume(ghost) => {
                self.update_ghost_hover(self.last_mouse_px, ghost, ctx);
            }
            ArbitrationEffect::PlaceGhost {
                px,
                ghost,
                keep_placing,
            } => self.place_ghost(px, ghost, keep_placing, ctx),
            ArbitrationEffect::CancelGhost => {
                self.ghost_hover = None;
                self.ghost_hover_dirty = false;
                self.placement_target = None;
            }
            ArbitrationEffect::ClearSelection => {
                let prev = self.session.selection.ordered_ids().to_vec();
                self.session.selection.clear();
                self.auto_attach_deselected_wall_items(
                    &prev,
                    ctx.renderer,
                    ctx.assets,
                    ctx.options,
                );
            }
            ArbitrationEffect::CameraRotate { dx, dy } => {
                if !ctx.camera_locked {
                    ctx.camera.rotate(dx, dy);
                }
            }
            ArbitrationEffect::CameraPan { dx, dy } => {
                if !ctx.camera_locked {
                    let right = ctx.camera.right();
                    let up = right.cross(ctx.camera.forward()).normalize_or_zero();
                    let is_exterior = self.session.active_scope() == ZoneScope::Exterior;
                    let eff_speed = crate::renderer::camera::effective_camera_move_speed(
                        ctx.camera.move_speed,
                        is_exterior,
                    );
                    let scale = (eff_speed * 0.0025).clamp(0.002, 0.12);
                    ctx.camera.pos += (-right * dx + up * dy) * scale;
                }
            }
            ArbitrationEffect::CameraOrbit {
                pivot,
                distance,
                dx,
                dy,
            } => {
                if !ctx.camera_locked {
                    ctx.camera.rotate(dx, dy);
                    let piv = Vec3::from_array(pivot);
                    ctx.camera.pos = piv - ctx.camera.forward() * distance.max(0.25);
                }
            }
            ArbitrationEffect::CameraDolly(delta) => {
                if !ctx.camera_locked {
                    let is_exterior = self.session.active_scope() == ZoneScope::Exterior;
                    let eff_speed = crate::renderer::camera::effective_camera_move_speed(
                        ctx.camera.move_speed,
                        is_exterior,
                    );
                    let step = (eff_speed * 0.25).max(0.3);
                    ctx.camera.pos += ctx.camera.forward() * (delta * step);
                    self.refresh_ghost_hover_after_camera_move(
                        ctx.camera,
                        ctx.renderer,
                        ctx.assets,
                        ctx.options.show_furniture,
                        ctx.ui,
                    );
                }
            }
            ArbitrationEffect::AdjustFlySpeed(delta) => {
                ctx.camera.move_speed = step_fly_speed(ctx.camera.move_speed, delta);
            }
            ArbitrationEffect::AdjustGhostElevation(delta) => {
                let step = self.session.snap.grid_step.unwrap_or(0.1);
                self.ghost_elev_y += delta * step;
                if let Some(ghost) = self.active_ghost() {
                    self.update_ghost_hover(self.last_mouse_px, ghost, ctx);
                }
            }
            ArbitrationEffect::RestoreHud => {
                ctx.ui.visible = true;
            }
            ArbitrationEffect::PromptExit => {
                self.prompt_exit_app();
            }
        }
    }

    pub(super) fn viewport_matrices(&self, camera: &Camera) -> (Mat4, Mat4, [f32; 2]) {
        let w = self.last_viewport_size[0].max(1) as f32;
        let h = self.last_viewport_size[1].max(1) as f32;
        let aspect = (w / h).max(0.01);
        let vp = camera.projection_matrix(aspect) * camera.view_matrix();
        (vp, vp.inverse(), [w, h])
    }

    fn screen_ray(&self, camera: &Camera, px: [f32; 2]) -> Option<PickRay> {
        let (_, inv_vp, size) = self.viewport_matrices(camera);
        PickRay::from_screen_px(inv_vp, px, size)
    }

    fn compute_orbit_pivot(&self, camera: &Camera) -> ([f32; 3], f32) {
        let scope = self.session.active_scope();
        let ids = self.session.selection.ordered_ids();
        if let Some(c) = selection_centroid(&self.session.document, scope, ids) {
            let dist = (camera.pos - Vec3::from_array(c))
                .length()
                .clamp(0.5, 100.0);
            return (c, dist);
        }
        if !ids.is_empty() {
            let objs = self.session.document.scope_objects(scope);
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            for &id in ids {
                if let Some(o) = objs.iter().find(|o| o.id == id) {
                    sum += Vec3::from_array(o.transform.pos);
                    count += 1;
                }
            }
            if count > 0 {
                let piv = sum / count as f32;
                let dist = (camera.pos - piv).length().clamp(0.5, 100.0);
                return (piv.to_array(), dist);
            }
        }
        let piv = camera.pos + camera.forward() * 5.0;
        (piv.to_array(), 5.0)
    }

    fn pick_viewport_lmb_down(
        &mut self,
        px: [f32; 2],
        ctx: &mut ViewportEnv<'_>,
    ) -> (Option<GizmoHandle>, Option<ObjectId>) {
        self.last_click_hits.clear();
        self.last_click_shell_hit = None;
        let (vp, inv_vp, size) = self.viewport_matrices(ctx.camera);
        let hit_scale = self.last_ui_ppp.max(1.0);
        if let Some(basis) = self.compute_gizmo_basis(ctx.camera, ctx.options.show_furniture)
            && let Some(handle) = hit_test_gizmo_2d(
                px,
                &basis,
                vp,
                size,
                ctx.camera.pos,
                self.arbitrator.tool(),
                hit_scale,
            )
        {
            return (Some(handle), None);
        }
        let Some(ray) = PickRay::from_screen_px(inv_vp, px, size) else {
            return (None, None);
        };
        let pick =
            self.live
                .pick_viewport_ray(ctx.renderer, ctx.assets, &ray, ctx.options.show_furniture);
        self.last_click_hits = pick
            .placed_hits
            .iter()
            .filter_map(|h| match h.owner {
                SceneOwner::Placed(id) => Some(id),
                _ => None,
            })
            .collect();
        if self.last_click_hits.is_empty() {
            let scope = self.session.active_scope();
            let surroundings = self
                .session
                .document
                .exterior
                .as_ref()
                .map_or(ExteriorSurroundings::MeadowStudio, |e| e.surroundings);
            let scene_bounds = ctx.renderer.scene_bounds();
            self.last_click_shell_hit = pick.first_shell_hit.and_then(|h| {
                classify_shell_click_hit(h.owner, h.world_pos, scope, surroundings, scene_bounds)
            });
        }
        (None, self.last_click_hits.first().copied())
    }

    fn update_idle_hover(&mut self, px: [f32; 2], ctx: &mut ViewportEnv<'_>) {
        let (vp, inv_vp, size) = self.viewport_matrices(ctx.camera);
        let hit_scale = self.last_ui_ppp.max(1.0);
        if let Some(basis) = self.compute_gizmo_basis(ctx.camera, ctx.options.show_furniture)
            && let Some(handle) = hit_test_gizmo_2d(
                px,
                &basis,
                vp,
                size,
                ctx.camera.pos,
                self.arbitrator.tool(),
                hit_scale,
            )
        {
            self.hovered_gizmo_handle = Some(handle);
            self.hovered_owner = None;
            return;
        }
        self.hovered_gizmo_handle = None;
        let Some(ray) = PickRay::from_screen_px(inv_vp, px, size) else {
            self.hovered_owner = None;
            return;
        };
        let pick =
            self.live
                .pick_viewport_ray(ctx.renderer, ctx.assets, &ray, ctx.options.show_furniture);
        self.hovered_owner = pick.placed_hits.first().map(|h| h.owner);
    }

    fn apply_pick_click(
        &mut self,
        hit: Option<ObjectId>,
        op: PickSelectOp,
        cycle_index: usize,
        ctx: &mut ViewportEnv<'_>,
    ) {
        // Visibility can change between the press that captured a hit and its release.
        if !ctx.options.show_furniture && hit.is_some() {
            return;
        }
        let prev = self.session.selection.ordered_ids().to_vec();
        let shell_hit = self.last_click_shell_hit.take();
        let scope = self.session.active_scope();
        match op {
            PickSelectOp::Clear => self.session.selection.clear(),
            PickSelectOp::Replace => {
                if let Some(id) = hit {
                    self.session.select(&[id], SelectionMode::Replace, false);
                }
            }
            PickSelectOp::CycleNext => {
                let chosen = if !self.last_click_hits.is_empty() {
                    Some(self.last_click_hits[cycle_index % self.last_click_hits.len()])
                } else {
                    hit
                };
                if let Some(id) = chosen {
                    self.session.select(&[id], SelectionMode::Replace, false);
                }
            }
            PickSelectOp::Toggle => {
                if let Some(id) = hit {
                    let expanded = SelectionState::expand_with_groups(
                        &self.session.document,
                        scope,
                        &[id],
                        false,
                    );
                    let mode = if !expanded.is_empty()
                        && expanded
                            .iter()
                            .all(|&member| self.session.selection.contains(member))
                    {
                        SelectionMode::Remove
                    } else {
                        SelectionMode::Add
                    };
                    self.session.select(&expanded, mode, true);
                }
            }
            PickSelectOp::Add => {
                if let Some(id) = hit {
                    self.session.select(&[id], SelectionMode::Add, false);
                }
            }
        }
        self.auto_attach_deselected_wall_items(&prev, ctx.renderer, ctx.assets, ctx.options);
        if op == PickSelectOp::Clear {
            apply_shell_click_to_ui_state(
                &mut self.ui_state,
                self.session.active_scope(),
                self.session.document.shell.size,
                !prev.is_empty(),
                shell_hit,
            );
        }
        self.switch_to_scene_tab_on_selection();
    }

    fn commit_marquee(
        &mut self,
        start_px: [f32; 2],
        end_px: [f32; 2],
        mods: KeyMods,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.active_marquee = None;
        let prev = self.session.selection.ordered_ids().to_vec();
        let (vp, _, size) = self.viewport_matrices(ctx.camera);
        let ids = self.live.marquee_select(
            ctx.renderer,
            vp,
            start_px,
            end_px,
            size,
            ctx.options.show_furniture,
        );
        let mode = if mods.ctrl {
            SelectionMode::Toggle
        } else if mods.shift {
            SelectionMode::Add
        } else {
            SelectionMode::Replace
        };
        self.session.select(&ids, mode, false);
        self.auto_attach_deselected_wall_items(&prev, ctx.renderer, ctx.assets, ctx.options);
        self.switch_to_scene_tab_on_selection();
    }

    fn begin_gizmo_drag(
        &mut self,
        handle: GizmoHandle,
        start_px: [f32; 2],
        tx_id: u64,
        ctx: &mut ViewportEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let (editable, _) = self
            .session
            .selection
            .partition_editable(&self.session.document, scope);
        if editable.is_empty() {
            return;
        }
        let Some(basis) = self.compute_gizmo_basis(ctx.camera, ctx.options.show_furniture) else {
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

        self.active_gizmo_drag = Some(GizmoDragSession {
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

    fn update_gizmo_drag(
        &mut self,
        handle: GizmoHandle,
        cur_px: [f32; 2],
        tx_id: u64,
        ctx: &mut ViewportEnv<'_>,
    ) {
        if !ctx.options.show_furniture {
            self.cancel_gizmo_drag(tx_id, ctx);
            return;
        }
        let Some(ray) = self.screen_ray(ctx.camera, cur_px) else {
            return;
        };
        let snap = self.session.snap;
        let entries = {
            let Some(drag) = self.active_gizmo_drag.as_mut() else {
                return;
            };
            if drag.tx_id != tx_id {
                return;
            }
            let Some(sol) = solve_gizmo_drag_entries(drag, handle, &ray, snap) else {
                return;
            };
            drag.current_yaw_delta = sol.yaw_delta;
            drag.current_pos_delta = sol.pos_delta;
            sol.entries
        };
        self.preview_transform(ctx.renderer, ctx.assets, ctx.options, entries);
        if self.active_gizmo_drag.is_none() {
            ctx.drag.end(ctx.hwnd, End::Cancelled);
        }
    }

    fn commit_gizmo_drag(&mut self, tx_id: u64, ctx: &mut ViewportEnv<'_>) {
        if !ctx.options.show_furniture {
            self.cancel_gizmo_drag(tx_id, ctx);
            return;
        }
        let Some(drag) = self.active_gizmo_drag.take() else {
            return;
        };
        if drag.tx_id != tx_id {
            self.active_gizmo_drag = Some(drag);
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

    fn cancel_gizmo_drag(&mut self, tx_id: u64, ctx: &mut ViewportEnv<'_>) {
        let Some(drag) = self.active_gizmo_drag.take() else {
            return;
        };
        if drag.tx_id != tx_id {
            self.active_gizmo_drag = Some(drag);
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

    pub(in crate::window) fn refresh_ghost_hover_after_camera_move(
        &mut self,
        camera: &Camera,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        show_furniture: bool,
        ui: &UiOverlay,
    ) {
        if self
            .arbitrator
            .ui_owns_pointer(ui.wants_pointer_at(self.last_mouse_px))
        {
            self.ghost_hover = None;
        } else if let Some(ghost) = self.active_ghost() {
            self.update_ghost_hover_with_scene(
                self.last_mouse_px,
                ghost,
                camera,
                renderer,
                assets,
                show_furniture,
            );
        }
    }

    fn update_ghost_hover(&mut self, px: [f32; 2], ghost: GhostState, ctx: &mut ViewportEnv<'_>) {
        if self.arbitrator.ui_owns_pointer(ctx.ui.wants_pointer_at(px)) {
            self.ghost_hover = None;
            return;
        }
        self.update_ghost_hover_with_scene(
            px,
            ghost,
            ctx.camera,
            ctx.renderer,
            ctx.assets,
            ctx.options.show_furniture,
        );
    }

    fn update_ghost_hover_with_scene(
        &mut self,
        px: [f32; 2],
        ghost: GhostState,
        camera: &Camera,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        show_furniture: bool,
    ) {
        self.ghost_hover_dirty = false;
        let Some(ray) = self.screen_ray(camera, px) else {
            self.ghost_hover = None;
            return;
        };
        let elev_y = ghost.elev_y + self.ghost_elev_y;
        let hit_pos = if ghost.surface_snap {
            self.live
                .surface_raycast(renderer, assets, &ray, &[], show_furniture)
                .map(|h| h.world_pos)
                .or_else(|| solve_plane_drag(&ray, Vec3::new(0.0, elev_y, 0.0), Vec3::Y))
        } else {
            solve_plane_drag(&ray, Vec3::new(0.0, elev_y, 0.0), Vec3::Y)
        };
        if let Some(pos) = hit_pos {
            let snapped = snap_position(pos.to_array(), self.session.snap.grid_step);
            self.ghost_hover = Some(GhostHoverState {
                world_pos: Vec3::from_array(snapped),
                valid: snapped.iter().all(|v| v.is_finite()),
            });
        } else {
            self.ghost_hover = None;
        }
    }

    fn place_ghost(
        &mut self,
        px: [f32; 2],
        ghost: GhostState,
        keep_placing: bool,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.update_ghost_hover(px, ghost, ctx);
        let (Some(hover), Some(target)) = (
            self.ghost_hover.filter(|h| h.valid),
            self.placement_target.clone(),
        ) else {
            self.retry_placement(ghost);
            return;
        };
        let now = self.now_ms();
        let scope = self.session.active_scope();
        let applied = match &target {
            PlacementTarget::Design(design) => {
                if let Err(err) = design.require_scope(scope) {
                    tracing::warn!(target: "mirage_prism::editor::commands", operation = "design_scope", error_kind = crate::logging::error_kind(&err), "Design scope rejected");
                    self.show_warning_toast(super::commands::design_zone_mismatch_toast(
                        self.ui_state.ui_lang,
                    ));
                    return;
                }
                let Some(transforms) = self.resolve_design_spawn_transforms(
                    ctx.renderer,
                    ctx.assets,
                    design,
                    hover.world_pos.to_array(),
                    ghost.yaw_rad,
                    ctx.camera.pos,
                ) else {
                    self.retry_placement(ghost);
                    return;
                };
                self.edit_scene(ctx.renderer, ctx.assets, ctx.options, |session| {
                    session
                        .spawn_design_with_transforms(design, &transforms, now)
                        .map(|(_, _, deltas)| deltas)
                })
            }
            PlacementTarget::Furniture {
                scope: target_scope,
                catalog_id,
                item_id,
            } if *target_scope == scope => {
                let raw = Transform3D {
                    pos: hover.world_pos.to_array(),
                    rotation_rad: ghost.yaw_rad,
                };
                let Some((transform, _)) = self.snap_transform_if_colliding(
                    ctx.renderer,
                    ctx.assets,
                    scope,
                    *catalog_id,
                    raw,
                    Some(ctx.camera.pos),
                ) else {
                    self.retry_placement(ghost);
                    return;
                };
                self.edit_scene(ctx.renderer, ctx.assets, ctx.options, |session| {
                    session
                        .spawn_object(*catalog_id, *item_id, transform, now)
                        .map(|(_, deltas)| deltas)
                })
            }
            PlacementTarget::Furniture { .. } => {
                self.show_warning_toast(super::commands::furniture_zone_changed_toast(
                    self.ui_state.ui_lang,
                ));
                return;
            }
        };
        if applied {
            if let PlacementTarget::Design(design) = target {
                let count = design.items.len().to_string();
                let msg = self.ui_state.ui_lang.tf(
                    "viewport.design_placed",
                    &[("name", &design.name), ("count", &count)],
                );
                self.show_toast(msg);
            }
            if !keep_placing {
                self.ghost_hover = None;
                self.placement_target = None;
            }
        } else {
            self.arbitrator.handle(ArbitrationEvent::ArmGhost(ghost));
        }
    }

    fn retry_placement(&mut self, ghost: GhostState) {
        if self.placement_target.is_some() {
            self.arbitrator.handle(ArbitrationEvent::ArmGhost(ghost));
            self.show_placement_failure();
        }
    }
}

pub(crate) fn step_fly_speed(current: f32, delta: f32) -> f32 {
    let base = if current.is_finite() {
        current.clamp(MOVE_SPEED_MIN, MOVE_SPEED_MAX)
    } else {
        Camera::default().move_speed
    };
    let ticks = if delta > 0.0 {
        delta.ceil().max(1.0)
    } else if delta < 0.0 {
        delta.floor().min(-1.0)
    } else {
        return base;
    };
    let scaled = base / MOVE_SPEED_STEP;
    let nearest = scaled.round();
    let next_steps = if (scaled - nearest).abs() <= 1e-4 {
        nearest + ticks
    } else if ticks > 0.0 {
        scaled.floor() + ticks
    } else {
        scaled.ceil() + ticks
    };
    (next_steps * MOVE_SPEED_STEP).clamp(MOVE_SPEED_MIN, MOVE_SPEED_MAX)
}

fn axis_dir_for_handle(basis: &GizmoBasis, handle: GizmoHandle) -> Option<Vec3> {
    match handle {
        GizmoHandle::AxisX => Some(basis.axes[0]),
        GizmoHandle::AxisY => Some(basis.axes[1]),
        GizmoHandle::AxisZ => Some(basis.axes[2]),
        _ => None,
    }
}

fn plane_normal_for_handle(basis: &GizmoBasis, handle: GizmoHandle) -> Option<Vec3> {
    match handle {
        GizmoHandle::PlaneXY => Some(basis.axes[2]),
        GizmoHandle::PlaneXZ => Some(basis.axes[1]),
        GizmoHandle::PlaneYZ => Some(basis.axes[0]),
        _ => None,
    }
}

struct GizmoDragSolution {
    entries: Vec<(ObjectId, Transform3D)>,
    yaw_delta: Option<f32>,
    pos_delta: Option<[f32; 3]>,
}

fn basis_pos_delta(
    drag: &GizmoDragSession,
    entries: &[(ObjectId, Transform3D)],
) -> Option<[f32; 3]> {
    let ((_, next), (_, init)) = entries.first().zip(drag.initial_transforms.first())?;
    let d = Vec3::from_array(next.pos) - Vec3::from_array(init.pos);
    Some([
        d.dot(drag.basis.axes[0]),
        d.dot(drag.basis.axes[1]),
        d.dot(drag.basis.axes[2]),
    ])
}

fn solve_gizmo_drag_entries(
    drag: &GizmoDragSession,
    handle: GizmoHandle,
    ray: &PickRay,
    snap: crate::editor::transforms::SnapSettings,
) -> Option<GizmoDragSolution> {
    if let Some(axis_dir) = axis_dir_for_handle(&drag.basis, handle) {
        let cur_s = solve_axis_drag(ray, drag.basis.origin, axis_dir)?;
        let delta = axis_dir * (cur_s - drag.anchor_scalar);
        let entries: Vec<(ObjectId, Transform3D)> = drag
            .initial_transforms
            .iter()
            .map(|&(id, tf)| {
                let mut next = tf;
                next.pos = snap_position(
                    (Vec3::from_array(tf.pos) + delta).to_array(),
                    snap.grid_step,
                );
                (id, next)
            })
            .collect();
        let pos_delta = basis_pos_delta(drag, &entries);
        return Some(GizmoDragSolution {
            entries,
            yaw_delta: None,
            pos_delta,
        });
    }
    if let Some(normal) = plane_normal_for_handle(&drag.basis, handle) {
        let cur_pt = solve_plane_drag(ray, drag.basis.origin, normal)?;
        let delta = cur_pt - drag.anchor_plane_pt;
        let entries: Vec<(ObjectId, Transform3D)> = drag
            .initial_transforms
            .iter()
            .map(|&(id, tf)| {
                let mut next = tf;
                next.pos = snap_position(
                    (Vec3::from_array(tf.pos) + delta).to_array(),
                    snap.grid_step,
                );
                (id, next)
            })
            .collect();
        let pos_delta = basis_pos_delta(drag, &entries);
        return Some(GizmoDragSolution {
            entries,
            yaw_delta: None,
            pos_delta,
        });
    }
    let raw_delta = solve_yaw_drag(ray, drag.basis.origin, drag.anchor_yaw_vec)?;
    let snapped_delta = snap_yaw(raw_delta, snap.angle_step_deg);
    let (sin_d, cos_d) = snapped_delta.sin_cos();
    let piv_x = drag.basis.origin.x;
    let piv_z = drag.basis.origin.z;
    let multi = drag.initial_transforms.len() > 1;
    let entries = drag
        .initial_transforms
        .iter()
        .map(|&(id, tf)| {
            let mut next = tf;
            next.rotation_rad = normalize_yaw(tf.rotation_rad + snapped_delta);
            if multi {
                let dx = tf.pos[0] - piv_x;
                let dz = tf.pos[2] - piv_z;
                next.pos[0] = piv_x + dx * cos_d + dz * sin_d;
                next.pos[2] = piv_z - dx * sin_d + dz * cos_d;
                next.pos = snap_position(next.pos, snap.grid_step);
            }
            (id, next)
        })
        .collect();
    Some(GizmoDragSolution {
        entries,
        yaw_delta: Some(snapped_delta),
        pos_delta: None,
    })
}

fn mouse_to_pointer_btn(btn: MouseBtn) -> PointerButton {
    match btn {
        MouseBtn::Left => PointerButton::Primary,
        MouseBtn::Right => PointerButton::Secondary,
        MouseBtn::Middle => PointerButton::Middle,
    }
}

fn mouse_to_drag_btn(btn: MouseBtn) -> Button {
    match btn {
        MouseBtn::Left => Button::Left,
        MouseBtn::Right => Button::Right,
        MouseBtn::Middle => Button::Middle,
    }
}

fn apply_capture_mode(
    hwnd: HWND,
    drag: &DragState,
    mode: CaptureMode,
    trigger_btn: Option<MouseBtn>,
) {
    match mode {
        CaptureMode::None => {
            if let Some(btn) = trigger_btn {
                drag.end(hwnd, End::Up(mouse_to_drag_btn(btn)));
                if drag.active() {
                    drag.end(hwnd, End::Cancelled);
                }
            } else {
                drag.end(hwnd, End::Cancelled);
            }
        }
        CaptureMode::ClientVisible | CaptureMode::LockedLook => {
            let btn = trigger_btn.map_or(Button::Left, mouse_to_drag_btn);
            drag.begin_with_mode(hwnd, btn, mode);
        }
    }
}

pub(crate) fn classify_shell_click_hit(
    owner: SceneOwner,
    world_pos: Vec3,
    scope: ZoneScope,
    surroundings: ExteriorSurroundings,
    scene_bounds: (Vec3, Vec3),
) -> Option<SceneOwner> {
    match owner {
        SceneOwner::Fixture(_) => Some(owner),
        SceneOwner::Shell => {
            if scope == ZoneScope::Interior
                || matches!(surroundings, ExteriorSurroundings::FlatStudio)
            {
                return Some(SceneOwner::Shell);
            }
            let (bmin, bmax) = scene_bounds;
            if bmin.is_finite() && bmax.is_finite() {
                let pad = Vec3::splat(1.5);
                let min = bmin - pad;
                let max = bmax + pad;
                if world_pos.cmpge(min).all() && world_pos.cmple(max).all() {
                    return Some(SceneOwner::Shell);
                }
            }
            None
        }
        SceneOwner::Placed(_) => None,
    }
}

pub(crate) fn apply_shell_click_to_ui_state(
    ui_state: &mut EditorUiState,
    scope: ZoneScope,
    size: HouseSize,
    had_prev_selection: bool,
    shell_hit: Option<SceneOwner>,
) -> bool {
    if had_prev_selection {
        return false;
    }
    let Some(owner) = shell_hit else {
        return false;
    };
    ui_state.select_bottom_tab(BottomDockTab::Fixtures);
    if scope == ZoneScope::Interior
        && let SceneOwner::Fixture(slot) = owner
    {
        let floor_tab = match slot {
            FixtureSlot::GroundWalls | FixtureSlot::GroundFloor | FixtureSlot::GroundChandelier => {
                Some(FixtureFloorTab::Ground)
            }
            FixtureSlot::TopWalls | FixtureSlot::TopFloor | FixtureSlot::TopChandelier => {
                Some(FixtureFloorTab::Top)
            }
            FixtureSlot::CellarWalls | FixtureSlot::CellarFloor | FixtureSlot::CellarChandelier => {
                Some(FixtureFloorTab::Cellar)
            }
            FixtureSlot::GrandChandelier
            | FixtureSlot::InteriorWindow
            | FixtureSlot::InteriorDoor
            | FixtureSlot::Exterior(_) => None,
        };
        if let Some(tab) = floor_tab
            && floors_for_size(size).contains(&tab)
        {
            ui_state.fixtures.floor_tab = tab;
        }
    }
    true
}
