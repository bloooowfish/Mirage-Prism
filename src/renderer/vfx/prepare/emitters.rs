use crate::assets::GameAssets;
use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind, parse_avfx};
use crate::renderer::gpu_cache::{GpuCache, load_cubemap_array_srv};
use crate::renderer::vfx::material::blend_sort_rank;
use crate::renderer::vfx::prepare::upload_avfx_model;
use crate::renderer::vfx::sim::EmitterPoolState;
use crate::renderer::vfx::{
    CachedAvfxGpu, VfxDecalDraw, VfxExtraTexSrvs, VfxModelDraw, VfxParentAnim, VfxQuadEmitter,
};
use crate::scene::VfxInstance;
use anyhow::Result;
use glam::{EulerRot, Mat4, Vec3, Vec4};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};

#[derive(Default)]
pub(super) struct SceneEmitters {
    pub(super) parent_anims: Vec<VfxParentAnim>,
    pub(super) model_draws: Vec<VfxModelDraw>,
    pub(super) quad_emitters: Vec<VfxQuadEmitter>,
    pub(super) decal_draws: Vec<VfxDecalDraw>,
}
struct AssetInputs<'a> {
    device: &'a ID3D11Device,
    assets: &'a mut GameAssets,
    gpu: &'a mut GpuCache,
    white_srv: &'a ID3D11ShaderResourceView,
}
struct InstanceInputs<'a> {
    inst_idx: usize,
    inst: &'a VfxInstance,
    eff_tint: [f32; 4],
    eff_world: Mat4,
    parent_anim_idx: Option<usize>,
    cached: &'a CachedAvfxGpu,
}
type ReflectionCache = HashMap<String, Option<ID3D11ShaderResourceView>>;
impl AssetInputs<'_> {
    fn textures(
        &mut self,
        desc: &AvfxParticleDesc,
        tr_cube_cache: &mut ReflectionCache,
    ) -> Result<Option<(ID3D11ShaderResourceView, VfxExtraTexSrvs)>> {
        let device = self.device;
        let gpu = &mut *self.gpu;
        let assets = &mut *self.assets;
        let white_srv = self.white_srv;
        fn load_opt_2d(
            device: &ID3D11Device,
            gpu: &mut GpuCache,
            assets: &mut GameAssets,
            path: Option<&str>,
        ) -> Result<Option<ID3D11ShaderResourceView>> {
            match path {
                Some(p) if !p.is_empty() => Ok(Some(gpu.get_or_load_texture(device, assets, p)?)),
                _ => Ok(None),
            }
        }
        let has_geom = matches!(
            desc.kind,
            AvfxParticleKind::Polyline
                | AvfxParticleKind::Line
                | AvfxParticleKind::Laser
                | AvfxParticleKind::Disc
                | AvfxParticleKind::DecalRing { .. }
        );
        let has_any_extra = desc.tc2.enabled
            || desc.tc3.enabled
            || desc.tc4.enabled
            || desc.tn.enabled
            || desc.tr.enabled
            || desc.tp.enabled
            || matches!(
                desc.kind,
                AvfxParticleKind::Model { is_light_model, .. }
                    if desc.fresnel.fresnel_type != 0 || is_light_model
            );
        if desc.texture_path.is_empty() && !desc.tc1.use_screen_copy && !has_any_extra && !has_geom
        {
            return Ok(None);
        }
        let tc1_srv = if desc.texture_path.is_empty() {
            white_srv.clone()
        } else {
            gpu.get_or_load_texture(device, assets, &desc.texture_path)?
        };
        let tr_srv = match desc.tr_texture_path.as_deref() {
            Some(path) if !path.is_empty() => {
                if let Some(cached_tr) = tr_cube_cache.get(path) {
                    cached_tr.clone()
                } else {
                    let loaded = load_cubemap_array_srv(device, assets, path)
                        .ok()
                        .map(|(_, cube)| cube);
                    tr_cube_cache.insert(path.to_string(), loaded.clone());
                    loaded
                }
            }
            _ => None,
        };
        let extra = VfxExtraTexSrvs {
            tc2: load_opt_2d(device, gpu, assets, desc.tc2_texture_path.as_deref())?,
            tc3: load_opt_2d(device, gpu, assets, desc.tc3_texture_path.as_deref())?,
            tc4: load_opt_2d(device, gpu, assets, desc.tc4_texture_path.as_deref())?,
            td: load_opt_2d(device, gpu, assets, desc.td_texture_path.as_deref())?,
            tn: load_opt_2d(device, gpu, assets, desc.tn_texture_path.as_deref())?,
            tr: tr_srv,
            tp: load_opt_2d(device, gpu, assets, desc.tp_texture_path.as_deref())?,
        };
        Ok(Some((tc1_srv, extra)))
    }
}
impl SceneEmitters {
    pub(super) fn prepare(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
        instances: &[VfxInstance],
        white_srv: &ID3D11ShaderResourceView,
    ) -> Result<Self> {
        let mut scene = Self::default();
        let mut io = AssetInputs {
            device,
            assets,
            gpu,
            white_srv,
        };
        let mut avfx_cache: HashMap<String, CachedAvfxGpu> = HashMap::new();
        for (inst_idx, inst) in instances.iter().enumerate() {
            if !avfx_cache.contains_key(&inst.asset_path) {
                let bytes = io.assets.try_read_bytes(&inst.asset_path);
                let parsed = bytes.as_deref().map(parse_avfx).unwrap_or_default();
                for warning in &parsed.link_warnings {
                    eprintln!("[avfx] {}: {warning}", inst.asset_path);
                }
                let mut meshes = Vec::with_capacity(parsed.models.len());
                for mdl in &parsed.models {
                    meshes.push(upload_avfx_model(device, mdl)?);
                }
                avfx_cache.insert(inst.asset_path.clone(), CachedAvfxGpu { parsed, meshes });
            }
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
            let parent_anim_idx = if !inst.anim_chain.is_empty() {
                let idx = scene.parent_anims.len();
                scene.parent_anims.push(VfxParentAnim {
                    root_world: inst.root_world,
                    root_mat,
                    anim_chain: inst.anim_chain.clone(),
                    base_vfx_active: inst.base_vfx_active,
                    anim_seed: inst.anim_seed,
                    cur_eff_world: eff_world,
                    visible: inst.visible,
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
                inst_idx,
                inst,
                eff_tint,
                eff_world,
                parent_anim_idx,
                cached,
            };
            let mut tr_cube_cache = ReflectionCache::new();
            for (ei, desc) in cached.parsed.prepared_particles().enumerate() {
                scene.append_emitter(&mut io, &info, ei, desc, &mut tr_cube_cache)?;
            }
        }
        // Draw alpha/multiply VFX first (sorted by DpOf ascending), then subtract/screen/additive glow VFX on top
        scene.model_draws.sort_by(|a, b| {
            blend_sort_rank(a.desc.blend_kind)
                .cmp(&blend_sort_rank(b.desc.blend_kind))
                .then_with(|| a.desc.depth_offset.total_cmp(&b.desc.depth_offset))
        });
        scene.quad_emitters.sort_by(|a, b| {
            blend_sort_rank(a.desc.blend_kind)
                .cmp(&blend_sort_rank(b.desc.blend_kind))
                .then_with(|| a.desc.depth_offset.total_cmp(&b.desc.depth_offset))
        });
        scene.decal_draws.sort_by(|a, b| {
            blend_sort_rank(a.desc.blend_kind)
                .cmp(&blend_sort_rank(b.desc.blend_kind))
                .then_with(|| a.desc.depth_offset.total_cmp(&b.desc.depth_offset))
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
        let InstanceInputs {
            inst_idx,
            inst,
            eff_tint,
            eff_world,
            parent_anim_idx,
            cached,
        } = *info;
        let Some((tc1_srv, extra)) = io.textures(desc, tr_cube_cache)? else {
            return Ok(());
        };
        let phase = (inst_idx as f32 * 0.73 + ei as f32 * 1.37) % std::f32::consts::TAU;
        let seed = ((inst_idx as u32).wrapping_mul(0x9E37_79B9))
            ^ ((ei as u32).wrapping_mul(0x85EB_CA6B))
            ^ 0x1B87_3593;
        let Placement {
            binder_vec,
            base_world,
            emit_mat,
            emitter_world,
            world_origin,
            axis_max_scale,
        } = Placement::new(eff_world, desc);
        if let AvfxParticleKind::Model {
            model_index,
            is_light_model,
        } = desc.kind
        {
            if let Some(Some(mesh)) = cached.meshes.get(model_index) {
                let bound_radius = (axis_max_scale * mesh.local_radius * 2.5 + 1.5).max(1.5);
                let pool = EmitterPoolState::new(desc, 1, seed);
                self.model_draws.push(VfxModelDraw {
                    base_world,
                    inst_world: emitter_world,
                    world_origin,
                    bound_radius,
                    is_light_model,
                    mesh: mesh.clone(),
                    tc1_srv,
                    extra,
                    desc: desc.clone(),
                    render_bucket: desc.render_bucket,
                    tint_rgba: eff_tint,
                    from_furniture: inst.from_furniture,
                    is_chandelier: inst.is_chandelier,
                    parent_anim_idx,
                    binder_vec,
                    static_emit_mat: emit_mat,
                    visible: inst.visible,
                    phase,
                    seed,
                    pool,
                });
            }
            return Ok(());
        }

        if matches!(
            desc.kind,
            AvfxParticleKind::Decal { .. } | AvfxParticleKind::DecalRing { .. }
        ) {
            let (gbuffer_decal, raw_scale_bits) = match desc.kind {
                AvfxParticleKind::Decal {
                    gbuffer_decal,
                    scaling_scale,
                } => (gbuffer_decal, scaling_scale),
                AvfxParticleKind::DecalRing { scaling_scale, .. } => (false, scaling_scale),
                _ => (false, 1.0f32.to_bits()),
            };
            let base_mul = if raw_scale_bits == 0 {
                1.0
            } else if raw_scale_bits < 1000 {
                raw_scale_bits as f32
            } else {
                f32::from_bits(raw_scale_bits).clamp(0.1, 16.0)
            };
            let scale_mul = desc.geom.width.eval(0.0, base_mul).abs().clamp(0.1, 16.0);
            let bound_radius = (axis_max_scale * scale_mul * 2.0 + 1.5).max(1.5);
            let pool = EmitterPoolState::new(desc, 1, seed);
            self.decal_draws.push(VfxDecalDraw {
                base_world,
                inst_world: emitter_world,
                world_origin,
                bound_radius,
                gbuffer_decal,
                scaling_scale: scale_mul,
                tc1_srv,
                extra,
                desc: desc.clone(),
                render_bucket: desc.render_bucket,
                tint_rgba: eff_tint,
                from_furniture: inst.from_furniture,
                is_chandelier: inst.is_chandelier,
                parent_anim_idx,
                binder_vec,
                static_emit_mat: emit_mat,
                visible: inst.visible,
                phase,
                seed,
                pool,
            });

            return Ok(());
        }

        let inst_scale_x = emitter_world.x_axis.truncate().length().clamp(0.05, 4.0);
        let inst_scale_y = emitter_world.y_axis.truncate().length().clamp(0.05, 4.0);
        let world_pos = (emitter_world
            * Vec4::new(desc.offset[0], desc.offset[1], desc.offset[2], 1.0))
        .truncate();
        let spawn_count = desc.count.max(desc.emit_count).clamp(1, 8);
        let area_pad = desc
            .simple
            .as_ref()
            .map_or(0.0, |s| s.area[0].max(s.area[1]).max(s.area[2]) + 1.0);
        let ptcl_scale = desc.scale[0].max(desc.scale[1]).clamp(0.1, 8.0);
        let bound_radius =
            (inst_scale_x.max(inst_scale_y) * ptcl_scale.max(2.0) * 1.5 + 1.5 + area_pad)
                .max(ptcl_scale * 0.75)
                .max(1.5);
        let pool = EmitterPoolState::new(desc, spawn_count, seed);
        self.quad_emitters.push(VfxQuadEmitter {
            base_world,
            inst_world: emitter_world,
            world_pos,
            bound_radius,
            inst_scale_x,
            inst_scale_y,
            tc1_srv,
            extra,
            desc: desc.clone(),
            render_bucket: desc.render_bucket,
            tint_rgba: eff_tint,
            count: spawn_count,
            from_furniture: inst.from_furniture,
            is_chandelier: inst.is_chandelier,
            parent_anim_idx,
            binder_vec,
            static_emit_mat: emit_mat,
            visible: inst.visible,
            phase,
            seed,
            pool,
        });

        Ok(())
    }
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
        let binder_vec = Vec3::from(desc.binder_offset);
        let base_world = eff_world * Mat4::from_translation(binder_vec) * desc.emit_parent;
        let emit_mat = Mat4::from_translation(Vec3::from(desc.emit_offset))
            * Mat4::from_euler(
                EulerRot::YXZ,
                desc.emit_rot[1],
                desc.emit_rot[0],
                desc.emit_rot[2],
            )
            * Mat4::from_scale(Vec3::from(desc.emit_scale));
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
