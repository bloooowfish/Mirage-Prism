use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};
use crate::renderer::vfx::VfxQuadEmitter;
use crate::renderer::vfx::sim::{SimulatedParticle, eval_ptcl_pos_offset};
use glam::{EulerRot, Mat4, Vec3, Vec4};

pub(super) fn eval_sim_particle_quad(
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    cam_right: Vec3,
    cam_up: Vec3,
) -> (f32, f32, Vec3, Vec3, Vec3, f32, f32, f32) {
    let frac = (p.age_sec / p.life_sec.max(0.05)).clamp(0.0, 1.0);
    let (p_frame, p_fade, base_sx, base_sy) = if let Some(smpl) = &em.desc.simple {
        let lf = smpl.life_frames.max(2.0);
        let bs = smpl.eval_scale(frac);
        (frac * lf, 1.0, bs[0] * 2.0, bs[1] * 2.0)
    } else {
        let pf = p.authored_frame(&em.desc);
        (
            pf,
            1.0,
            em.desc.scl_curves[0].eval(pf, em.desc.scale[0]).abs(),
            em.desc.scl_curves[1].eval(pf, em.desc.scale[1]).abs(),
        )
    };
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, p_frame);
    let local = p.pos_local + ptcl_off;
    let center = (emit_world * Vec4::new(local.x, local.y, local.z, 1.0)).truncate();
    let sx = (base_sx * em.inst_scale_x * p.scale_mul).clamp(0.02, 10.0);
    let sy = (base_sy * em.inst_scale_y * p.scale_mul).clamp(0.02, 10.0);
    let mut spin_z = 0.0f32;
    let (right, up) = match em.desc.kind {
        AvfxParticleKind::Quad => {
            if em.desc.rot_base_dir == 6 {
                let rz_e = em.desc.rot_curves[2].eval(p_frame, 0.0) + p.rot.z;
                let (s, c) = rz_e.sin_cos();
                (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
            } else {
                let rx_e = em.desc.rot_curves[0].eval(p_frame, 0.0) + p.rot.x;
                let ry_e = em.desc.rot_curves[1].eval(p_frame, 0.0) + p.rot.y;
                let rz_e = em.desc.rot_curves[2].eval(p_frame, 0.0) + p.rot.z;
                let q_mat = emit_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
                (
                    q_mat.x_axis.truncate().normalize_or(Vec3::X),
                    q_mat.y_axis.truncate().normalize_or(Vec3::Y),
                )
            }
        }
        AvfxParticleKind::Windmill => {
            spin_z = p.rot.z
                + em.desc.rot_curves[2].eval(p_frame, 0.0)
                + em.desc
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(p_frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
        }
        _ => {
            if em.desc.simple.is_some() {
                spin_z = p.rot.z;
            }
            (cam_right, cam_up)
        }
    };
    (p_frame, p_fade, center, right, up, spin_z, sx, sy)
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group the existing per-shape geometry inputs"
)]
pub(super) fn eval_quad_motion(
    em: &VfxQuadEmitter,
    sub_i: u8,
    frame: f32,
    elapsed_sec: f32,
    base_sx: f32,
    base_sy: f32,
    cam_right: Vec3,
    cam_up: Vec3,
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
            if em.desc.rot_base_dir == 6 {
                let rz_e = em.desc.rot_curves[2].eval(frame, 0.0);
                let (s, c) = rz_e.sin_cos();
                (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
            } else {
                let rx_e = em.desc.rot_curves[0].eval(frame, 0.0);
                let ry_e = em.desc.rot_curves[1].eval(frame, 0.0);
                let rz_e = em.desc.rot_curves[2].eval(frame, 0.0);
                let q_mat = em.inst_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
                (
                    q_mat.x_axis.truncate().normalize_or(Vec3::X),
                    q_mat.y_axis.truncate().normalize_or(Vec3::Y),
                )
            }
        }
        AvfxParticleKind::Windmill => {
            spin_z = em.desc.rot_curves[2].eval(frame, 0.0)
                + em.desc
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
        }
        _ => (cam_right, cam_up),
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

pub(super) fn compute_decal_world(
    desc: &AvfxParticleDesc,
    emit_world: Mat4,
    scaling_scale: f32,
    frame: f32,
) -> Mat4 {
    let px = desc.pos_curves[0].eval(frame, 0.0);
    let py = desc.pos_curves[1].eval(frame, 0.0);
    let pz = desc.pos_curves[2].eval(frame, 0.0);
    let rx = desc.rot_curves[0].eval(frame, 0.0);
    let ry = desc.rot_curves[1].eval(frame, 0.0);
    let rz = desc.rot_curves[2].eval(frame, 0.0);
    let sx = desc.scl_curves[0]
        .eval(frame, desc.scale[0])
        .abs()
        .clamp(0.05, 16.0)
        * scaling_scale;
    let sy = desc.scl_curves[1]
        .eval(frame, desc.scale[1])
        .abs()
        .clamp(0.05, 16.0)
        * scaling_scale;
    let sz = desc.scl_curves[2]
        .eval(frame, desc.scale[0].max(desc.scale[1]))
        .abs()
        .clamp(0.05, 16.0)
        * scaling_scale;
    let local_mat = Mat4::from_translation(Vec3::new(px, py, pz))
        * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
        * Mat4::from_scale(Vec3::new(sx, sy, sz));
    emit_world * local_mat
}
