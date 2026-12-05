mod blend;
mod decal_particle;
mod eval;
pub mod frame;
mod live;
mod material;
pub(crate) mod motion;
pub mod native_apricot;
mod prepare;
mod shader;
mod shapes;
#[cfg(test)]
pub(crate) use shapes::DescUv;
pub mod sim;
mod submit_legacy;
mod submit_native;

pub use frame::{VfxDecalFrame, VfxRenderFrame};
pub(crate) use live::{PreparedVfxInstances, VfxLiveIo};

#[cfg(test)]
pub(crate) use eval::{blend_vdrw_vertices, compute_particle_tint_rgba, eval_morph_segment};
#[cfg(test)]
pub(crate) use material::eval_fresnel_params;
#[cfg(test)]
pub(crate) use shapes::windmill_quadrants;

use crate::assets::avfx::{ApricotRenderBucket, AvfxParticleDesc, ParsedAvfx};
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::eval::NativeModelDraw;
use crate::renderer::vfx::material::UvSetEval;
use crate::renderer::vfx::motion::to_int4_scaled;
use crate::renderer::vfx::native_apricot::{
    ApricotPowderVertex, ApricotShapeVertex, NativeApricotShaders,
};
use crate::renderer::vfx::shader::{VfxDrawData, VfxVertex};
use crate::renderer::vfx::sim::{EmitterPoolState, VfxClock};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::scene::{AnimChainStep, AnimEvalContext, OwnerTag, eval_anim_chain};
use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DepthStencilState, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};

#[derive(Clone)]
struct VfxGpuMesh {
    vb: ID3D11Buffer,
    native_vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    index_count: u32,
    local_radius: f32,
}

#[derive(Clone, Default)]
pub(crate) struct VfxExtraTexSrvs {
    tc2: Option<ID3D11ShaderResourceView>,
    tc3: Option<ID3D11ShaderResourceView>,
    tc4: Option<ID3D11ShaderResourceView>,
    td: Option<ID3D11ShaderResourceView>,
    tn: Option<ID3D11ShaderResourceView>,
    tr: Option<ID3D11ShaderResourceView>,
    tp: Option<ID3D11ShaderResourceView>,
}

pub(crate) struct VfxParentAnim {
    owner: OwnerTag,
    root_world: Mat4,
    local_root_in_owner: Mat4,
    root_mat: Mat4,
    anim_chain: Vec<AnimChainStep>,
    base_vfx_active: bool,
    anim_seed: u64,
    cur_eff_world: Mat4,
    editor_hidden: bool,
    pub(crate) alive: bool,
    visible: bool,
}

struct VfxModelDraw {
    owner: OwnerTag,
    local_in_owner: Mat4,
    base_world: Mat4,
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    is_light_model: bool,
    mesh: VfxGpuMesh,
    morph_targets: Vec<Vec<u8>>,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    base_visible: bool,
    editor_hidden: bool,
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
    cached_variants: [Option<(u32, u32)>; 3],
}

pub(crate) struct VfxQuadEmitter {
    owner: OwnerTag,
    local_in_owner: Mat4,
    base_world: Mat4,
    inst_world: Mat4,
    world_pos: Vec3,
    bound_radius: f32,
    inst_scale_x: f32,
    inst_scale_y: f32,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    pub(crate) desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    count: u8,
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    base_visible: bool,
    editor_hidden: bool,
    visible: bool,
    phase: f32,
    seed: u32,
    pub(crate) pool: EmitterPoolState,
    cached_powder_variant: Option<(u32, u32)>,
    cached_shape_variant: Option<(u32, u32)>,
}

pub(crate) struct VfxDecalDraw {
    pub(crate) owner: OwnerTag,
    pub(crate) local_in_owner: Mat4,
    pub(crate) base_world: Mat4,
    pub(crate) inst_world: Mat4,
    pub(crate) world_origin: Vec3,
    pub(crate) bound_radius: f32,
    pub(crate) gbuffer_decal: bool,
    pub(crate) scaling_scale: f32,
    pub(crate) tc1_srv: ID3D11ShaderResourceView,
    pub(crate) extra: VfxExtraTexSrvs,
    pub(crate) desc: AvfxParticleDesc,
    pub(crate) render_bucket: ApricotRenderBucket,
    pub(crate) tint_rgba: [f32; 4],
    pub(crate) from_furniture: bool,
    pub(crate) is_chandelier: bool,
    pub(crate) parent_anim_idx: Option<usize>,
    pub(crate) binder_vec: Vec3,
    pub(crate) static_emit_mat: Mat4,
    pub(crate) base_visible: bool,
    pub(crate) editor_hidden: bool,
    pub(crate) visible: bool,
    pub(crate) phase: f32,
    pub(crate) seed: u32,
    pub(crate) pool: EmitterPoolState,
    pub(crate) cached_variant: Option<(u32, u32)>,
}

