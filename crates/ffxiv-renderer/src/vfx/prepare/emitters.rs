use super::prefetch::{
    AssetInputs, ReflectionCache, particle_needs_textures, prefetch_avfx_assets,
};
use crate::assets::GameAssets;
use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::vfx::material::blend_sort_rank;
use crate::renderer::vfx::sim::EmitterPoolState;
use crate::renderer::vfx::{
    CachedAvfxGpu, VfxDecalDraw, VfxExtraTexSrvs, VfxModelDraw, VfxParentAnim, VfxQuadEmitter,
};
use crate::scene::VfxInstance;
use anyhow::Result;
use glam::{EulerRot, Mat4, Vec3, Vec4};
use std::collections::BTreeSet;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};

#[derive(Default)]
pub(in crate::vfx) struct SceneEmitters {
    pub(in crate::vfx) parent_anims: Vec<VfxParentAnim>,
    pub(in crate::vfx) model_draws: Vec<VfxModelDraw>,
    pub(in crate::vfx) quad_emitters: Vec<VfxQuadEmitter>,
    pub(in crate::vfx) decal_draws: Vec<VfxDecalDraw>,
}
struct InstanceInputs<'a> {
    inst_idx: usize,
    inst: &'a VfxInstance,
    eff_tint: [f32; 4],
    eff_world: Mat4,
    parent_anim_idx: Option<usize>,
    cached: &'a CachedAvfxGpu,
}

impl SceneEmitters {
    pub(super) fn prepare(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
        instances: &[VfxInstance],
        white_srv: &ID3D11ShaderResourceView,
    ) -> Result<Self> {
        Self::prepare_with_seed_offset(device, assets, gpu, instances, white_srv, 0)
    }

    pub(in crate::vfx) fn prepare_with_seed_offset(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
        instances: &[VfxInstance],
        white_srv: &ID3D11ShaderResourceView,
        seed_offset: usize,
    ) -> Result<Self> {
        let avfx_cache = prefetch_avfx_assets(device, assets, instances)?;

        // Prefetch all unique 2D VFX textures in parallel before instantiating emitters
        let mut vfx_texs: BTreeSet<String> = BTreeSet::new();
        for cached in avfx_cache.values() {
            for desc in cached.parsed.prepared_particles() {
                if !particle_needs_textures(desc) {
                    continue;
                }
                for path in desc.textures.all_2d_paths() {
                    vfx_texs.insert(path.to_string());
                }
            }
        }
        let vfx_tex_list: Vec<String> = vfx_texs.into_iter().collect();
        gpu.prefetch_textures(device, assets, &vfx_tex_list)?;

        let mut scene = Self::default();
        let mut io = AssetInputs {
            device,
            assets,
            gpu,
            white_srv,
        };
        let mut tr_cube_cache = ReflectionCache::new();
        for (inst_idx, inst) in instances.iter().enumerate() {
            let cached = &avfx_cache[&inst.asset_path];
            let p = &cached.parsed;
            let root_mat = Mat4::from_translation(Vec3::from(p.revised_pos))
                * Mat4::from_euler(
                    EulerRot::YXZ,
                    p.revised_rot[1],
                    p.revised_rot[0],
                    p.revised_rot[2],
                )
                * Mat4::from_scale(Vec3::from(p.revised_scale));
            let eff_world = inst.world * root_mat;
            let start_draws = (
                scene.model_draws.len(),
                scene.quad_emitters.len(),
                scene.decal_draws.len(),
            );
            let parent_anim_idx = if !inst.anim_chain.is_empty() {
                let idx = scene.parent_anims.len();
                scene.parent_anims.push(VfxParentAnim {
                    owner: inst.owner,
                    root_world: inst.root_world,
                    local_root_in_owner: inst.root_world,
                    root_mat,
                    anim_chain: inst.anim_chain.clone(),
                    base_vfx_active: inst.base_vfx_active,
                    anim_seed: inst.anim_seed,
                    cur_eff_world: eff_world,
                    editor_hidden: inst.editor_hidden,
                    alive: true,
                    visible: inst.visible && !inst.editor_hidden,
                });
                Some(idx)
            } else {
                None
            };
            let eff_tint = [
                inst.tint[0] * p.revised_color[0],
                inst.tint[1] * p.revised_color[1],
                inst.tint[2] * p.revised_color[2],
                inst.tint[3],
            ];

            let info = InstanceInputs {
                inst_idx: seed_offset.saturating_add(inst_idx),
                inst,
                eff_tint,
                eff_world,
                parent_anim_idx,
                cached,
            };
            for (ei, desc) in cached
                .parsed
                .particles_for_trigger(inst.vfx_trigger)
                .into_iter()
                .enumerate()
            {
                scene.append_emitter(&mut io, &info, ei, desc, &mut tr_cube_cache)?;
            }
            // Only retained emitter records need a parent; an empty particle pool can still spawn later.
            if parent_anim_idx.is_some()
                && start_draws
                    == (
                        scene.model_draws.len(),
                        scene.quad_emitters.len(),
                        scene.decal_draws.len(),
                    )
            {
                scene.parent_anims.pop();
            }
        }
        // Draw alpha/multiply VFX first (sorted by DpOf ascending), then subtract/screen/additive glow VFX on top
        scene.model_draws.sort_by(|a, b| {
            blend_sort_rank(a.desc.render.blend_kind)
                .cmp(&blend_sort_rank(b.desc.render.blend_kind))
                .then_with(|| {
                    a.desc
                        .render
                        .depth_offset
                        .total_cmp(&b.desc.render.depth_offset)
                })
        });
        scene.quad_emitters.sort_by(|a, b| {
            blend_sort_rank(a.desc.render.blend_kind)
                .cmp(&blend_sort_rank(b.desc.render.blend_kind))
                .then_with(|| {
                    a.desc
                        .render
                        .depth_offset
                        .total_cmp(&b.desc.render.depth_offset)
                })
        });
        scene.decal_draws.sort_by(|a, b| {
            blend_sort_rank(a.desc.render.blend_kind)
                .cmp(&blend_sort_rank(b.desc.render.blend_kind))
                .then_with(|| {
                    a.desc
                        .render
                        .depth_offset
                        .total_cmp(&b.desc.render.depth_offset)
                })
        });
        Ok(scene)
    }
    fn append_emitter(
        &mut self,
        io: &mut AssetInputs,
        info: &InstanceInputs,
        ei: usize,
        desc: &AvfxParticleDesc,
        tr_cube_cache: &mut ReflectionCache,
    ) -> Result<()> {
        let Some((tc1_srv, extra)) = io.textures(desc, tr_cube_cache)? else {
            return Ok(());
        };
        let phase = (info.inst_idx as f32 * 0.73 + ei as f32 * 1.37) % std::f32::consts::TAU;
        let seed = ((info.inst_idx as u32).wrapping_mul(0x9E37_79B9))
            ^ ((ei as u32).wrapping_mul(0x85EB_CA6B))
            ^ 0x1B87_3593;
        let placement = Placement::new(info.eff_world, desc);
        let ctx = EmitterBuildCtx {
            info,
            desc,
            placement: &placement,
            tc1_srv,
            extra,
            phase,
            seed,
        };
        if let AvfxParticleKind::Model {
            model_index,
            is_light_model,
        } = desc.kind
        {
            self.push_model_emitter(ctx, model_index, is_light_model);
            return Ok(());
        }
        if let Some((gbuffer_decal, scale_mul)) = decal_scale(desc) {
            self.push_decal_emitter(ctx, gbuffer_decal, scale_mul);
            return Ok(());
        }
        self.push_quad_emitter(ctx);
        Ok(())
    }

