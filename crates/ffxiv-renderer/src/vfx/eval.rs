use super::sim::{EmitterPoolState, SimulatedParticle, eval_emit_transform};
use crate::assets::avfx::{AvfxParticleDesc, ColorSample};
use glam::{EulerRot, Mat4, Vec3, Vec4};

pub(super) fn eval_life_frame(desc: &AvfxParticleDesc, elapsed_sec: f32, phase: f32) -> (f32, f32) {
    let life = desc
        .resolved
        .emit_override_life
        .unwrap_or(desc.curves.life_frames);
    if life > 1.0 {
        let raw_frames = elapsed_sec * 30.0 + phase * 30.0;
        let local = raw_frames.rem_euclid(life);
        let frac = (local / life).clamp(0.0, 1.0);
        let fade = (frac * std::f32::consts::PI).sin().max(0.25);
        (local, fade)
    } else {
        let raw = elapsed_sec * 30.0 + phase * 30.0 + 120.0;
        if desc.curves.loop_end_frames > 1.0 {
            (raw.rem_euclid(desc.curves.loop_end_frames), 1.0)
        } else {
            (raw, 1.0)
        }
    }
}

fn compute_tint_rgba_core(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    extra_rgb: [f32; 3],
    extra_a: f32,
    sample: ColorSample,
) -> [f32; 4] {
    let mut c = desc.curves.col_rgb.eval(frame, desc.render.color);
    let mut a_curve = desc.curves.col_a.eval(frame, 1.0);
    if let Some(variation) = &desc.curves.color_variation {
        variation.apply(&mut c, &mut a_curve, frame, sample);
    }
    let a_curve = a_curve.clamp(0., 1.);
    let scla = desc.curves.col_scla.eval(frame, 1.0).clamp(0.0, 8.0);
    // The retail Apricot color evaluator multiplies RGB by Bri (0x14039B390).
    let bri_scale = desc.curves.bri.eval(frame, desc.render.brightness).max(0.);
    let alpha = (inst_tint[3] * a_curve * extra_a * scla * life_fade).clamp(0.0, 1.0);
    [
        c[0].max(0.0) * inst_tint[0] * extra_rgb[0].max(0.0) * bri_scale,
        c[1].max(0.0) * inst_tint[1] * extra_rgb[1].max(0.0) * bri_scale,
        c[2].max(0.0) * inst_tint[2] * extra_rgb[2].max(0.0) * bri_scale,
        alpha,
    ]
}

pub(super) fn compute_tint_rgba(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    sample: ColorSample,
) -> [f32; 4] {
    compute_tint_rgba_core(
        desc,
        inst_tint,
        frame,
        life_fade,
        [1.0, 1.0, 1.0],
        1.0,
        sample,
    )
}

pub(crate) fn compute_particle_tint_rgba(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    sample: ColorSample,
) -> [f32; 4] {
    if let Some(smpl) = &desc.simple {
        let sc = smpl.eval_color(frame);
        compute_tint_rgba_core(
            desc,
            inst_tint,
            frame,
            1.0,
            [sc[0], sc[1], sc[2]],
            sc[3],
            sample,
        )
    } else {
        compute_tint_rgba_core(
            desc,
            inst_tint,
            frame,
            life_fade,
            [1.0, 1.0, 1.0],
            1.0,
            sample,
        )
    }
}

pub(super) fn eval_emitter_world(
    base_world: Mat4,
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
) -> Mat4 {
    base_world
        * eval_emit_transform(
            &desc.resolved.emit,
            desc.resolved.emit_offset,
            desc.resolved.emit_rot,
            desc.resolved.emit_scale,
            pool.emitter_age_frames,
        )
}

fn model_billboard_basis(
    rot_base_dir: i32,
    origin: Vec3,
    inst_world: Mat4,
    camera_pos: Vec3,
    cam_right: Vec3,
    cam_true_up: Vec3,
) -> (Vec3, Vec3, Vec3) {
    let screen_z = cam_right.cross(cam_true_up).normalize_or(Vec3::Z);
    match rot_base_dir {
        4 | 8 => {
            let to_cam = camera_pos - origin;
            let z = Vec3::new(to_cam.x, 0.0, to_cam.z).normalize_or(screen_z);
            let y = Vec3::Y;
            let x = y.cross(z).normalize_or(cam_right);
            (x, y, z)
        }
        5 => (cam_right, cam_true_up, screen_z),
        9 => {
            let axis_y = inst_world.y_axis.truncate().normalize_or(Vec3::Y);
            let to_cam = (camera_pos - origin).normalize_or(screen_z);
            let x = axis_y
                .cross(to_cam)
                .normalize_or(inst_world.x_axis.truncate().normalize_or(cam_right));
            let z = x.cross(axis_y).normalize_or(to_cam);
            (x, axis_y, z)
        }
        _ => {
            let z = (camera_pos - origin).normalize_or(screen_z);
            let x = cam_true_up.cross(z).normalize_or(cam_right);
            let y = z.cross(x).normalize_or(cam_true_up);
            (x, y, z)
        }
    }
}

