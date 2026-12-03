use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};
use crate::renderer::vfx::VfxQuadEmitter;
use crate::renderer::vfx::sim::{SimulatedParticle, eval_ptcl_pos_offset};
use glam::{EulerRot, Mat4, Vec3, Vec4};

#[derive(Clone, Copy)]
pub(crate) struct QuadCameraBasis {
    pub(crate) camera_pos: Vec3,
    pub(crate) cam_right: Vec3,
    pub(crate) cam_up: Vec3,
    pub(crate) cam_true_up: Vec3,
}

/// Computes world-space quad `(right, up)` axes from retail `RBDT` billboard mode and local Euler angles.
pub(crate) fn quad_basis(
    desc: &AvfxParticleDesc,
    world_mat: Mat4,
    center: Vec3,
    rot_euler: Vec3,
    cam: &QuadCameraBasis,
) -> (Vec3, Vec3) {
    let screen_z = cam.cam_right.cross(cam.cam_true_up).normalize_or(Vec3::Z);
    let (rx, ry, rz) = (rot_euler.x, rot_euler.y, rot_euler.z);
    let bb_axes = match desc.render.rot_base_dir {
        // World Y-axis cylindrical billboard
        4 | 8 => {
            let to_cam = cam.camera_pos - center;
            let z = Vec3::new(to_cam.x, 0.0, to_cam.z).normalize_or(screen_z);
            let y = Vec3::Y;
            let x = y.cross(z).normalize_or(cam.cam_right);
            Some((x, y, z))
        }
        // Screen-aligned billboard
        5 => Some((cam.cam_right, cam.cam_true_up, screen_z)),
        // Camera billboard (facing camera position)
        6 | 10 => {
            let z = (cam.camera_pos - center).normalize_or(screen_z);
            let x = cam.cam_true_up.cross(z).normalize_or(cam.cam_right);
            let y = z.cross(x).normalize_or(cam.cam_true_up);
            Some((x, y, z))
        }
        // Local Y-axis cylindrical billboard
        9 => {
            let axis_y = world_mat.y_axis.truncate().normalize_or(Vec3::Y);
            let to_cam = (cam.camera_pos - center).normalize_or(screen_z);
            let x = axis_y
                .cross(to_cam)
                .normalize_or(world_mat.x_axis.truncate().normalize_or(cam.cam_right));
            let z = x.cross(axis_y).normalize_or(to_cam);
            Some((x, axis_y, z))
        }
        _ => None,
    };
    if let Some((x_axis, y_axis, z_axis)) = bb_axes {
        let bb_rot = Mat4::from_cols(
            x_axis.extend(0.0),
            y_axis.extend(0.0),
            z_axis.extend(0.0),
            Vec4::W,
        );
        let q_mat = bb_rot * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz);
        (
            q_mat.x_axis.truncate().normalize_or(cam.cam_right),
            q_mat.y_axis.truncate().normalize_or(cam.cam_true_up),
        )
    } else {
        let q_mat = world_mat * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz);
        (
            q_mat.x_axis.truncate().normalize_or(Vec3::X),
            q_mat.y_axis.truncate().normalize_or(Vec3::Y),
        )
    }
}