#[derive(Clone, Copy)]
struct ModelDrawCmd {
    md_idx: usize,
    draw_idx: u32,
}

#[derive(Clone, Copy)]
struct QuadDrawCmd {
    em_idx: usize,
    draw_idx: u32,
    start_vert: u32,
    vert_count: u32,
}

#[derive(Clone, Copy)]
struct NativeQuadRange {
    em_idx: usize,
    start_vert: u32,
    vert_count: u32,
    frame: f32,
    dist_power: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct NativeDecalCmd {
    pub(crate) dd_idx: usize,
    pub(crate) frame: f32,
    pub(crate) world_mat: Mat4,
    pub(crate) color_sqrt: [f32; 4],
    pub(crate) dist_power: f32,
}

struct CachedAvfxGpu {
    parsed: ParsedAvfx,
    meshes: Vec<Option<VfxGpuMesh>>,
}

struct VfxGpuResources {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    dynamic_vb: ID3D11Buffer,
    draw_id_vb: ID3D11Buffer,
    cb_frame: ID3D11Buffer,
    draw_buf: ID3D11Buffer,
    draw_srv: ID3D11ShaderResourceView,
    flat_dist_srv: ID3D11ShaderResourceView,
    flat_normal_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    depth_write_state: ID3D11DepthStencilState,
    blend_states: blend::BlendStates,
}

#[derive(Default)]
struct VfxSceneState {
    sim_clock: VfxClock,
    free_parent_anims: Vec<usize>,
    owner_map: HashMap<OwnerTag, live::VfxOwnerSlots>,
    last_parent_anim_eval: Option<(bool, f32, f32)>,
    model_draws: Vec<VfxModelDraw>,
    bucket_mask: u16,
    bucket_hdr_copy_mask: u16,
    has_gbuffer_decals_flag: bool,
}

struct VfxScratchBuffers {
    scratch_verts: Vec<VfxVertex>,
    draw_data_scratch: Vec<VfxDrawData>,
    model_cmd_scratch: Vec<ModelDrawCmd>,
    quad_cmd_scratch: Vec<QuadDrawCmd>,
    model_evals_scratch: Vec<NativeModelDraw>,
    powder_verts_scratch: Vec<ApricotPowderVertex>,
    shape_verts_scratch: Vec<ApricotShapeVertex>,
    powder_ranges_scratch: Vec<NativeQuadRange>,
    shape_ranges_scratch: Vec<NativeQuadRange>,
    morph_vb: Option<(ID3D11Buffer, usize)>,
    morph_scratch: Vec<u8>,
    cb_cache: submit_native::VfxCbCache,
    planned_draws: Vec<submit_native::PlannedDraw>,
    prepared_lights: Vec<submit_native::PreparedVfxLight>,
    /// `prepared_lights` holds this frame's lights (reset by `prepare_decal_frame`).
    lights_prepared: bool,
}

impl Default for VfxScratchBuffers {
    fn default() -> Self {
        Self {
            scratch_verts: Vec::with_capacity(512),
            draw_data_scratch: Vec::with_capacity(512),
            model_cmd_scratch: Vec::with_capacity(256),
            quad_cmd_scratch: Vec::with_capacity(256),
            model_evals_scratch: Vec::with_capacity(64),
            powder_verts_scratch: Vec::with_capacity(512),
            shape_verts_scratch: Vec::with_capacity(512),
            powder_ranges_scratch: Vec::with_capacity(128),
            shape_ranges_scratch: Vec::with_capacity(128),
            morph_vb: None,
            morph_scratch: Vec::new(),
            cb_cache: submit_native::VfxCbCache::default(),
            planned_draws: Vec::with_capacity(128),
            prepared_lights: Vec::with_capacity(32),
            lights_prepared: false,
        }
    }
}

pub struct VfxRenderer {
    gpu_res: VfxGpuResources,
    pub(crate) white_srv: ID3D11ShaderResourceView,
    pub(crate) native_apricot: NativeApricotShaders,
    scene_state: VfxSceneState,
    pub(crate) parent_anims: Vec<VfxParentAnim>,
    pub(crate) next_live_seed_idx: usize,
    pub(crate) quad_emitters: Vec<VfxQuadEmitter>,
    pub(crate) decal_draws: Vec<VfxDecalDraw>,
    scratch: VfxScratchBuffers,
    pub(crate) decal_cmd_scratch: Vec<NativeDecalCmd>,
    decal_frame: decal_budget::DecalFrame,
    pub emitter_count: usize,
}

impl VfxRenderer {
    pub fn resize(&mut self, width: u32, height: u32) {
        self.native_apricot.resize(width, height);
    }

