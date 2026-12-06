use glam::{Mat4, Vec3, Vec4};

use crate::renderer::camera::write_mat4_rows;
use crate::renderer::culling::{Frustum, HiZOcclusion, dist_sq_point_to_aabb};
use crate::renderer::types::{BatchInstance, PreparedBatch, encode_instance_sky_vis};

pub(crate) fn instance_dither_alpha_from_d2(d2: f32, clip_distance: f32) -> f32 {
    if clip_distance >= 1.0 {
        let dist = d2.sqrt();
        let fade_band = (clip_distance * 0.15).clamp(0.5, 3.0);
        ((clip_distance - dist) / fade_band).clamp(0.01, 1.0)
    } else {
        1.0
    }
}

pub(super) fn instance_dither_alpha(cam_pos: Vec3, inst: &BatchInstance) -> f32 {
    let d2 = if inst.clip_distance >= 1.0 {
        dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
    } else {
        0.0
    };
    instance_dither_alpha_from_d2(d2, inst.clip_distance)
}

#[derive(Clone, Copy)]
pub(super) struct InstancePackCtx {
    pub(super) view: Mat4,
    pub(super) cam_pos: Vec3,
    pub(super) level_scale: f32,
    pub(super) sky_vis: f32,
    pub(super) enable_housing_ssao: bool,
    pub(super) elapsed_sec: f32,
}

#[derive(Clone, Copy)]
pub(super) struct PrevInstancePackCtx {
    pub prev_view: Mat4,
    pub cam_pos: Vec3,
    pub sky_vis: f32,
    pub enable_housing_ssao: bool,
    pub prev_elapsed_sec: f32,
}

pub(super) fn pack_instance_record(
    inst: &BatchInstance,
    inst_idx: usize,
    ctx: &InstancePackCtx,
) -> [f32; 24] {
    let mv_t = (ctx.view * inst.world).transpose();
    let x = mv_t.x_axis.to_array();
    let y = mv_t.y_axis.to_array();
    let z = mv_t.z_axis.to_array();
    let sky = encode_instance_sky_vis(
        inst.receives_room_brightness.then_some(ctx.sky_vis),
        inst.is_furniture,
        ctx.enable_housing_ssao,
    );
    let wave_noise = (ctx.elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin();
    let dither_alpha = instance_dither_alpha(ctx.cam_pos, inst);
    let emissive_pow = inst.obset_emissive_weight
        * if !inst.emissive_enabled {
            0.0
        } else if inst.is_chandelier {
            ctx.level_scale
        } else {
            1.0
        };
    [
        x[0],
        x[1],
        x[2],
        x[3],
        y[0],
        y[1],
        y[2],
        y[3],
        z[0],
        z[1],
        z[2],
        z[3],
        sky,
        ctx.elapsed_sec,
        wave_noise,
        dither_alpha,
        inst.stain_linear[0],
        inst.stain_linear[1],
        inst.stain_linear[2],
        emissive_pow,
        inst.emissive_override[0],
        inst.emissive_override[1],
        inst.emissive_override[2],
        inst.emissive_override[3],
    ]
}

pub(super) fn fill_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    ctx: &InstancePackCtx,
) -> usize {
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let rec = pack_instance_record(&instances[inst_idx], inst_idx, ctx);
        let off = ci * 24;
        scratch[off..off + 24].copy_from_slice(&rec);
    }
    indices.len() * 24
}

pub(super) fn fill_prev_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    ctx: &PrevInstancePackCtx,
) -> usize {
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let inst = &instances[inst_idx];
        let mv_prev_t = (ctx.prev_view * inst.prev_world).transpose();
        let off = ci * 16;
        scratch[off..off + 4].copy_from_slice(&mv_prev_t.x_axis.to_array());
        scratch[off + 4..off + 8].copy_from_slice(&mv_prev_t.y_axis.to_array());
        scratch[off + 8..off + 12].copy_from_slice(&mv_prev_t.z_axis.to_array());
        scratch[off + 12] = encode_instance_sky_vis(
            inst.receives_room_brightness.then_some(ctx.sky_vis),
            inst.is_furniture,
            ctx.enable_housing_ssao,
        );
        scratch[off + 13] = ctx.prev_elapsed_sec;
        scratch[off + 14] = (ctx.prev_elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin();
        scratch[off + 15] = instance_dither_alpha(ctx.cam_pos, inst);
    }
    indices.len() * 16
}

pub(super) fn pack_lightshaft_instance_rows(
    inst_world: Mat4,
    cam_pos: Vec3,
    clip_distance: f32,
) -> [[f32; 4]; 10] {
    let c0 = inst_world.x_axis.truncate();
    let c1 = inst_world.y_axis.truncate();
    let c2 = inst_world.z_axis.truncate();
    let sx_inst = c0.length().max(0.01);
    let sy_inst = c1.length().max(0.01);
    let sz_inst = c2.length().max(0.01);
    let rx = (c0 / sx_inst).normalize_or(Vec3::X);
    let ry = (c1 / sy_inst).normalize_or(Vec3::Y);
    let rz = (c2 / sz_inst).normalize_or(Vec3::Z);
    let rot = Mat4::from_cols(rx.extend(0.0), ry.extend(0.0), rz.extend(0.0), Vec4::W);

    let dist = (inst_world.w_axis.truncate() - cam_pos).length();
    let dist_fade = if clip_distance > 1e-3 {
        1.0 - (dist / clip_distance).clamp(0.0, 1.0).powi(8)
    } else {
        1.0
    };

    let mut rows = [[0.0f32; 4]; 10];
    write_mat4_rows(&mut rows, 0, inst_world, 3);
    write_mat4_rows(&mut rows, 3, rot, 3);
    rows[6] = [sx_inst, sy_inst, sz_inst, dist];
    rows[7] = [dist_fade, dist_fade, dist_fade, 1.0];
    rows[8] = [1.0; 4];
    rows[9] = [1.0; 4];
    rows
}

pub(super) fn collect_filtered_indices(
    batch: &PreparedBatch,
    frustum: &Frustum,
    hiz: &HiZOcclusion,
    cam_pos: Vec3,
    use_hiz: bool,
    show_furniture: bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    if !batch.any_always_visible {
        if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
            return;
        }
        if use_hiz && hiz.is_aabb_occluded(batch.batch_aabb_min, batch.batch_aabb_max, cam_pos) {
            return;
        }
    }
    for (i, inst) in batch.instances.iter().enumerate() {
        if !inst.visible || (!show_furniture && inst.is_furniture) {
            continue;
        }
        if inst.clip_distance >= 1.0
            && dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
                > inst.clip_distance * inst.clip_distance
        {
            continue;
        }
        if !inst.always_visible {
            if !frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                continue;
            }
            if use_hiz
                && !inst.is_animated
                && hiz.is_aabb_occluded(inst.aabb_min, inst.aabb_max, cam_pos)
            {
                continue;
            }
        }
        out.push(i);
    }
}
