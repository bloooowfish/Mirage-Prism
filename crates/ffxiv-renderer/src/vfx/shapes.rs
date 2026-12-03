use glam::{Mat4, Vec3, Vec4};

use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};

use super::native_apricot::{ApricotPowderVertex, ApricotShapeVertex};
use super::shader::MAX_QUAD_VERTS;
use super::sim::{SimulatedParticle, eval_ptcl_pos_offset};
use super::{VfxQuadEmitter, eval_uv_point, to_int4_scaled};

fn eval_desc_uv_point(
    desc: &AvfxParticleDesc,
    idx: usize,
    frame: f32,
    du: f32,
    dv: f32,
) -> [f32; 2] {
    let mut uv = eval_uv_point(&desc.textures.uv_sets, idx, frame, du, dv);
    if idx == desc.textures.tc[0].binding.uv_set
        && let Some(smpl) = &desc.simple
        && (smpl.uv_cell_u > 1 || smpl.uv_cell_v > 1)
    {
        let cu = u32::from(smpl.uv_cell_u.max(1));
        let cv = u32::from(smpl.uv_cell_v.max(1));
        let total = (cu * cv).max(1);
        let cell = ((frame / smpl.uv_interval.max(1.0)).floor().max(0.0) as u32) % total;
        let cx = cell % cu;
        let cy = cell / cu;
        uv[0] = (uv[0] + cx as f32) / cu as f32;
        uv[1] = (uv[1] + cy as f32) / cv as f32;
    }
    uv
}

fn make_shape_vert(
    desc: &AvfxParticleDesc,
    frame: f32,
    p: Vec3,
    col_sqrt: [f32; 4],
    du: f32,
    dv: f32,
    dist_power: f32,
) -> ApricotShapeVertex {
    let u0 = eval_desc_uv_point(desc, 0, frame, du, dv);
    let u1 = eval_desc_uv_point(desc, 1, frame, du, dv);
    let u2 = eval_desc_uv_point(desc, 2, frame, du, dv);
    let u3 = eval_desc_uv_point(desc, 3, frame, du, dv);
    ApricotShapeVertex {
        pos_depth: [p.x, p.y, p.z, desc.render.depth_offset],
        color_int4: to_int4_scaled(col_sqrt),
        uv0_uv1_int4: to_int4_scaled([u0[0], u0[1], u1[0], u1[1]]),
        uv2_uv3_int4: to_int4_scaled([u2[0], u2[1], u3[0], u3[1]]),
        dist_param: [dist_power, dist_power, 1.0, 0.0],
    }
}

pub(crate) type WindmillQuadrant = ([(f32, f32); 4], [(f32, f32); 4]);

pub(crate) fn windmill_quadrants(mirror: bool) -> [WindmillQuadrant; 4] {
    [
        (
            [(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0), (-1.0, 1.0)],
            [(-0.5, 0.5), (0.5, 0.5), (0.5, -0.5), (-0.5, -0.5)],
        ),
        (
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            if mirror {
                [(0.5, 0.5), (-0.5, 0.5), (-0.5, -0.5), (0.5, -0.5)]
            } else {
                [(0.5, 0.5), (0.5, -0.5), (-0.5, -0.5), (-0.5, 0.5)]
            },
        ),
        (
            [(0.0, -1.0), (1.0, -1.0), (1.0, 0.0), (0.0, 0.0)],
            [(0.5, -0.5), (-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)],
        ),
        (
            [(-1.0, -1.0), (0.0, -1.0), (0.0, 0.0), (-1.0, 0.0)],
            if mirror {
                [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
            } else {
                [(-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5), (0.5, -0.5)]
            },
        ),
    ]
}

pub(super) struct ShapeQuadArgs<'a> {
    pub(super) desc: &'a AvfxParticleDesc,
    pub(super) frame: f32,
    pub(super) center: Vec3,
    pub(super) right: Vec3,
    pub(super) up: Vec3,
    pub(super) sx: f32,
    pub(super) sy: f32,
    pub(super) col_sqrt: [f32; 4],
    pub(super) dist_power: f32,
}

