use glam::{Mat4, Vec4};

use super::{PreparedLocalLight, VolMeshKind};
use crate::renderer::Renderer;
use crate::renderer::culling::light_volume::{
    CachedLightGeom, DepthSideMode, ScissorProjection, intersect_rects, project_aabb_scissor,
    project_obb_scissor,
};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::{ScissorRect, compute_light_scissor};
use crate::renderer::profiler::{LocalLightPath, LocalLightPathStats};
use crate::scene::{SceneLight, SceneLightShape};

fn classify_light_volume_and_scissor(
    geom: &CachedLightGeom,
    l: &SceneLight,
    frame: &FrameInputs<'_>,
    sp: ScissorProjection,
    cam_margin: f32,
) -> Option<(VolMeshKind, DepthSideMode, Mat4, ScissorRect)> {
    let cam_pos = frame.camera.pos;
    let cam_far = frame.camera.far;
    let pad = sp.near * 2.0 + 0.05;

    match *geom {
        CachedLightGeom::Point {
            pos,
            radius,
            aabb_min,
            aabb_max,
            world,
        } => {
            let pos_v = (frame.view * Vec4::from((pos, 1.0))).truncate();
            let scissor = if pos_v.z + l.effective_range < -(sp.near + 0.05) {
                compute_light_scissor(
                    pos_v,
                    l.effective_range,
                    sp.proj,
                    sp.near,
                    sp.width,
                    sp.height,
                )?
            } else {
                project_aabb_scissor(aabb_min, aabb_max, sp, cam_pos)?
            };
            let cam_dist = cam_pos.distance(pos);
            let (mesh, side, vol_world) = if cam_dist > radius + cam_margin {
                (VolMeshKind::Sphere, DepthSideMode::Front, world)
            } else if cam_dist + radius < cam_far * 0.92 && cam_dist < radius - cam_margin {
                (VolMeshKind::Sphere, DepthSideMode::Back, world)
            } else {
                (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
            };
            Some((mesh, side, vol_world, scissor))
        }
        CachedLightGeom::Spot {
            cone,
            fallback_radius,
            fallback_world,
            aabb_min,
            aabb_max,
            ..
        } => {
            if let Some(cone) = cone {
                let scissor =
                    project_obb_scissor(&cone.corners(), sp, cone.contains_bbox(cam_pos, pad))?;
                let side = cone.depth_side(cam_pos, cam_margin, cam_far);
                let (mesh, vol_world) = if side == DepthSideMode::Quad {
                    (VolMeshKind::Quad, Mat4::IDENTITY)
                } else {
                    (VolMeshKind::Cone, cone.world)
                };
                Some((mesh, side, vol_world, scissor))
            } else {
                let pos_v = (frame.view * Vec4::from((l.position, 1.0))).truncate();
                let scissor = if pos_v.z + l.effective_range < -(sp.near + 0.05) {
                    compute_light_scissor(
                        pos_v,
                        l.effective_range,
                        sp.proj,
                        sp.near,
                        sp.width,
                        sp.height,
                    )?
                } else {
                    project_aabb_scissor(aabb_min, aabb_max, sp, cam_pos)?
                };
                let cam_dist = cam_pos.distance(l.position);
                let (mesh, side, vol_world) = if cam_dist > fallback_radius + cam_margin {
                    (VolMeshKind::Sphere, DepthSideMode::Front, fallback_world)
                } else if cam_dist + fallback_radius < cam_far * 0.92
                    && cam_dist < fallback_radius - cam_margin
                {
                    (VolMeshKind::Sphere, DepthSideMode::Back, fallback_world)
                } else {
                    (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                };
                Some((mesh, side, vol_world, scissor))
            }
        }
        CachedLightGeom::Line { vol } => {
            let scissor =
                project_obb_scissor(&vol.corners(), sp, vol.contains_camera(cam_pos, pad))?;
            let side = vol.depth_side(cam_pos, cam_margin, cam_far);
            let (mesh, vol_world) = if side == DepthSideMode::Quad {
                (VolMeshKind::Quad, Mat4::IDENTITY)
            } else {
                (VolMeshKind::Box, vol.world)
            };
            Some((mesh, side, vol_world, scissor))
        }
        CachedLightGeom::Flat { vol, .. } => {
            let scissor =
                project_obb_scissor(&vol.corners(), sp, vol.contains_camera(cam_pos, pad))?;
            let side = vol.depth_side(cam_pos, cam_margin, cam_far);
            let (mesh, vol_world) = if side == DepthSideMode::Quad {
                (VolMeshKind::Quad, Mat4::IDENTITY)
            } else {
                (VolMeshKind::Box, vol.world)
            };
            Some((mesh, side, vol_world, scissor))
        }
    }
}

/// Classifies prepared lights by draw path for the `--profile-passes` LocalLights detail line.
pub(super) fn local_light_path_stats(items: &[PreparedLocalLight]) -> LocalLightPathStats {
    let mut stats = LocalLightPathStats::default();
    for item in items {
        let path = match (item.vol_mesh, item.depth_mode) {
            (VolMeshKind::Quad, _) => LocalLightPath::Quad,
            (VolMeshKind::Sphere, DepthSideMode::Back) => LocalLightPath::SphereBack,
            (VolMeshKind::Sphere, _) => LocalLightPath::SphereFront,
            (VolMeshKind::Cone, _) => LocalLightPath::Cone,
            (VolMeshKind::Box, _) => LocalLightPath::Box,
        };
        let sc = item.scissor;
        let px = f64::from((sc.right - sc.left).max(0)) * f64::from((sc.bottom - sc.top).max(0));
        stats.record(path, px);
    }
    stats
}

impl Renderer {
    pub(super) fn collect_visible_local_lights(
        &mut self,
        frame: &FrameInputs<'_>,
        use_bank1_filter: bool,
    ) {
        self.scratch.local_lights_scratch.clear();
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            eval_env,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
            ..
        } = *frame;

        self.omni_shadows.light_cache.sync(
            &self.scene_gpu.scene_lights,
            &self.scene_gpu.animated_lights,
            self.scene_gpu.anim_motion_epoch,
            eval_env,
        );

        let sp = ScissorProjection {
            view,
            proj,
            near: camera.near,
            width: w.max(1.0) as u32,
            height: h.max(1.0) as u32,
        };
        let cam_margin = camera.near * 3.0 + 0.15;
        let bank1_water = use_bank1_filter.then_some(&self.omni_shadows.light_cache.bank1_water);
        let bank1_scissor = bank1_water.and_then(|wb| wb.scissor);
        if use_bank1_filter && bank1_scissor.is_none() {
            return;
        }

        for (light_idx, l) in self.scene_gpu.scene_lights.iter().enumerate() {
            if !l.visible || (l.from_furniture && !options.scene.show_furniture) {
                continue;
            }
            let geom = self.omni_shadows.light_cache.get(light_idx);
            let is_window_flat = l.shape == SceneLightShape::Flat && l.follows_directional_light;
            if is_window_flat
                && (!eval_env.is_day
                    || matches!(geom, CachedLightGeom::Flat { vol, .. } if vol.incidence_cos <= 0.001))
            {
                continue;
            }

            let base_scale = if is_window_flat || l.from_furniture {
                1.0
            } else if l.is_chandelier {
                level_scale
            } else {
                level_scale.clamp(0.01, 1.0)
            };
            let amp = self
                .scene_gpu
                .light_flicker_amp
                .get(light_idx)
                .copied()
                .unwrap_or(0.0);
            let flicker = if options.scene.enable_vfx
                && options.scene.enable_light_flicker
                && amp > 0.0
                && elapsed_sec > 0.0
            {
                let phase = light_idx as f32 * 2.17;
                let wave = (elapsed_sec * 5.3 + phase).sin() * 0.55
                    + (elapsed_sec * 11.7 + phase * 1.9).sin() * 0.30
                    + (elapsed_sec * 19.1 + phase * 0.7).sin() * 0.15;
                (1.0 + amp * wave).clamp(0.75, 1.25)
            } else {
                1.0
            };
            let l_scale = base_scale * flicker;
            if l_scale <= 0.01 {
                continue;
            }

            let (bound_min, bound_max, bs_center, bs_radius) = geom.bounds();
            if let Some(wb) = bank1_water
                && !wb.overlaps_aabb(bound_min, bound_max)
            {
                continue;
            }
            if !frustum.intersects_sphere(bs_center, bs_radius)
                || !frustum.intersects_aabb(bound_min, bound_max)
            {
                continue;
            }
            if use_hiz
                && camera.pos.distance(bs_center) > bs_radius + 0.5
                && self
                    .scene_gpu
                    .hiz
                    .is_aabb_occluded(bound_min, bound_max, camera.pos)
            {
                continue;
            }

            let Some((vol_mesh, depth_mode, vol_world, mut scissor)) =
                classify_light_volume_and_scissor(geom, l, frame, sp, cam_margin)
            else {
                continue;
            };
            if let Some(w_sc) = bank1_scissor {
                let Some(clipped) = intersect_rects(scissor, w_sc) else {
                    continue;
                };
                scissor = clipped;
            }

            self.scratch.local_lights_scratch.push(PreparedLocalLight {
                light_idx,
                l_scale,
                vol_mesh,
                depth_mode,
                vol_world,
                scissor,
            });
        }
    }
}
