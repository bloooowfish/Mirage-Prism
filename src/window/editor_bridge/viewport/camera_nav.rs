use glam::{Mat4, Vec3};

use super::ViewportEnv;
use crate::editor::picking::PickRay;
use crate::editor::transforms::selection_centroid;
use crate::housing_scene::ids::ZoneScope;
use crate::renderer::camera::{
    Camera, FLY_SPEED_STOPS, MOVE_SPEED_MAX, MOVE_SPEED_MIN, effective_camera_move_speed,
};
use crate::window::editor_bridge::EditorRuntime;

impl EditorRuntime {
    pub(in crate::window::editor_bridge) fn viewport_matrices(
        &self,
        camera: &Camera,
    ) -> (Mat4, Mat4, [f32; 2]) {
        let w = self.viewport.last_viewport_size[0].max(1) as f32;
        let h = self.viewport.last_viewport_size[1].max(1) as f32;
        let aspect = (w / h).max(0.01);
        let vp = camera.projection_matrix(aspect) * camera.view_matrix();
        (vp, vp.inverse(), [w, h])
    }

    pub(super) fn screen_ray(&self, camera: &Camera, px: [f32; 2]) -> Option<PickRay> {
        let (_, inv_vp, size) = self.viewport_matrices(camera);
        PickRay::from_screen_px(inv_vp, px, size)
    }

    pub(super) fn compute_orbit_pivot(&self, camera: &Camera) -> ([f32; 3], f32) {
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

    pub(super) fn apply_camera_pan(&self, dx: f32, dy: f32, ctx: &mut ViewportEnv<'_>) {
        if ctx.camera_locked {
            return;
        }
        let right = ctx.camera.right();
        let up = right.cross(ctx.camera.forward()).normalize_or_zero();
        let is_exterior = self.session.active_scope() == ZoneScope::Exterior;
        let eff_speed = effective_camera_move_speed(ctx.camera.move_speed, is_exterior);
        let scale = (eff_speed * 0.0025).clamp(0.002, 0.12);
        ctx.camera.pos += (-right * dx + up * dy) * scale;
    }

    pub(super) fn apply_camera_orbit(
        &self,
        pivot: [f32; 3],
        distance: f32,
        dx: f32,
        dy: f32,
        ctx: &mut ViewportEnv<'_>,
    ) {
        if ctx.camera_locked {
            return;
        }
        let (dx, dy) = self.ui_state.prefs.look.apply(dx, dy);
        ctx.camera.rotate(dx, dy);
        let piv = Vec3::from_array(pivot);
        ctx.camera.pos = piv - ctx.camera.forward() * distance.max(0.25);
    }

    pub(super) fn apply_camera_dolly(&mut self, delta: f32, ctx: &mut ViewportEnv<'_>) {
        if ctx.camera_locked {
            return;
        }
        let is_exterior = self.session.active_scope() == ZoneScope::Exterior;
        let eff_speed = effective_camera_move_speed(ctx.camera.move_speed, is_exterior);
        let step = (eff_speed * 0.25).max(0.3);
        ctx.camera.pos += ctx.camera.forward() * (delta * step);
        self.refresh_ghost_hover_after_camera_move(
            ctx.camera,
            ctx.renderer,
            ctx.assets,
            ctx.options.scene.show_furniture,
            ctx.ui,
        );
    }
}

pub(crate) fn step_fly_speed(current: f32, delta: f32) -> f32 {
    let base = if current.is_finite() {
        current.clamp(MOVE_SPEED_MIN, MOVE_SPEED_MAX)
    } else {
        Camera::default().move_speed
    };
    let ticks = if delta > 0.0 {
        delta.ceil().max(1.0) as isize
    } else if delta < 0.0 {
        delta.floor().min(-1.0) as isize
    } else {
        return base;
    };
    let max_idx = FLY_SPEED_STOPS.len() - 1;
    let next_idx = if let Some(exact) = FLY_SPEED_STOPS
        .iter()
        .position(|&s| (s - base).abs() <= 1e-4)
    {
        (exact as isize + ticks).clamp(0, max_idx as isize) as usize
    } else if ticks > 0 {
        let first_above = FLY_SPEED_STOPS
            .iter()
            .position(|&s| s > base + 1e-4)
            .unwrap_or(max_idx);
        (first_above as isize + (ticks - 1)).clamp(0, max_idx as isize) as usize
    } else {
        let last_below = FLY_SPEED_STOPS
            .iter()
            .rposition(|&s| s < base - 1e-4)
            .unwrap_or(0);
        (last_below as isize + (ticks + 1)).clamp(0, max_idx as isize) as usize
    };
    FLY_SPEED_STOPS[next_idx]
}