    pub fn ensure_dof_mask(&mut self) -> Result<()> {
        self.native_apricot.ensure_dof_mask()
    }

    pub fn dof_mask_rtv(&self) -> Option<&ID3D11RenderTargetView> {
        self.native_apricot.dof_mask_rtv()
    }

    pub fn dof_mask_srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.native_apricot.dof_mask_srv()
    }

    pub fn update_animated_transforms(
        &mut self,
        anim_time: f32,
        eorzea_hour: f32,
        enable_anim: bool,
    ) {
        if self.parent_anims.is_empty() {
            return;
        }
        let t = if enable_anim { anim_time } else { 0.0 };
        if self.scene_state.last_parent_anim_eval == Some((enable_anim, t, eorzea_hour)) {
            return;
        }
        self.scene_state.last_parent_anim_eval = Some((enable_anim, t, eorzea_hour));

        for pa in &mut self.parent_anims {
            if !pa.alive {
                continue;
            }
            let ev = eval_anim_chain(
                pa.root_world,
                &pa.anim_chain,
                AnimEvalContext {
                    time_sec: t,
                    eorzea_hour,
                    seed: pa.anim_seed,
                },
                true,
                true,
                pa.base_vfx_active,
            );
            let world = ev.world * pa.root_mat;
            if !world.is_finite() {
                pa.visible = false;
                continue;
            }
            pa.cur_eff_world = world;
            pa.visible = ev.visible && ev.vfx_active && !pa.editor_hidden;
        }

        for md in &mut self.scene_state.model_draws {
            if let Some(pidx) = md.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                md.visible = pa.visible && !md.editor_hidden;
                md.base_world = pa.cur_eff_world
                    * Mat4::from_translation(md.binder_vec)
                    * md.desc.resolved.emit_parent;
                md.inst_world = md.base_world * md.static_emit_mat;
                md.world_origin = (md.inst_world * Vec4::W).truncate();
            }
        }
        for dd in &mut self.decal_draws {
            if let Some(pidx) = dd.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                dd.visible = pa.visible && !dd.editor_hidden;
                dd.base_world = pa.cur_eff_world
                    * Mat4::from_translation(dd.binder_vec)
                    * dd.desc.resolved.emit_parent;
                dd.inst_world = dd.base_world * dd.static_emit_mat;
                dd.world_origin = (dd.inst_world * Vec4::W).truncate();
            }
        }
        for em in &mut self.quad_emitters {
            if let Some(pidx) = em.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                em.visible = pa.visible && !em.editor_hidden;
                em.base_world = pa.cur_eff_world
                    * Mat4::from_translation(em.binder_vec)
                    * em.desc.resolved.emit_parent;
                em.inst_world = em.base_world * em.static_emit_mat;
                em.inst_scale_x = em.inst_world.x_axis.truncate().length().clamp(0.05, 4.0);
                em.inst_scale_y = em.inst_world.y_axis.truncate().length().clamp(0.05, 4.0);
                em.world_pos = (em.inst_world
                    * Vec4::new(
                        em.desc.render.offset[0],
                        em.desc.render.offset[1],
                        em.desc.render.offset[2],
                        1.0,
                    ))
                .truncate();
            }
        }
    }

    pub fn step_simulation(
        &mut self,
        elapsed_sec: f32,
        camera_pos: Vec3,
        show_furniture: bool,
        level_scale: f32,
    ) {
        let (ticks, reset) = self.scene_state.sim_clock.ticks_to_advance(elapsed_sec);
        if reset {
            for md in &mut self.scene_state.model_draws {
                md.pool = EmitterPoolState::new_prewarmed(&md.desc, 1, md.seed);
            }
            for em in &mut self.quad_emitters {
                em.pool = EmitterPoolState::new_prewarmed(&em.desc, em.count, em.seed);
            }
            for dd in &mut self.decal_draws {
                dd.pool = EmitterPoolState::new_prewarmed(&dd.desc, 1, dd.seed);
            }
            return;
        }
        // Sleep flags are only read while stepping, so frames without a tick skip the scan.
        if ticks == 0 {
            return;
        }
        let max_d2 = 72.0 * 72.0;
        let check_sleep = |visible: bool, origin: Vec3, from_fur: bool, is_chan: bool| {
            !visible
                || (from_fur && !show_furniture)
                || (is_chan && level_scale <= 0.001)
                || (origin - camera_pos).length_squared() > max_d2
        };
        for md in &mut self.scene_state.model_draws {
            md.pool.set_sleeping(check_sleep(
                md.visible,
                md.world_origin,
                md.from_furniture,
                md.is_chandelier,
            ));
        }
        for em in &mut self.quad_emitters {
            em.pool.set_sleeping(check_sleep(
                em.visible,
                em.world_pos,
                em.from_furniture,
                em.is_chandelier,
            ));
        }
        for dd in &mut self.decal_draws {
            let awake = dd.visible
                && (!dd.from_furniture || show_furniture)
                && (!dd.is_chandelier || level_scale > 0.001)
                && decal_particle::in_simulation_range(dd, elapsed_sec, camera_pos);
            dd.pool.set_sleeping(!awake);
        }
        for _ in 0..ticks {
            for md in &mut self.scene_state.model_draws {
                md.pool.step_one_tick(&md.desc);
            }
            for em in &mut self.quad_emitters {
                em.pool.step_one_tick(&em.desc);
            }
            for dd in &mut self.decal_draws {
                dd.pool.step_one_tick(&dd.desc);
            }
        }
    }

    pub fn has_bucket(&self, bucket: ApricotRenderBucket) -> bool {
        (self.scene_state.bucket_mask & bucket_bit(bucket)) != 0
    }

    pub fn has_gbuffer_decals(&self) -> bool {
        self.scene_state.has_gbuffer_decals_flag
    }

    pub fn bucket_needs_hdr_copy(&self, bucket: ApricotRenderBucket) -> bool {
        (self.scene_state.bucket_hdr_copy_mask & bucket_bit(bucket)) != 0
    }

    pub fn bucket_has_visible_hdr_copy(
        &self,
        bucket: ApricotRenderBucket,
        camera_pos: Vec3,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        show_furniture: bool,
        level_scale: f32,
    ) -> bool {
        if !self.bucket_needs_hdr_copy(bucket) {
            return false;
        }
        let cull_ctx = VfxCullCtx {
            bucket_filter: Some(bucket),
            show_furniture,
            level_scale,
            camera_pos,
            frustum,
            hiz,
        };
        if self.scene_state.model_draws.iter().any(|m| {
            m.visible
                && m.desc.textures.tc[0].binding.use_screen_copy
                && is_vfx_visible(
                    VfxCullItem {
                        origin: m.world_origin,
                        bound_radius: m.bound_radius,
                        from_furniture: m.from_furniture,
                        is_chandelier: m.is_chandelier,
                        render_bucket: m.render_bucket,
                        has_parent_anim: m.parent_anim_idx.is_some(),
                    },
                    &cull_ctx,
                )
        }) {
            return true;
        }
        if self.quad_emitters.iter().any(|q| {
            q.visible
                && q.desc.textures.tc[0].binding.use_screen_copy
                && is_vfx_visible(
                    VfxCullItem {
                        origin: q.world_pos,
                        bound_radius: q.bound_radius,
                        from_furniture: q.from_furniture,
                        is_chandelier: q.is_chandelier,
                        render_bucket: q.render_bucket,
                        has_parent_anim: q.parent_anim_idx.is_some(),
                    },
                    &cull_ctx,
                )
        }) {
            return true;
        }
        self.decal_frame.hdr.iter().any(|cmd| {
            let dd = &self.decal_draws[cmd.dd_idx];
            dd.render_bucket == bucket && dd.desc.textures.tc[0].binding.use_screen_copy
        })
    }

    pub fn render(&mut self, frame: &VfxRenderFrame<'_>) -> Result<usize> {
        let cam_right = frame.inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_true_up = frame.inv_view.y_axis.truncate().normalize_or(Vec3::Y);
        let cam_up = cam_true_up.lerp(Vec3::Y, 0.35).normalize_or(Vec3::Y);

        let pass = VfxFrame {
            device: frame.device,
            ctx: frame.ctx,
            camera_pos: frame.camera_pos,
            vp_mat: frame.vp_mat,
            proj: frame.proj,
            frustum: frame.frustum,
            hiz: frame.hiz,
            cam_near: frame.cam_near,
            cam_far: frame.cam_far,
            width: frame.width,
            height: frame.height,
            depth_copy_srv: frame.depth_copy_srv,
            hdr_copy_srv: frame.hdr_copy_srv,
            reflection_cube_srv: frame.reflection_cube_srv,
            adapted_lum_srv: frame.adapted_lum_srv,
            scene_lights: frame.scene_lights,
            ambient_lin: frame.ambient_lin,
            dir_toward_surface: frame.dir_toward_surface,
            dir_col_lin: frame.dir_col_lin,
            hdr_scale: frame.hdr_scale,
            tm_blend: frame.tm_blend,
            level_scale: frame.level_scale,
            ds_read_only: frame.ds_read_only,
            ds_disabled: frame.ds_disabled,
            rs_cull_back: frame.rs_cull_back,
            rs_cull_front: frame.rs_cull_front,
            rs_cull_none: frame.rs_cull_none,
            point_clamp: frame.point_clamp,
            linear_clamp: frame.linear_clamp,
            elapsed_sec: frame.elapsed_sec,
            show_furniture: frame.show_furniture,
            bucket_filter: frame.bucket_filter,
            dof_lut_override: frame.dof_lut_override,
            cam_up,
            cam_true_up,
            cam_right,
        };
        if frame.legacy_vfx_hlsl {
            self.render_legacy_hlsl(&pass)
        } else {
            self.render_native_apricot(&pass)
        }
    }
}
pub(super) const fn bucket_bit(bucket: ApricotRenderBucket) -> u16 {
    1u16 << (bucket as u8)
}