pub(super) fn eval_model_world(
    desc: &AvfxParticleDesc,
    inst_world: Mat4,
    frame: f32,
    camera_pos: Vec3,
    cam_right: Vec3,
    cam_true_up: Vec3,
) -> Mat4 {
    let px = desc.curves.pos[0].eval(frame, 0.0);
    let py = desc.curves.pos[1].eval(frame, 0.0);
    let pz = desc.curves.pos[2].eval(frame, 0.0);
    let rx = desc.curves.rot[0].eval(frame, 0.0);
    let ry = desc.curves.rot[1].eval(frame, 0.0);
    let rz = desc.curves.rot[2].eval(frame, 0.0);
    let sx = desc.curves.scl[0].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    let sy = desc.curves.scl[1].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    let sz = desc.curves.scl[2].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    match desc.render.rot_base_dir {
        4 | 5 | 6 | 8 | 9 | 10 => {
            let origin = (inst_world * Vec4::new(px, py, pz, 1.0)).truncate();
            let psx = inst_world.x_axis.truncate().length().max(1e-4);
            let psy = inst_world.y_axis.truncate().length().max(1e-4);
            let psz = inst_world.z_axis.truncate().length().max(1e-4);
            let (x_axis, y_axis, z_axis) = model_billboard_basis(
                desc.render.rot_base_dir,
                origin,
                inst_world,
                camera_pos,
                cam_right,
                cam_true_up,
            );
            let bb_rot = Mat4::from_cols(
                x_axis.extend(0.0),
                y_axis.extend(0.0),
                z_axis.extend(0.0),
                Vec4::W,
            );
            Mat4::from_translation(origin)
                * bb_rot
                * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
                * Mat4::from_scale(Vec3::new(psx * sx, psy * sy, psz * sz))
        }
        _ => {
            let local_mat = Mat4::from_translation(Vec3::new(px, py, pz))
                * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
                * Mat4::from_scale(Vec3::new(sx, sy, sz));
            inst_world * local_mat
        }
    }
}

pub(super) fn eval_dist_power(desc: &AvfxParticleDesc, has_texture: bool, frame: f32) -> f32 {
    if desc.textures.td.binding.enabled && has_texture {
        (desc.textures.td.binding.power.eval(frame, 0.08).abs() * 0.18).clamp(0.0, 0.35)
    } else {
        0.0
    }
}

pub(super) struct ModelEmitter<'a> {
    pub index: usize,
    pub desc: &'a AvfxParticleDesc,
    pub pool: &'a EmitterPoolState,
    pub base_world: Mat4,
    pub tint: [f32; 4],
    pub phase: f32,
    pub alpha_scale: f32,
    pub has_dist_texture: bool,
}

pub(super) struct ModelFrame {
    pub elapsed_sec: f32,
    pub camera_pos: Vec3,
    pub cam_right: Vec3,
    pub cam_up: Vec3,
}

pub(super) struct NativeModelDraw {
    pub md_idx: usize,
    pub frame: f32,
    pub world_mat: Mat4,
    pub color_sqrt: [f32; 4],
    pub dist_power: f32,
}

pub(super) fn particle_frame(
    desc: &AvfxParticleDesc,
    particle: Option<&SimulatedParticle>,
    elapsed_sec: f32,
    phase: f32,
) -> (f32, f32) {
    if let Some(p) = particle {
        let frame = desc.simple.as_ref().map_or_else(
            || p.authored_frame(desc),
            |simple| (p.age_sec / p.life_sec.max(0.05)).clamp(0., 1.) * simple.life_frames.max(4.),
        );
        (frame, 1.0)
    } else {
        eval_life_frame(desc, elapsed_sec, phase)
    }
}

pub(super) fn emitter_tint_rgba(
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
    base: [f32; 4],
    particle: Option<&SimulatedParticle>,
    frame: f32,
    fade: f32,
) -> [f32; 4] {
    let tint = pool.parent_tint(desc, base, particle);
    let sample = pool.color_sample(particle);
    if particle.is_some() {
        compute_particle_tint_rgba(desc, tint, frame, fade, sample)
    } else {
        compute_tint_rgba(desc, tint, frame, fade, sample)
    }
}