/// Evaluates retail `Smpl` world position and full quad extents `(center, sx, sy)`
/// applying `Ptcl`'s local transform (`Pos`/`Rot`/`Scl`, `bBnP` at `0x1403FB552`)
/// and `bSnP` scale inheritance (`0x1403FB02E`, `0x1403FCA89`, `0x1403B1580`).
pub(crate) fn eval_smpl_quad_placement(
    desc: &AvfxParticleDesc,
    smpl: &crate::assets::avfx::AvfxSimpleParticle,
    emit_world: Mat4,
    inst_scale: [f32; 2],
    ptcl_frame: f32,
    p: &SimulatedParticle,
) -> (Vec3, f32, f32) {
    let ptcl_off = eval_ptcl_pos_offset(desc, ptcl_frame);
    let ptcl_rot = Vec3::new(
        desc.curves.rot[0].eval(ptcl_frame, 0.0),
        desc.curves.rot[1].eval(ptcl_frame, 0.0),
        desc.curves.rot[2].eval(ptcl_frame, 0.0),
    );
    let ptcl_scl = Vec3::new(
        desc.curves.scl[0]
            .eval(ptcl_frame, 1.0)
            .abs()
            .clamp(0.01, 10.0),
        desc.curves.scl[1]
            .eval(ptcl_frame, 1.0)
            .abs()
            .clamp(0.01, 10.0),
        desc.curves.scl[2]
            .eval(ptcl_frame, 1.0)
            .abs()
            .clamp(0.01, 10.0),
    );
    let ptcl_mat = Mat4::from_translation(ptcl_off)
        * Mat4::from_euler(EulerRot::YXZ, ptcl_rot.y, ptcl_rot.x, ptcl_rot.z)
        * Mat4::from_scale(ptcl_scl);
    let center = (emit_world * ptcl_mat).transform_point3(p.pos_local);
    let frac = (p.age_sec / p.life_sec.max(0.05)).clamp(0.0, 1.0);
    let bs = smpl.eval_scale(frac);
    // Retail `0x1403FB02E` (`bSnP!=0`): extracts full `emit_world * ptcl_mat` scale.
    // Retail `0x1403FCA89` (`bSnP==0`): uses parent (`[rcx+0x200]->vt+0x38`) scale only,
    // excluding `Ptcl.Scl` so spawning-volume squash does not distort particle quad aspect.
    let (parent_sx, parent_sy) = if smpl.scale_on_parent {
        (inst_scale[0] * ptcl_scl.x, inst_scale[1] * ptcl_scl.y)
    } else {
        (inst_scale[0], inst_scale[1])
    };
    let sx = (bs[0] * 2.0 * parent_sx * p.scale_mul).clamp(0.005, 10.0);
    let sy = (bs[1] * 2.0 * parent_sy * p.scale_mul_y).clamp(0.005, 10.0);
    (center, sx, sy)
}