pub(super) struct VfxCullItem {
    pub(super) origin: Vec3,
    pub(super) bound_radius: f32,
    pub(super) from_furniture: bool,
    pub(super) is_chandelier: bool,
    pub(super) render_bucket: ApricotRenderBucket,
    pub(super) has_parent_anim: bool,
}

pub(super) struct VfxCullCtx<'a> {
    pub(super) bucket_filter: Option<ApricotRenderBucket>,
    pub(super) show_furniture: bool,
    pub(super) level_scale: f32,
    pub(super) camera_pos: Vec3,
    pub(super) frustum: &'a Frustum,
    pub(super) hiz: Option<&'a HiZOcclusion>,
}

impl<'a> VfxCullCtx<'a> {
    pub(in crate::vfx) fn from_frame(pass: &VfxFrame<'a>) -> Self {
        Self {
            bucket_filter: pass.bucket_filter,
            show_furniture: pass.show_furniture,
            level_scale: pass.level_scale,
            camera_pos: pass.camera_pos,
            frustum: pass.frustum,
            hiz: pass.hiz,
        }
    }
}

fn is_vfx_visible(item: VfxCullItem, ctx: &VfxCullCtx<'_>) -> bool {
    if let Some(target_bucket) = ctx.bucket_filter
        && item.render_bucket != target_bucket
    {
        return false;
    }
    if (item.from_furniture && !ctx.show_furniture)
        || (item.is_chandelier && ctx.level_scale <= 0.001)
    {
        return false;
    }
    if (item.origin - ctx.camera_pos).length_squared() > 68.0 * 68.0 {
        return false;
    }
    if !ctx
        .frustum
        .intersects_sphere(item.origin, item.bound_radius)
    {
        return false;
    }
    if !item.has_parent_anim
        && let Some(hz) = ctx.hiz
    {
        let r = Vec3::splat(item.bound_radius);
        if hz.is_aabb_occluded(item.origin - r, item.origin + r, ctx.camera_pos) {
            return false;
        }
    }
    true
}
pub mod decal_budget;
#[cfg(any(test, feature = "test-hooks"))]
pub mod decal_trace;
#[cfg(any(test, feature = "test-hooks"))]
mod test_hooks;
#[cfg(test)]
pub(crate) use submit_native::DecalPass;
pub(crate) use submit_native::DecalView;
#[cfg(any(test, feature = "test-hooks"))]
pub use test_hooks::plan_model_draws_for_test;
