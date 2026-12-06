mod camera_nav;
mod ghost_place;
mod gizmo_drag;
mod picking_select;

use egui::PointerButton;
use windows::Win32::Foundation::HWND;

use super::EditorRuntime;
use crate::assets::GameAssets;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::ui::UiOverlay;
use crate::window::arbitration::{
    ArbitrationEffect, ArbitrationEvent, CaptureMode, InteractionState, KeyMods, MouseBtn,
    WorkspaceMode,
};
use crate::window::drag::{Button, DragState, End};

#[cfg(test)]
use crate::{
    editor::{document::Transform3D, selection::SelectionMode},
    housing_scene::ids::{HouseSize, ObjectId, SceneOwner, ZoneScope},
    ui::editor::BottomDockTab,
    window::arbitration::{GhostState, GizmoHandle},
};
#[cfg(test)]
use glam::Vec3;

#[cfg(test)]
#[path = "../../../tests/sqpack/viewport_visibility.rs"]
mod visibility_tests;

pub(crate) use self::camera_nav::step_fly_speed;
#[cfg(test)]
pub(crate) use self::picking_select::{apply_shell_click_to_ui_state, classify_shell_click_hit};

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
        self.viewport.last_mouse_px = px;
        let ptr_btn = mouse_to_pointer_btn(btn);
        let event = if down {
            let ui_wants_pointer = ctx.ui.wants_pointer_at(px);
            if !ui_wants_pointer {
                ctx.ui.close_open_popup();
                self.ui_state.dismiss_context_menus();
            }
            let (gizmo_hit, object_hit) = if self.viewport.arbitrator.mode() == WorkspaceMode::Edit
                && !ui_wants_pointer
                && btn == MouseBtn::Left
                && !mods.alt
                && matches!(self.viewport.arbitrator.state(), InteractionState::Idle)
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
        self.viewport.last_mouse_px = px;
        self.handle_arbitration_event(ArbitrationEvent::MouseMove { px }, None, None, ctx);
        if self.viewport.arbitrator.mode() == WorkspaceMode::Edit
            && matches!(self.viewport.arbitrator.state(), InteractionState::Idle)
            && !ctx.ui.wants_pointer_at(px)
        {
            self.viewport.idle_hover_dirty = true;
        } else if !matches!(
            self.viewport.arbitrator.state(),
            InteractionState::GizmoDrag { .. }
        ) {
            self.viewport.idle_hover_dirty = false;
            self.viewport.hovered_gizmo_handle = None;
            self.viewport.hovered_owner = None;
        }
    }

    pub(in crate::window) fn refresh_idle_hover_if_dirty(
        &mut self,
        camera: &Camera,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        show_furniture: bool,
        ui: &UiOverlay,
    ) {
        if !std::mem::take(&mut self.viewport.idle_hover_dirty) {
            return;
        }
        let px = self.viewport.last_mouse_px;
        if self.viewport.arbitrator.mode() == WorkspaceMode::Edit
            && matches!(self.viewport.arbitrator.state(), InteractionState::Idle)
            && !ui.wants_pointer_at(px)
        {
            self.update_idle_hover_with_views(px, camera, renderer, assets, show_furniture);
        } else if !matches!(
            self.viewport.arbitrator.state(),
            InteractionState::GizmoDrag { .. }
        ) {
            self.viewport.hovered_gizmo_handle = None;
            self.viewport.hovered_owner = None;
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
        self.viewport.last_mouse_px = px;
        let ui_wants_pointer = ctx.ui.wants_pointer_at(px);
        let effects = self.viewport.arbitrator.handle(ArbitrationEvent::Wheel {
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
        let effects = self.viewport.arbitrator.handle(event);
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
                if self.viewport.active_gizmo_drag.is_none() {
                    self.viewport
                        .arbitrator
                        .handle(ArbitrationEvent::CaptureLost);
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
                self.viewport.active_marquee = Some((start_px, cur_px));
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
                self.update_ghost_hover(self.viewport.last_mouse_px, ghost, ctx);
            }
            ArbitrationEffect::PlaceGhost {
                px,
                ghost,
                keep_placing,
            } => self.place_ghost(px, ghost, keep_placing, ctx),
            ArbitrationEffect::CancelGhost => {
                self.viewport.ghost_hover = None;
                self.viewport.ghost_hover_dirty = false;
                self.viewport.placement_target = None;
                self.ui_state.restore_bottom_dock_after_ghost();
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
                    let (dx, dy) = self.ui_state.prefs.look.apply(dx, dy);
                    ctx.camera.rotate(dx, dy);
                }
            }
            ArbitrationEffect::CameraPan { dx, dy } => self.apply_camera_pan(dx, dy, ctx),
            ArbitrationEffect::CameraOrbit {
                pivot,
                distance,
                dx,
                dy,
            } => self.apply_camera_orbit(pivot, distance, dx, dy, ctx),
            ArbitrationEffect::CameraDolly(delta) => self.apply_camera_dolly(delta, ctx),
            ArbitrationEffect::AdjustFlySpeed(delta) => {
                ctx.camera.move_speed = step_fly_speed(ctx.camera.move_speed, delta);
            }
            ArbitrationEffect::AdjustGhostElevation(delta) => {
                let step = self.session.snap.grid_step.unwrap_or(0.1);
                self.viewport.ghost_elev_y += delta * step;
                if let Some(ghost) = self.active_ghost() {
                    self.update_ghost_hover(self.viewport.last_mouse_px, ghost, ctx);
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