pub(super) fn push_shape_quad(out: &mut Vec<ApricotShapeVertex>, args: &ShapeQuadArgs<'_>) {
    let &ShapeQuadArgs {
        desc,
        frame,
        center,
        right,
        up,
        sx,
        sy,
        col_sqrt,
        dist_power,
    } = args;
    let hx = right * (sx * 0.5);
    let hy = up * (sy * 0.5);
    if desc.kind == AvfxParticleKind::Windmill {
        for (p_fracs, uvs) in windmill_quadrants(desc.render.windmill_uv_type == 1) {
            let mk_v = |k: usize| {
                let (fx, fy) = p_fracs[k];
                let (du, dv) = uvs[k];
                make_shape_vert(
                    desc,
                    frame,
                    center + hx * fx + hy * fy,
                    col_sqrt,
                    du,
                    dv,
                    dist_power,
                )
            };
            let v0 = mk_v(0);
            let v1 = mk_v(1);
            let v2 = mk_v(2);
            let v3 = mk_v(3);
            out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        return;
    }
    let a = make_shape_vert(
        desc,
        frame,
        center - hx - hy,
        col_sqrt,
        -0.5,
        0.5,
        dist_power,
    );
    let b = make_shape_vert(
        desc,
        frame,
        center + hx - hy,
        col_sqrt,
        0.5,
        0.5,
        dist_power,
    );
    let c = make_shape_vert(
        desc,
        frame,
        center + hx + hy,
        col_sqrt,
        0.5,
        -0.5,
        dist_power,
    );
    let d = make_shape_vert(
        desc,
        frame,
        center - hx + hy,
        col_sqrt,
        -0.5,
        -0.5,
        dist_power,
    );
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

pub(super) struct PowderQuad {
    pub(super) center: Vec3,
    pub(super) spin_z: f32,
    pub(super) size: [f32; 2],
    pub(super) col_sqrt: [f32; 4],
    pub(super) flip_u: bool,
}

pub(super) fn push_powder_quad(
    out: &mut Vec<ApricotPowderVertex>,
    desc: &AvfxParticleDesc,
    frame: f32,
    quad: PowderQuad,
) {
    let hx = quad.size[0] * 0.5;
    let hy = quad.size[1] * 0.5;
    let vcol = to_int4_scaled(quad.col_sqrt);
    let wc = quad.center.to_array();
    let rot_xyz = [0.0, 0.0, quad.spin_z];
    let mk_v = |lx: f32, ly: f32, du: f32, dv: f32| ApricotPowderVertex {
        local_pos: [lx, ly, desc.render.depth_offset],
        rot_xyz,
        world_center: wc,
        uv: eval_desc_uv_point(desc, desc.textures.tc[0].binding.uv_set, frame, du, dv),
        color_int4: vcol,
    };
    if desc.kind == AvfxParticleKind::Windmill {
        for (p_fracs, uvs) in windmill_quadrants(desc.render.windmill_uv_type == 1) {
            let v0 = mk_v(p_fracs[0].0 * hx, p_fracs[0].1 * hy, uvs[0].0, uvs[0].1);
            let v1 = mk_v(p_fracs[1].0 * hx, p_fracs[1].1 * hy, uvs[1].0, uvs[1].1);
            let v2 = mk_v(p_fracs[2].0 * hx, p_fracs[2].1 * hy, uvs[2].0, uvs[2].1);
            let v3 = mk_v(p_fracs[3].0 * hx, p_fracs[3].1 * hy, uvs[3].0, uvs[3].1);
            out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        return;
    }
    let [pvtx, pvty] = desc.simple.as_ref().map_or([0.0, 0.0], |s| s.pivot);
    let x0 = hx * (pvtx - 1.0);
    let x1 = hx * (pvtx + 1.0);
    let y0 = hy * (pvty - 1.0);
    let y1 = hy * (pvty + 1.0);
    let (u0, u1) = if quad.flip_u {
        (0.5, -0.5)
    } else {
        (-0.5, 0.5)
    };
    let v0 = mk_v(x0, y0, u0, 0.5);
    let v1 = mk_v(x1, y0, u1, 0.5);
    let v2 = mk_v(x1, y1, u1, -0.5);
    let v3 = mk_v(x0, y1, u0, -0.5);
    out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn eval_ribbon_endpoints(
    desc: &AvfxParticleDesc,
    frame: f32,
    base_col: [f32; 4],
) -> ([f32; 4], [f32; 4]) {
    let cb = desc.geom.col_begin_rgb.eval(frame, [1.0; 3]);
    let ab = desc.geom.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
    let ce = desc.geom.col_end_rgb.eval(frame, [1.0; 3]);
    let ae = desc.geom.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
    (
        [
            base_col[0] * cb[0].max(0.0),
            base_col[1] * cb[1].max(0.0),
            base_col[2] * cb[2].max(0.0),
            base_col[3] * ab,
        ],
        [
            base_col[0] * ce[0].max(0.0),
            base_col[1] * ce[1].max(0.0),
            base_col[2] * ce[2].max(0.0),
            base_col[3] * ae,
        ],
    )
}

pub(super) struct ShapeStrokeArgs<'a> {
    pub(super) em: &'a VfxQuadEmitter,
    pub(super) particle: &'a SimulatedParticle,
    pub(super) emit_world: Mat4,
    pub(super) frame: f32,
    pub(super) base_sx: f32,
    pub(super) base_col: [f32; 4],
    pub(super) dist_power: f32,
    pub(super) camera_pos: Vec3,
    pub(super) cam_right: Vec3,
}

pub(super) fn emit_polyline_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    args: &ShapeStrokeArgs<'_>,
) {
    let &ShapeStrokeArgs {
        em,
        particle: p,
        emit_world,
        frame,
        base_col,
        dist_power,
        camera_pos,
        cam_right,
        ..
    } = args;
    let g = &em.desc.geom;
    let axis_scale = em.inst_scale_x.max(em.inst_scale_y).clamp(0.05, 4.0);
    let base_w = (g.width.eval(frame, 0.14).abs() * axis_scale).clamp(0.015, 2.0);
    let wb = g.width_begin.eval(frame, 1.0).abs().clamp(0.0, 4.0);
    let wc = g.width_center.eval(frame, 1.0).abs().clamp(0.0, 4.0);
    let we = g.width_end.eval(frame, 0.2).abs().clamp(0.0, 4.0);
    let (col_b, col_e) = eval_ribbon_endpoints(&em.desc, frame, base_col);

    let trail_world = em.base_world;
    let mut pts: Vec<Vec3> = Vec::with_capacity(p.trail.len().max(4));
    for &lp in &p.trail {
        pts.push((trail_world * Vec4::new(lp.x, lp.y, lp.z, 1.0)).truncate());
    }
    let arc_len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if pts.len() < 2 || arc_len < 1e-3 {
        let len = (g.length.eval(frame, 0.75).abs() * axis_scale).clamp(0.1, 4.0);
        let head =
            (emit_world * Vec4::new(p.pos_local.x, p.pos_local.y, p.pos_local.z, 1.0)).truncate();
        let dir_l = if p.vel_local.length_squared() > 1e-4 {
            p.vel_local.normalize()
        } else {
            Vec3::Y
        };
        let dir_w = (emit_world * dir_l.extend(0.0))
            .truncate()
            .normalize_or(Vec3::Y);
        pts.clear();
        for k in 0..4 {
            let t = k as f32 / 3.0;
            pts.push(head - dir_w * (len * (1.0 - t)));
        }
    }
    let segs = pts.len() - 1;
    if out.len() + segs * 6 > MAX_QUAD_VERTS {
        return;
    }

    let sample_node = |idx: usize| -> (Vec3, Vec3, f32, [f32; 4]) {
        let pos = pts[idx];
        let prev = pts[idx.saturating_sub(1)];
        let next = pts[(idx + 1).min(pts.len() - 1)];
        let tangent = (next - prev).normalize_or(Vec3::Y);
        let to_cam = (camera_pos - pos).normalize_or(Vec3::Z);
        let side = tangent.cross(to_cam).normalize_or(cam_right);
        let t = idx as f32 / (pts.len() - 1) as f32;
        let taper = if t < 0.5 {
            wb + (wc - wb) * (t * 2.0)
        } else {
            wc + (we - wc) * ((t - 0.5) * 2.0)
        };
        let half_w = (base_w * taper * 0.5).max(0.005);
        (
            pos - side * half_w,
            pos + side * half_w,
            t,
            lerp_rgba(col_b, col_e, t),
        )
    };

    let (mut l0, mut r0, mut t0, mut c0) = sample_node(0);
    for idx in 1..pts.len() {
        let (l1, r1, t1, c1) = sample_node(idx);
        let a = make_shape_vert(&em.desc, frame, l0, c0, t0 - 0.5, -0.5, dist_power);
        let b = make_shape_vert(&em.desc, frame, r0, c0, t0 - 0.5, 0.5, dist_power);
        let c = make_shape_vert(&em.desc, frame, r1, c1, t1 - 0.5, 0.5, dist_power);
        let d = make_shape_vert(&em.desc, frame, l1, c1, t1 - 0.5, -0.5, dist_power);
        out.extend_from_slice(&[a, b, c, a, c, d]);
        l0 = l1;
        r0 = r1;
        t0 = t1;
        c0 = c1;
    }
}

pub(super) fn emit_line_shape_verts(out: &mut Vec<ApricotShapeVertex>, args: &ShapeStrokeArgs<'_>) {
    if out.len() + 6 > MAX_QUAD_VERTS {
        return;
    }
    let &ShapeStrokeArgs {
        em,
        particle: p,
        emit_world,
        frame,
        base_sx,
        base_col,
        dist_power,
        camera_pos,
        cam_right,
    } = args;
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, frame);
    let lp0 = p.pos_local + ptcl_off;
    let p0 = (emit_world * Vec4::new(lp0.x, lp0.y, lp0.z, 1.0)).truncate();
    let dir_l = if p.vel_local.length_squared() > 1e-4 {
        p.vel_local.normalize()
    } else {
        Vec3::Y
    };
    let dir_w = (emit_world * dir_l.extend(0.0))
        .truncate()
        .normalize_or(Vec3::Y);
    let len = (em.desc.geom.length.eval(frame, 0.55).abs() * em.inst_scale_y).clamp(0.05, 6.0);
    let p1 = p0 + dir_w * len;
    let side = dir_w
        .cross((camera_pos - p0).normalize_or(Vec3::Z))
        .normalize_or(cam_right)
        * (base_sx * 0.35).max(0.01);
    let (col_b, col_e) = eval_ribbon_endpoints(&em.desc, frame, base_col);
    let a = make_shape_vert(&em.desc, frame, p0 - side, col_b, -0.5, -0.5, dist_power);
    let b = make_shape_vert(&em.desc, frame, p0 + side, col_b, -0.5, 0.5, dist_power);
    let c = make_shape_vert(&em.desc, frame, p1 + side, col_e, 0.5, 0.5, dist_power);
    let d = make_shape_vert(&em.desc, frame, p1 - side, col_e, 0.5, -0.5, dist_power);
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

pub(super) fn emit_laser_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    args: &ShapeStrokeArgs<'_>,
) {
    if out.len() + 6 > MAX_QUAD_VERTS {
        return;
    }
    let &ShapeStrokeArgs {
        em,
        particle: p,
        emit_world,
        frame,
        base_sx,
        base_col,
        dist_power,
        camera_pos,
        cam_right,
    } = args;
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, frame);
    let lp0 = p.pos_local + ptcl_off;
    let p0 = (emit_world * Vec4::new(lp0.x, lp0.y, lp0.z, 1.0)).truncate();
    let beam_dir = emit_world.y_axis.truncate().normalize_or(Vec3::Y);
    let len = (em.desc.geom.length.eval(frame, 1.0).abs() * em.inst_scale_y).clamp(0.08, 8.0);
    let hw =
        (em.desc.geom.width.eval(frame, base_sx).abs() * em.inst_scale_x * 0.5).clamp(0.01, 1.5);
    let p1 = p0 + beam_dir * len;
    let side = beam_dir
        .cross((camera_pos - p0).normalize_or(Vec3::Z))
        .normalize_or(cam_right)
        * hw;
    let a = make_shape_vert(&em.desc, frame, p0 - side, base_col, -0.5, 0.5, dist_power);
    let b = make_shape_vert(&em.desc, frame, p0 + side, base_col, 0.5, 0.5, dist_power);
    let c = make_shape_vert(&em.desc, frame, p1 + side, base_col, 0.5, -0.5, dist_power);
    let d = make_shape_vert(&em.desc, frame, p1 - side, base_col, -0.5, -0.5, dist_power);
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

pub(super) fn emit_disc_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    em: &VfxQuadEmitter,
    emit_world: Mat4,
    frame: f32,
    base_col: [f32; 4],
    dist_power: f32,
) {
    let g = &em.desc.geom;
    let segs = usize::from(g.disc_parts_v.clamp(6, 32));
    if out.len() + segs * 6 > MAX_QUAD_VERTS {
        return;
    }
    let sweep = g
        .disc_angle
        .eval(frame, std::f32::consts::TAU)
        .clamp(0.1, std::f32::consts::TAU);
    let axis_scale = em.inst_scale_x.max(em.inst_scale_y).clamp(0.05, 4.0);
    let r_in = (g.disc_radius_begin.eval(frame, 0.12).abs() * axis_scale).clamp(0.02, 4.0);
    let wb = g.width_begin.eval(frame, 0.25).abs() * axis_scale;
    let r_out = (g.disc_radius_end.eval(frame, r_in + wb).abs() * axis_scale)
        .max(r_in + 0.03)
        .clamp(0.05, 6.0);
    let h_in = (g.disc_hbi.eval(frame, 0.0) + g.disc_hei.eval(frame, 0.0)) * 0.5;
    let h_out = g.disc_hbo.eval(frame, 0.0);
    let (col_in, col_out) = eval_ribbon_endpoints(&em.desc, frame, base_col);
    let center_local = eval_ptcl_pos_offset(&em.desc, frame);

    let pt = |u: f32, rad: f32, h: f32| -> Vec3 {
        let ang = (u - 0.5) * sweep;
        let (s, c) = ang.sin_cos();
        let lp = center_local + Vec3::new(c * rad, h, s * rad);
        (emit_world * Vec4::new(lp.x, lp.y, lp.z, 1.0)).truncate()
    };

    for s in 0..segs {
        let u0 = s as f32 / segs as f32;
        let u1 = (s + 1) as f32 / segs as f32;
        let i0 = make_shape_vert(
            &em.desc,
            frame,
            pt(u0, r_in, h_in),
            col_in,
            u0 - 0.5,
            0.5,
            dist_power,
        );
        let o0 = make_shape_vert(
            &em.desc,
            frame,
            pt(u0, r_out, h_out),
            col_out,
            u0 - 0.5,
            -0.5,
            dist_power,
        );
        let o1 = make_shape_vert(
            &em.desc,
            frame,
            pt(u1, r_out, h_out),
            col_out,
            u1 - 0.5,
            -0.5,
            dist_power,
        );
        let i1 = make_shape_vert(
            &em.desc,
            frame,
            pt(u1, r_in, h_in),
            col_in,
            u1 - 0.5,
            0.5,
            dist_power,
        );
        out.extend_from_slice(&[i0, o0, o1, i0, o1, i1]);
    }
}

pub(super) fn is_shape_emitter(em: &VfxQuadEmitter) -> bool {
    let tex = &em.desc.textures;
    matches!(
        em.desc.kind,
        AvfxParticleKind::Quad
            | AvfxParticleKind::Line
            | AvfxParticleKind::Laser
            | AvfxParticleKind::Polyline
            | AvfxParticleKind::Disc
    ) || (tex.tc[1].binding.enabled && em.extra.tc2.is_some())
        || (tex.tc[2].binding.enabled && em.extra.tc3.is_some())
        || (tex.tc[3].binding.enabled && em.extra.tc4.is_some())
        || (tex.td.binding.enabled && em.extra.td.is_some())
        || (tex.tp.binding.enabled && em.extra.tp.is_some())
        || tex.tc[0].binding.use_screen_copy
}