    fn push_model_emitter(
        &mut self,
        ctx: EmitterBuildCtx<'_>,
        model_index: usize,
        is_light_model: bool,
    ) {
        let InstanceInputs {
            inst,
            eff_tint,
            eff_world,
            parent_anim_idx,
            cached,
            ..
        } = *ctx.info;
        let Some(Some(mesh)) = cached.meshes.get(model_index) else {
            return;
        };
        let p = ctx.placement;
        let bound_radius = (p.axis_max_scale * mesh.local_radius * 2.5 + 1.5).max(1.5);
        let pool = EmitterPoolState::new_prewarmed(ctx.desc, 1, ctx.seed);
        let morph_targets = collect_morph_targets(cached, ctx.desc, model_index, is_light_model);
        self.model_draws.push(VfxModelDraw {
            owner: inst.owner,
            local_in_owner: eff_world,
            base_world: p.base_world,
            inst_world: p.emitter_world,
            world_origin: p.world_origin,
            bound_radius,
            is_light_model,
            mesh: mesh.clone(),
            morph_targets,
            tc1_srv: ctx.tc1_srv,
            extra: ctx.extra,
            desc: ctx.desc.clone(),
            render_bucket: ctx.desc.render.render_bucket,
            tint_rgba: eff_tint,
            from_furniture: inst.from_furniture,
            is_chandelier: inst.is_chandelier,
            parent_anim_idx,
            binder_vec: p.binder_vec,
            static_emit_mat: p.emit_mat,
            base_visible: inst.visible
                || (inst.editor_hidden && inst.base_visible && inst.base_vfx_active),
            editor_hidden: inst.editor_hidden,
            visible: inst.visible && !inst.editor_hidden,
            phase: ctx.phase,
            seed: ctx.seed,
            pool,
            cached_variants: [None; 3],
        });
    }

