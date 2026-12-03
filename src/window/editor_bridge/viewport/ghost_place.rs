use glam::Vec3;

use super::ViewportEnv;
use crate::assets::GameAssets;
use crate::editor::designs::PlacementTarget;
use crate::editor::document::Transform3D;
use crate::editor::gizmo::solve_plane_drag;
use crate::editor::transforms::snap_position;
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::ui::UiOverlay;
use crate::window::arbitration::{ArbitrationEvent, GhostState};
use crate::window::editor_bridge::EditorRuntime;
use crate::window::editor_bridge::commands;
use crate::window::editor_bridge::state::GhostHoverState;

impl EditorRuntime {
    pub(in crate::window) fn refresh_ghost_hover_after_camera_move(
        &mut self,
        camera: &Camera,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        show_furniture: bool,
        ui: &UiOverlay,
    ) {
        if self
            .viewport
            .arbitrator
            .ui_owns_pointer(ui.wants_pointer_at(self.viewport.last_mouse_px))
        {
            self.viewport.ghost_hover = None;
        } else if let Some(ghost) = self.active_ghost() {
            self.update_ghost_hover_with_scene(
                self.viewport.last_mouse_px,
                ghost,
                camera,
                renderer,
                assets,
                show_furniture,
            );
        }
    }

    pub(super) fn update_ghost_hover(
        &mut self,
        px: [f32; 2],
        ghost: GhostState,
        ctx: &mut ViewportEnv<'_>,
    ) {
        if self
            .viewport
            .arbitrator
            .ui_owns_pointer(ctx.ui.wants_pointer_at(px))
        {
            self.viewport.ghost_hover = None;
            return;
        }
        self.update_ghost_hover_with_scene(
            px,
            ghost,
            ctx.camera,
            ctx.renderer,
            ctx.assets,
            ctx.options.scene.show_furniture,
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
        self.viewport.ghost_hover_dirty = false;
        let Some(ray) = self.screen_ray(camera, px) else {
            self.viewport.ghost_hover = None;
            return;
        };
        let elev_y = ghost.elev_y + self.viewport.ghost_elev_y;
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
            self.viewport.ghost_hover = Some(GhostHoverState {
                world_pos: Vec3::from_array(snapped),
                valid: snapped.iter().all(|v| v.is_finite()),
            });
        } else {
            self.viewport.ghost_hover = None;
        }
    }

    pub(super) fn place_ghost(
        &mut self,
        px: [f32; 2],
        ghost: GhostState,
        keep_placing: bool,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.update_ghost_hover(px, ghost, ctx);
        let (Some(hover), Some(target)) = (
            self.viewport.ghost_hover.filter(|h| h.valid),
            self.viewport.placement_target.clone(),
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
                    self.show_warning_toast(commands::design_zone_mismatch_toast(
                        self.ui_state.prefs.ui_lang,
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
                self.show_warning_toast(commands::furniture_zone_changed_toast(
                    self.ui_state.prefs.ui_lang,
                ));
                return;
            }
        };
        if applied {
            if let PlacementTarget::Design(design) = target {
                let count = design.items.len().to_string();
                let msg = self.ui_state.prefs.ui_lang.tf(
                    "viewport.design_placed",
                    &[("name", &design.name), ("count", &count)],
                );
                self.show_toast(msg);
            }
            if !keep_placing {
                self.viewport.ghost_hover = None;
                self.viewport.placement_target = None;
            }
        } else {
            self.viewport
                .arbitrator
                .handle(ArbitrationEvent::ArmGhost(ghost));
        }
    }

    fn retry_placement(&mut self, ghost: GhostState) {
        if self.viewport.placement_target.is_some() {
            self.viewport
                .arbitrator
                .handle(ArbitrationEvent::ArmGhost(ghost));
            self.show_placement_failure();
        }
    }
}
