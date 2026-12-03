use crate::assets::avfx::AvfxParticleKind;
use crate::renderer::vfx::eval::{
    compute_particle_tint_rgba, compute_tint_rgba, eval_dist_power, eval_emitter_world,
    eval_life_frame,
};
use crate::renderer::vfx::motion::{QuadCameraBasis, eval_quad_motion, eval_sim_particle_quad};
use crate::renderer::vfx::native_apricot::{ApricotPowderVertex, ApricotShapeVertex};
use crate::renderer::vfx::shader::MAX_QUAD_VERTS;
use crate::renderer::vfx::shapes::{
    PowderQuad, ShapeQuadArgs, ShapeStrokeArgs, emit_disc_shape_verts, emit_laser_shape_verts,
    emit_line_shape_verts, emit_polyline_shape_verts, is_shape_emitter, push_powder_quad,
    push_shape_quad,
};
use crate::renderer::vfx::sim::SimulatedParticle;
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::renderer::vfx::{
    NativeQuadRange, VfxCullCtx, VfxCullItem, VfxQuadEmitter, VfxRenderer, is_vfx_visible,
};
use glam::Mat4;

#[derive(Clone, Copy)]
struct QuadSample<'a> {
    pub(super) em: &'a VfxQuadEmitter,
    pub(super) em_idx: usize,
    pub(super) frame: f32,
    pub(super) color_sqrt: [f32; 4],
    pub(super) dist_power: f32,
    pub(super) emit_world: Mat4,
    pub(super) base_sx: f32,
    pub(super) base_sy: f32,
}
impl VfxRenderer {
    pub(super) fn plan_quads(&mut self, pass: &VfxFrame) {
        let VfxFrame {
            level_scale,
            elapsed_sec,
            ..
        } = *pass;
        let cull_ctx = VfxCullCtx::from_frame(pass);
        for (em_idx, em) in self.quad_emitters.iter().enumerate() {
            if !em.visible {
                continue;
            }
            if !is_vfx_visible(
                VfxCullItem {
                    origin: em.world_pos,
                    bound_radius: em.bound_radius,
                    from_furniture: em.from_furniture,
                    is_chandelier: em.is_chandelier,
                    render_bucket: em.render_bucket,
                    has_parent_anim: em.parent_anim_idx.is_some(),
                },
                &cull_ctx,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&em.desc, elapsed_sec, em.phase);
            let mut tint_rgba = compute_tint_rgba(
                &em.desc,
                em.pool.parent_tint(&em.desc, em.tint_rgba, None),
                frame,
                life_fade,
                em.pool.color_sample(None),
            );
            if em.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            let is_shape = is_shape_emitter(em);
            if (em.pool.is_persistent || (is_shape && em.desc.simple.is_none()))
                && tint_rgba[3] <= 0.005
            {
                continue;
            }
            let color_sqrt = tint_rgba;
            let dist_power = eval_dist_power(&em.desc, em.extra.td.is_some(), frame);
            let emit_world = eval_emitter_world(em.base_world, &em.desc, &em.pool);
            let base_sx = (em.desc.curves.scl[0]
                .eval(frame, em.desc.render.scale[0])
                .abs()
                * em.inst_scale_x)
                .clamp(0.04, 10.0);
            let base_sy = (em.desc.curves.scl[1]
                .eval(frame, em.desc.render.scale[1])
                .abs()
                * em.inst_scale_y)
                .clamp(0.04, 10.0);

            let sample = QuadSample {
                em,
                em_idx,
                frame,
                color_sqrt,
                dist_power,
                emit_world,
                base_sx,
                base_sy,
            };
            if is_shape {
                append_shape(
                    pass,
                    &sample,
                    &mut self.scratch.shape_verts_scratch,
                    &mut self.scratch.shape_ranges_scratch,
                );
            } else {
                append_powder(
                    pass,
                    &sample,
                    &mut self.scratch.powder_verts_scratch,
                    &mut self.scratch.powder_ranges_scratch,
                );
            }
        }
    }
}
fn append_shape(
    pass: &VfxFrame,
    sample: &QuadSample,
    verts: &mut Vec<ApricotShapeVertex>,
    ranges: &mut Vec<NativeQuadRange>,
) {
    let VfxFrame {
        camera_pos,
        cam_right,
        ..
    } = *pass;
    let QuadSample {
        em,
        em_idx,
        frame,
        color_sqrt,
        dist_power,
        emit_world,
        base_sx,
        ..
    } = *sample;
    let start_vert = verts.len() as u32;
    let particles: &[SimulatedParticle] = &em.pool.particles;
    let make_stroke = |particle| ShapeStrokeArgs {
        em,
        particle,
        emit_world,
        frame,
        base_sx,
        base_col: color_sqrt,
        dist_power,
        camera_pos,
        cam_right,
    };
    match em.desc.kind {
        AvfxParticleKind::Polyline => {
            for p in particles {
                emit_polyline_shape_verts(verts, &make_stroke(p));
            }
        }
        AvfxParticleKind::Line => {
            for p in particles {
                emit_line_shape_verts(verts, &make_stroke(p));
            }
        }
        AvfxParticleKind::Laser => {
            for p in particles {
                emit_laser_shape_verts(verts, &make_stroke(p));
            }
        }
        AvfxParticleKind::Disc => {
            emit_disc_shape_verts(verts, em, emit_world, frame, color_sqrt, dist_power);
        }
        _ => {
            append_shape_billboards(pass, sample, verts);
        }
    }
    let vert_count = verts.len() as u32 - start_vert;
    if vert_count > 0 {
        ranges.push(NativeQuadRange {
            em_idx,
            start_vert,
            vert_count,
            frame,
            dist_power,
        });
    }
}
fn append_shape_billboards(
    pass: &VfxFrame,
    sample: &QuadSample,
    verts: &mut Vec<ApricotShapeVertex>,
) {
    let VfxFrame {
        level_scale,
        elapsed_sec,
        camera_pos,
        cam_up,
        cam_true_up,
        cam_right,
        ..
    } = *pass;
    let QuadSample {
        em,
        frame,
        color_sqrt,
        dist_power,
        emit_world,
        base_sx,
        base_sy,
        ..
    } = *sample;
    let count = if em.pool.is_persistent {
        usize::from(em.count)
    } else {
        em.pool.particles.len()
    };
    let verts_per_inst = if em.desc.kind == AvfxParticleKind::Windmill {
        24
    } else {
        6
    };
    if verts.len() + count * verts_per_inst > MAX_QUAD_VERTS {
        return;
    }
    let cam = QuadCameraBasis {
        camera_pos,
        cam_right,
        cam_up,
        cam_true_up,
    };
    if em.pool.is_persistent {
        for sub_i in 0..em.count {
            let (center, right, up, _spin_z, flicker, sx, sy) =
                eval_quad_motion(em, sub_i, frame, elapsed_sec, base_sx, base_sy, &cam);
            push_shape_quad(
                verts,
                &ShapeQuadArgs {
                    desc: &em.desc,
                    frame,
                    center,
                    right,
                    up,
                    sx,
                    sy,
                    col_sqrt: [
                        color_sqrt[0] * flicker,
                        color_sqrt[1] * flicker,
                        color_sqrt[2] * flicker,
                        color_sqrt[3] * flicker,
                    ],
                    dist_power,
                },
            );
        }
    } else {
        for p in &em.pool.particles {
            let (p_frame, p_fade, center, right, up, _spin_z, sx, sy) =
                eval_sim_particle_quad(em, p, emit_world, &cam);
            let mut p_col = compute_particle_tint_rgba(
                &em.desc,
                em.pool.parent_tint(&em.desc, em.tint_rgba, Some(p)),
                p_frame,
                p_fade,
                em.pool.color_sample(Some(p)),
            );
            if em.is_chandelier {
                p_col[3] *= level_scale;
            }
            if p_col[3] <= 0.005 {
                continue;
            }
            push_shape_quad(
                verts,
                &ShapeQuadArgs {
                    desc: &em.desc,
                    frame: p_frame,
                    center,
                    right,
                    up,
                    sx,
                    sy,
                    col_sqrt: p_col,
                    dist_power,
                },
            );
        }
    }
}
fn append_powder(
    pass: &VfxFrame,
    sample: &QuadSample,
    verts: &mut Vec<ApricotPowderVertex>,
    ranges: &mut Vec<NativeQuadRange>,
) {
    let VfxFrame {
        level_scale,
        elapsed_sec,
        camera_pos,
        cam_up,
        cam_true_up,
        cam_right,
        ..
    } = *pass;
    let QuadSample {
        em,
        em_idx,
        frame,
        color_sqrt,
        dist_power,
        emit_world,
        base_sx,
        base_sy,
        ..
    } = *sample;
    let count = if em.pool.is_persistent {
        usize::from(em.count)
    } else {
        em.pool.particles.len()
    };
    let verts_per_inst = if em.desc.kind == AvfxParticleKind::Windmill {
        24
    } else {
        6
    };
    if verts.len() + count * verts_per_inst > MAX_QUAD_VERTS {
        return;
    }
    let start_vert = verts.len() as u32;
    if em.pool.is_persistent {
        let cam = QuadCameraBasis {
            camera_pos,
            cam_right,
            cam_up,
            cam_true_up,
        };
        for sub_i in 0..em.count {
            let (center, _right, _up, spin_z, flicker, sx, sy) =
                eval_quad_motion(em, sub_i, frame, elapsed_sec, base_sx, base_sy, &cam);
            push_powder_quad(
                verts,
                &em.desc,
                frame,
                PowderQuad {
                    center,
                    spin_z,
                    size: [sx, sy],
                    col_sqrt: [
                        color_sqrt[0] * flicker,
                        color_sqrt[1] * flicker,
                        color_sqrt[2] * flicker,
                        color_sqrt[3] * flicker,
                    ],
                    flip_u: false,
                },
            );
        }
    } else {
        let cam = QuadCameraBasis {
            camera_pos,
            cam_right,
            cam_up,
            cam_true_up,
        };
        let random_uv_flip = em.desc.simple.as_ref().is_some_and(|s| s.random_uv_flip);
        for p in &em.pool.particles {
            let (p_frame, p_fade, center, _r, _u, spin_z, sx, sy) =
                eval_sim_particle_quad(em, p, emit_world, &cam);
            let mut p_col = compute_particle_tint_rgba(
                &em.desc,
                em.pool.parent_tint(&em.desc, em.tint_rgba, Some(p)),
                p_frame,
                p_fade,
                em.pool.color_sample(Some(p)),
            );
            if em.is_chandelier {
                p_col[3] *= level_scale;
            }
            if p_col[3] <= 0.005 {
                continue;
            }
            push_powder_quad(
                verts,
                &em.desc,
                p_frame,
                PowderQuad {
                    center,
                    spin_z,
                    size: [sx, sy],
                    col_sqrt: p_col,
                    flip_u: random_uv_flip && (p.seed & 1) != 0,
                },
            );
        }
    }
    let vert_count = verts.len() as u32 - start_vert;
    if vert_count > 0 {
        ranges.push(NativeQuadRange {
            em_idx,
            start_vert,
            vert_count,
            frame,
            dist_power,
        });
    }
}