    fn push_decal_emitter(
        &mut self,
        ctx: EmitterBuildCtx<'_>,
        gbuffer_decal: bool,
        scale_mul: f32,
    ) {
        let InstanceInputs {
            inst,
            eff_tint,
            eff_world,
            parent_anim_idx,
            ..
        } = *ctx.info;
        let p = ctx.placement;
        let area = ctx
            .desc
            .simple
            .as_ref()
            .map_or(Vec3::ZERO, |simple| Vec3::from(simple.area).abs());
        let spawn_extent = p.emitter_world.x_axis.truncate().abs() * area.x
            + p.emitter_world.y_axis.truncate().abs() * area.y
            + p.emitter_world.z_axis.truncate().abs() * area.z;
        let bound_radius =
            (p.axis_max_scale * scale_mul * 2.0 + 1.5 + spawn_extent.length()).max(1.5);
        let pool = EmitterPoolState::new_prewarmed(ctx.desc, 1, ctx.seed);
        self.decal_draws.push(VfxDecalDraw {
            owner: inst.owner,
            local_in_owner: eff_world,
            base_world: p.base_world,
            inst_world: p.emitter_world,
            world_origin: p.world_origin,
            bound_radius,
            gbuffer_decal,
            scaling_scale: scale_mul,
            tc1_srv: ctx.tc1_srv,
            extra: ctx.extra,
            desc: ctx.desc.clone(),
            render_bucket: ctx.desc.render.render_bucket,
            tint_rgba: eff_tint,
            from_furniture: inst.from_furniture,
            is_chandelier: inst.is_chandelier,
            parent_anim_idx,
            binder_vec: p.binder_vec,
            static_emit_mat: p.emit_mat,
            base_visible: inst.visible
                || (inst.editor_hidden && inst.base_visible && inst.base_vfx_active),
            editor_hidden: inst.editor_hidden,
            visible: inst.visible && !inst.editor_hidden,
            phase: ctx.phase,
            seed: ctx.seed,
            pool,
            cached_variant: None,
        });
    }

    fn push_quad_emitter(&mut self, ctx: EmitterBuildCtx<'_>) {
        let InstanceInputs {
            inst,
            eff_tint,
            eff_world,
            parent_anim_idx,
            ..
        } = *ctx.info;
        let p = ctx.placement;
        let inst_scale_x = p.emitter_world.x_axis.truncate().length().clamp(0.05, 4.0);
        let inst_scale_y = p.emitter_world.y_axis.truncate().length().clamp(0.05, 4.0);
        let world_pos = (p.emitter_world
            * Vec4::new(
                ctx.desc.render.offset[0],
                ctx.desc.render.offset[1],
                ctx.desc.render.offset[2],
                1.0,
            ))
        .truncate();
        let spawn_count = ctx
            .desc
            .render
            .count
            .max(ctx.desc.resolved.emit_count)
            .clamp(1, 8);
        let bound_radius = quad_bound_radius(ctx.desc, inst_scale_x, inst_scale_y);
        let pool = EmitterPoolState::new_prewarmed(ctx.desc, spawn_count, ctx.seed);
        self.quad_emitters.push(VfxQuadEmitter {
            owner: inst.owner,
            local_in_owner: eff_world,
            base_world: p.base_world,
            inst_world: p.emitter_world,
            world_pos,
            bound_radius,
            inst_scale_x,
            inst_scale_y,
            tc1_srv: ctx.tc1_srv,
            extra: ctx.extra,
            desc: ctx.desc.clone(),
            render_bucket: ctx.desc.render.render_bucket,
            tint_rgba: eff_tint,
            count: spawn_count,
            from_furniture: inst.from_furniture,
            is_chandelier: inst.is_chandelier,
            parent_anim_idx,
            binder_vec: p.binder_vec,
            static_emit_mat: p.emit_mat,
            base_visible: inst.visible
                || (inst.editor_hidden && inst.base_visible && inst.base_vfx_active),
            editor_hidden: inst.editor_hidden,
            visible: inst.visible && !inst.editor_hidden,
            phase: ctx.phase,
            seed: ctx.seed,
            pool,
            cached_powder_variant: None,
            cached_shape_variant: None,
        });
    }
}

struct EmitterBuildCtx<'a> {
    info: &'a InstanceInputs<'a>,
    desc: &'a AvfxParticleDesc,
    placement: &'a Placement,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    phase: f32,
    seed: u32,
}