impl ModelEmitter<'_> {
    fn sample(
        &self,
        camera: &ModelFrame,
        emitter_world: Mat4,
        particle: Option<&SimulatedParticle>,
    ) -> Option<NativeModelDraw> {
        let desc = self.desc;
        let (frame, fade) = particle_frame(desc, particle, camera.elapsed_sec, self.phase);
        let mut color_sqrt = emitter_tint_rgba(desc, self.pool, self.tint, particle, frame, fade);
        color_sqrt[3] *= self.alpha_scale;
        if color_sqrt[3] <= 0.005 {
            return None;
        }
        let placed = particle.map_or(emitter_world, |p| {
            emitter_world * Mat4::from_translation(p.pos_local)
        });
        let world_mat = eval_model_world(
            desc,
            placed,
            frame,
            camera.camera_pos,
            camera.cam_right,
            camera.cam_up,
        );
        Some(NativeModelDraw {
            md_idx: self.index,
            frame,
            world_mat,
            color_sqrt,
            dist_power: eval_dist_power(desc, self.has_dist_texture, frame),
        })
    }
}

pub(super) fn append_model_draws(
    out: &mut Vec<NativeModelDraw>,
    limit: usize,
    camera: &ModelFrame,
    model: &ModelEmitter<'_>,
) {
    if out.len() >= limit {
        return;
    }
    let world = eval_emitter_world(model.base_world, model.desc, model.pool);
    if model.pool.is_persistent {
        out.extend(model.sample(camera, world, None));
    } else {
        let remaining = limit - out.len();
        out.extend(
            model
                .pool
                .particles
                .iter()
                .filter_map(|p| model.sample(camera, world, Some(p)))
                .take(remaining),
        );
    }
}

/// Evaluates retail `Data.Moph` (`0x1403F04D3..0x1403F0553`):
/// returns adjacent target indices `(idx_a, idx_b)` and blend weight `w` in `[0, 1]`.
pub(crate) fn eval_morph_segment(
    curve: &crate::assets::avfx::AvfxCurve1,
    target_count: usize,
    frame: f32,
) -> (usize, usize, f32) {
    if target_count < 2 {
        return (0, 0, 0.0);
    }
    let val = curve.eval(frame, 0.0);
    let max_seg = (target_count - 2) as isize;
    let seg = (val.floor() as isize).clamp(0, max_seg) as usize;
    let weight = (val - seg as f32).clamp(0.0, 1.0);
    (seg, seg + 1, weight)
}

fn blend_f16_quad(a: &[u8], b: &[u8], inv: f32, w: f32, out: &mut Vec<u8>) {
    for k in 0..4 {
        let fa = half::f16::from_le_bytes([a[k * 2], a[k * 2 + 1]]).to_f32();
        let fb = half::f16::from_le_bytes([b[k * 2], b[k * 2 + 1]]).to_f32();
        out.extend_from_slice(&half::f16::from_f32(fa * inv + fb * w).to_le_bytes());
    }
}

/// Linearly blends two retail 36-byte `VDrw` vertex streams into `out`:
/// `POSITION0` (`4xf16`), `NORMAL0` (`4xu8` UNORM, XYZ re-normalized), `TANGENT0` (`4xu8`),
/// `COLOR0` (`4xu8`), `TEXCOORD0` (`4xf16`), and `TEXCOORD1` (`4xf16`).
pub(crate) fn blend_vdrw_vertices(raw_a: &[u8], raw_b: &[u8], weight: f32, out: &mut Vec<u8>) {
    const STRIDE: usize = 36;
    let count = raw_a.len().min(raw_b.len()) / STRIDE;
    out.clear();
    out.reserve(count * STRIDE);
    let w = weight.clamp(0.0, 1.0);
    if w <= 1e-6 {
        out.extend_from_slice(&raw_a[..count * STRIDE]);
        return;
    }
    if w >= 1.0 - 1e-6 {
        out.extend_from_slice(&raw_b[..count * STRIDE]);
        return;
    }
    let inv = 1.0 - w;
    let lerp_u8 = |a: u8, b: u8| -> u8 {
        (f32::from(a) * inv + f32::from(b) * w)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    for i in 0..count {
        let o = i * STRIDE;
        let va = &raw_a[o..o + STRIDE];
        let vb = &raw_b[o..o + STRIDE];
        blend_f16_quad(&va[0..8], &vb[0..8], inv, w, out);
        let na = Vec3::new(
            f32::from(va[8]) - 127.5,
            f32::from(va[9]) - 127.5,
            f32::from(va[10]) - 127.5,
        );
        let nb = Vec3::new(
            f32::from(vb[8]) - 127.5,
            f32::from(vb[9]) - 127.5,
            f32::from(vb[10]) - 127.5,
        );
        let n = (na * inv + nb * w).normalize_or(Vec3::Y);
        out.push(((n.x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(((n.y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(((n.z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(lerp_u8(va[11], vb[11]));
        for k in 12..20 {
            out.push(lerp_u8(va[k], vb[k]));
        }
        blend_f16_quad(&va[20..28], &vb[20..28], inv, w, out);
        blend_f16_quad(&va[28..36], &vb[28..36], inv, w, out);
    }
}

#[cfg(test)]
mod tests;
