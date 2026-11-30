use super::{DecalPass, DecalView};
use crate::renderer::vfx::{
    NativeDecalCmd, VfxDecalDraw,
    decal_budget::{DecalCandidate, DecalEvaluationStats},
    decal_particle::projection,
    eval::{emitter_tint_rgba, eval_dist_power, eval_emitter_world, particle_frame},
    sim::SimulatedParticle,
};
use glam::Mat4;

enum Evaluation {
    Visible(DecalCandidate),
    Excluded,
    InvalidTransform,
}

pub(in crate::renderer::vfx) fn visit_decal_candidates(
    draws: &[VfxDecalDraw],
    view: DecalView<'_>,
    pass: DecalPass,
    mut visit: impl FnMut(DecalCandidate),
) -> DecalEvaluationStats {
    let mut stats = DecalEvaluationStats::default();
    for (index, draw) in draws.iter().enumerate() {
        if draw.gbuffer_decal != matches!(pass, DecalPass::GBuffer)
            || matches!(pass,DecalPass::Hdr(Some(bucket)) if bucket!=draw.render_bucket)
        {
            continue;
        }
        let count = if draw.pool.is_persistent {
            1
        } else {
            draw.pool.particles.len()
        };
        if count == 0 {
            continue;
        }
        if !draw.visible
            || (draw.from_furniture && !view.show_furniture)
            || (draw.is_chandelier && view.level_scale <= 0.001)
        {
            stats.excluded += count;
            continue;
        }
        let emitter_world = eval_emitter_world(draw.base_world, &draw.desc, &draw.pool);
        let mut sample = |particle: Option<&SimulatedParticle>| match evaluate(
            draw,
            index,
            emitter_world,
            particle,
            &view,
        ) {
            Evaluation::Visible(candidate) => visit(candidate),
            Evaluation::Excluded => stats.excluded += 1,
            Evaluation::InvalidTransform => {
                stats.excluded += 1;
                stats.invalid_transform += 1;
            }
        };
        if draw.pool.is_persistent {
            sample(None)
        } else {
            for particle in &draw.pool.particles {
                sample(Some(particle));
            }
        }
    }
    stats
}

fn evaluate(
    draw: &VfxDecalDraw,
    index: usize,
    emitter_world: Mat4,
    particle: Option<&SimulatedParticle>,
    view: &DecalView<'_>,
) -> Evaluation {
    let (frame, fade) = particle_frame(&draw.desc, particle, view.elapsed_sec, draw.phase);
    let Some(projector) = projection(draw, emitter_world, particle, frame) else {
        return Evaluation::InvalidTransform;
    };
    if !projector.within_distance(view.camera_pos, 68.)
        || !view.frustum.intersects_aabb(projector.min, projector.max)
    {
        return Evaluation::Excluded;
    }
    if draw.parent_anim_idx.is_none()
        && view
            .hiz
            .is_some_and(|h| h.is_aabb_occluded(projector.min, projector.max, view.camera_pos))
    {
        return Evaluation::Excluded;
    }
    let mut color_sqrt = emitter_tint_rgba(
        &draw.desc,
        &draw.pool,
        draw.tint_rgba,
        particle,
        frame,
        fade,
    );
    if draw.is_chandelier {
        color_sqrt[3] *= view.level_scale
    }
    if color_sqrt[3] <= 0.005 || !color_sqrt.iter().all(|c| c.is_finite()) {
        return Evaluation::Excluded;
    }
    Evaluation::Visible(DecalCandidate {
        cmd: NativeDecalCmd {
            dd_idx: index,
            frame,
            world_mat: projector.world,
            color_sqrt,
            dist_power: eval_dist_power(&draw.desc, draw.extra.td.is_some(), frame),
        },
        distance_sq: projector.center.distance_squared(view.camera_pos),
        persistent: draw.pool.is_persistent,
        owner: draw.owner,
        spawn_order: particle.map_or(0, |p| p.spawn_order),
    })
}