struct Placement {
    binder_vec: Vec3,
    base_world: Mat4,
    emit_mat: Mat4,
    emitter_world: Mat4,
    world_origin: Vec3,
    axis_max_scale: f32,
}
impl Placement {
    fn new(eff_world: Mat4, desc: &AvfxParticleDesc) -> Self {
        let r = &desc.resolved;
        let binder_vec = Vec3::from(r.binder_offset);
        let base_world = eff_world * Mat4::from_translation(binder_vec) * r.emit_parent;
        let emit_mat = Mat4::from_translation(Vec3::from(r.emit_offset))
            * Mat4::from_euler(EulerRot::YXZ, r.emit_rot[1], r.emit_rot[0], r.emit_rot[2])
            * Mat4::from_scale(Vec3::from(r.emit_scale));
        let emitter_world = base_world * emit_mat;
        let world_origin = (emitter_world * Vec4::W).truncate();
        let axis_max_scale = emitter_world
            .x_axis
            .truncate()
            .length()
            .max(emitter_world.y_axis.truncate().length())
            .max(emitter_world.z_axis.truncate().length())
            .clamp(0.1, 8.0);

        Self {
            binder_vec,
            base_world,
            emit_mat,
            emitter_world,
            world_origin,
            axis_max_scale,
        }
    }
}

fn collect_morph_targets(
    cached: &CachedAvfxGpu,
    desc: &AvfxParticleDesc,
    model_index: usize,
    is_light_model: bool,
) -> Vec<Vec<u8>> {
    if is_light_model
        || desc.curves.morph_model_indices.len() < 2
        || desc.curves.morph_curve.keys.is_empty()
    {
        return Vec::new();
    }
    let expected_len = cached
        .parsed
        .models
        .get(model_index)
        .map_or(0, |m| m.raw_vdrw.len());
    if expected_len < 36 {
        return Vec::new();
    }
    let targets: Vec<Vec<u8>> = desc
        .curves
        .morph_model_indices
        .iter()
        .filter_map(|&mi| cached.parsed.models.get(mi))
        .filter(|m| m.raw_vdrw.len() == expected_len)
        .map(|m| m.raw_vdrw.clone())
        .collect();
    if targets.len() >= 2 {
        targets
    } else {
        Vec::new()
    }
}

fn decal_scale(desc: &AvfxParticleDesc) -> Option<(bool, f32)> {
    let (gbuffer_decal, raw_scale_bits) = match desc.kind {
        AvfxParticleKind::Decal {
            gbuffer_decal,
            scaling_scale,
        } => (gbuffer_decal, scaling_scale),
        AvfxParticleKind::DecalRing { scaling_scale, .. } => (false, scaling_scale),
        _ => return None,
    };
    let base_mul = if raw_scale_bits == 0 {
        1.0
    } else if raw_scale_bits < 1000 {
        raw_scale_bits as f32
    } else {
        f32::from_bits(raw_scale_bits).clamp(0.1, 16.0)
    };
    let scale_mul = desc.geom.width.eval(0.0, base_mul).abs().clamp(0.1, 16.0);
    Some((gbuffer_decal, scale_mul))
}

pub(crate) fn quad_bound_radius(
    desc: &AvfxParticleDesc,
    inst_scale_x: f32,
    inst_scale_y: f32,
) -> f32 {
    let area_pad = desc
        .simple
        .as_ref()
        .map_or(0.0, |s| s.area[0].max(s.area[1]).max(s.area[2]) + 1.0);
    let ptcl_scale = desc.render.scale[0]
        .max(desc.render.scale[1])
        .clamp(0.1, 8.0);
    let simple_positions = desc
        .simple
        .as_ref()
        .map_or(&[][..], |s| s.inject_positions.as_slice());
    let emit_model_extent = desc
        .resolved
        .emit
        .model_positions
        .iter()
        .chain(simple_positions.iter())
        .map(|p| Vec3::from_array(*p).length_squared())
        .fold(0.0f32, f32::max)
        .sqrt()
        * inst_scale_x.max(inst_scale_y);
    (inst_scale_x.max(inst_scale_y) * ptcl_scale.max(2.0) * 1.5
        + 1.5
        + area_pad
        + emit_model_extent)
        .max(ptcl_scale * 0.75)
        .max(1.5)
}

#[cfg(test)]
mod tests {
    use super::quad_bound_radius;
    use crate::assets::avfx::{AvfxParticleDesc, AvfxSimpleParticle};

    #[test]
    fn quad_bound_radius_includes_simple_inject_positions() {
        let base_desc = AvfxParticleDesc {
            simple: Some(AvfxSimpleParticle::default()),
            ..Default::default()
        };
        let mut model_desc = base_desc.clone();
        model_desc.simple.as_mut().unwrap().inject_positions = vec![[0.0, 6.0, 0.0]];
        let r_base = quad_bound_radius(&base_desc, 1.0, 1.0);
        let r_model = quad_bound_radius(&model_desc, 1.0, 1.0);
        assert!(
            (r_model - (r_base + 6.0)).abs() < 1e-4,
            "expected simple inject_positions extent (+6.0): base={r_base}, model={r_model}"
        );
    }
}