pub(super) fn eval_sim_particle_quad(
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    cam: &QuadCameraBasis,
) -> (f32, f32, Vec3, Vec3, Vec3, f32, f32, f32) {
    let frac = (p.age_sec / p.life_sec.max(0.05)).clamp(0.0, 1.0);
    let (p_frame, p_fade, center, sx, sy) = if let Some(smpl) = &em.desc.simple {
        let lf = smpl.life_frames.max(2.0);
        let (center, sx, sy) = eval_smpl_quad_placement(
            &em.desc,
            smpl,
            emit_world,
            [em.inst_scale_x, em.inst_scale_y],
            em.pool.emitter_age_frames,
            p,
        );
        (frac * lf, 1.0, center, sx, sy)
    } else {
        let pf = p.authored_frame(&em.desc);
        let base_sx = em.desc.curves.scl[0]
            .eval(pf, em.desc.render.scale[0])
            .abs();
        let base_sy = em.desc.curves.scl[1]
            .eval(pf, em.desc.render.scale[1])
            .abs();
        let ptcl_off = eval_ptcl_pos_offset(&em.desc, pf);
        let local = p.pos_local + ptcl_off;
        let center = (emit_world * Vec4::new(local.x, local.y, local.z, 1.0)).truncate();
        let sx = (base_sx * em.inst_scale_x * p.scale_mul).clamp(0.02, 10.0);
        let sy = (base_sy * em.inst_scale_y * p.scale_mul_y).clamp(0.02, 10.0);
        (pf, 1.0, center, sx, sy)
    };
    let mut spin_z = 0.0f32;
    let (right, up) = match em.desc.kind {
        AvfxParticleKind::Quad => {
            let rot = Vec3::new(
                em.desc.curves.rot[0].eval(p_frame, 0.0) + p.rot.x,
                em.desc.curves.rot[1].eval(p_frame, 0.0) + p.rot.y,
                em.desc.curves.rot[2].eval(p_frame, 0.0) + p.rot.z,
            );
            quad_basis(&em.desc, emit_world, center, rot, cam)
        }
        AvfxParticleKind::Windmill => {
            spin_z = p.rot.z
                + em.desc.curves.rot[2].eval(p_frame, 0.0)
                + em.desc
                    .textures
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(p_frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (
                cam.cam_right * c + cam.cam_true_up * s,
                cam.cam_true_up * c - cam.cam_right * s,
            )
        }
        _ => {
            if em.desc.simple.is_some() {
                spin_z = p.rot.z;
            }
            (cam.cam_right, cam.cam_up)
        }
    };
    (p_frame, p_fade, center, right, up, spin_z, sx, sy)
}

pub(super) fn eval_quad_motion(
    em: &VfxQuadEmitter,
    sub_i: u8,
    frame: f32,
    elapsed_sec: f32,
    base_sx: f32,
    base_sy: f32,
    cam: &QuadCameraBasis,
) -> (Vec3, Vec3, Vec3, f32, f32, f32, f32) {
    let p = em.phase + f32::from(sub_i) * 1.91;
    let steady_windmill = em.count == 1 && em.desc.kind == AvfxParticleKind::Windmill;
    let flicker = if steady_windmill {
        1.0
    } else if em.count == 1 {
        0.92 + 0.08 * (elapsed_sec * 6.5 + p).sin()
    } else {
        let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
        (cycle * std::f32::consts::PI).sin().max(0.25)
    };
    let drift = if em.count > 1 && em.desc.kind != AvfxParticleKind::Quad {
        let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
        Vec3::new(
            (elapsed_sec * 2.1 + p).sin() * base_sx * 0.28,
            (cycle - 0.25) * base_sy * 0.65,
            (elapsed_sec * 1.7 + p).cos() * base_sx * 0.28,
        )
    } else if em.count > 1 {
        let spread = (f32::from(sub_i) / f32::from(em.count.max(2)) - 0.5) * 0.16;
        em.inst_world.x_axis.truncate().normalize_or(Vec3::X) * spread
    } else if steady_windmill {
        Vec3::ZERO
    } else {
        Vec3::new(0.0, (elapsed_sec * 4.2 + p).sin() * base_sy * 0.03, 0.0)
    };
    let center = em.world_pos + drift;
    let mut spin_z = 0.0f32;
    let (right, up) = match em.desc.kind {
        AvfxParticleKind::Quad => {
            let rot = Vec3::new(
                em.desc.curves.rot[0].eval(frame, 0.0),
                em.desc.curves.rot[1].eval(frame, 0.0),
                em.desc.curves.rot[2].eval(frame, 0.0),
            );
            quad_basis(&em.desc, em.inst_world, center, rot, cam)
        }
        AvfxParticleKind::Windmill => {
            spin_z = em.desc.curves.rot[2].eval(frame, 0.0)
                + em.desc
                    .textures
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (
                cam.cam_right * c + cam.cam_true_up * s,
                cam.cam_true_up * c - cam.cam_right * s,
            )
        }
        _ => (cam.cam_right, cam.cam_up),
    };
    let sx = base_sx * (0.95 + 0.05 * flicker);
    let sy = base_sy * flicker;
    (center, right, up, spin_z, flicker, sx, sy)
}

pub(super) fn to_sqrt_rgb3(rgb: [f32; 3]) -> [f32; 3] {
    [
        rgb[0].max(0.0).sqrt(),
        rgb[1].max(0.0).sqrt(),
        rgb[2].max(0.0).sqrt(),
    ]
}

pub(super) fn to_int4_scaled(c: [f32; 4]) -> [i32; 4] {
    [
        (c[0] * 1000.0).round() as i32,
        (c[1] * 1000.0).round() as i32,
        (c[2] * 1000.0).round() as i32,
        (c[3] * 1000.0).round() as i32,
    ]
}
