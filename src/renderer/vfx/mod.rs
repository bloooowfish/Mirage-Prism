mod eval;
mod material;
mod motion;
pub mod native_apricot;
mod prepare;
mod shader;
mod shapes;
pub mod sim;
mod submit_legacy;
mod submit_native;

#[cfg(test)]
pub(crate) use eval::compute_particle_tint_rgba;
#[cfg(test)]
pub(crate) use material::eval_fresnel_params;
#[cfg(test)]
pub(crate) use shapes::windmill_quadrants;

use crate::assets::avfx::{ApricotRenderBucket, AvfxParticleDesc, ParsedAvfx};
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::vfx::material::eval_uv_point;
use crate::renderer::vfx::motion::to_int4_scaled;
use crate::renderer::vfx::native_apricot::{
    ApricotPowderVertex, ApricotShapeVertex, NativeApricotShaders,
};
use crate::renderer::vfx::shader::{VfxDrawData, VfxVertex};
use crate::renderer::vfx::sim::{EmitterPoolState, VfxClock};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::scene::{AnimChainStep, AnimEvalContext, SceneLight, eval_anim_chain};
use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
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
struct VfxExtraTexSrvs {
    tc2: Option<ID3D11ShaderResourceView>,
    tc3: Option<ID3D11ShaderResourceView>,
    tc4: Option<ID3D11ShaderResourceView>,
    td: Option<ID3D11ShaderResourceView>,
    tn: Option<ID3D11ShaderResourceView>,
    tr: Option<ID3D11ShaderResourceView>,
    tp: Option<ID3D11ShaderResourceView>,
}

struct VfxParentAnim {
    root_world: Mat4,
    root_mat: Mat4,
    anim_chain: Vec<AnimChainStep>,
    base_vfx_active: bool,
    anim_seed: u64,
    cur_eff_world: Mat4,
    visible: bool,
}

struct VfxModelDraw {
    base_world: Mat4,
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    is_light_model: bool,
    mesh: VfxGpuMesh,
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
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
}

struct VfxQuadEmitter {
    base_world: Mat4,
    inst_world: Mat4,
    world_pos: Vec3,
    bound_radius: f32,
    inst_scale_x: f32,
    inst_scale_y: f32,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    count: u8,
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
}

struct VfxDecalDraw {
    base_world: Mat4,
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    gbuffer_decal: bool,
    scaling_scale: f32,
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
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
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
    #[expect(
        dead_code,
        reason = "Keep the evaluated tint with the native quad draw range."
    )]
    color_sqrt: [f32; 4],
    dist_power: f32,
}

#[derive(Clone, Copy)]
struct NativeDecalCmd {
    dd_idx: usize,
    frame: f32,
    world_mat: Mat4,
    color_sqrt: [f32; 4],
    dist_power: f32,
}

struct CachedAvfxGpu {
    parsed: ParsedAvfx,
    meshes: Vec<Option<VfxGpuMesh>>,
}

pub struct VfxRenderer {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    dynamic_vb: ID3D11Buffer,
    draw_id_vb: ID3D11Buffer,
    cb_frame: ID3D11Buffer,
    draw_buf: ID3D11Buffer,
    draw_srv: ID3D11ShaderResourceView,
    white_srv: ID3D11ShaderResourceView,
    flat_dist_srv: ID3D11ShaderResourceView,
    flat_normal_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    bs_vfx_additive: ID3D11BlendState,
    bs_vfx_screen: ID3D11BlendState,
    bs_vfx_subtract: ID3D11BlendState,
    bs_vfx_multiply: ID3D11BlendState,
    bs_vfx_alpha_pre9: ID3D11BlendState,
    bs_native_additive: ID3D11BlendState,
    bs_native_subtract: ID3D11BlendState,
    bs_gbuffer_decal: ID3D11BlendState,
    native_apricot: NativeApricotShaders,
    sim_clock: VfxClock,
    parent_anims: Vec<VfxParentAnim>,
    last_parent_anim_eval: Option<(bool, f32, f32)>,
    model_draws: Vec<VfxModelDraw>,
    quad_emitters: Vec<VfxQuadEmitter>,
    decal_draws: Vec<VfxDecalDraw>,
    scratch_verts: Vec<VfxVertex>,
    draw_data_scratch: Vec<VfxDrawData>,
    model_cmd_scratch: Vec<ModelDrawCmd>,
    quad_cmd_scratch: Vec<QuadDrawCmd>,
    powder_verts_scratch: Vec<ApricotPowderVertex>,
    shape_verts_scratch: Vec<ApricotShapeVertex>,
    powder_ranges_scratch: Vec<NativeQuadRange>,
    shape_ranges_scratch: Vec<NativeQuadRange>,
    decal_cmd_scratch: Vec<NativeDecalCmd>,
    #[expect(
        dead_code,
        reason = "Keep the prepared emitter count for scene inspection."
    )]
    pub emitter_count: usize,
}

impl VfxRenderer {
    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.native_apricot.resize(device, width, height)
    }

    pub fn dof_mask_rtv(&self) -> &ID3D11RenderTargetView {
        &self.native_apricot.dof_mask_rtv
    }

    pub fn dof_mask_srv(&self) -> &ID3D11ShaderResourceView {
        &self.native_apricot.dof_mask_srv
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
        if self.last_parent_anim_eval == Some((enable_anim, t, eorzea_hour)) {
            return;
        }
        self.last_parent_anim_eval = Some((enable_anim, t, eorzea_hour));

        for pa in &mut self.parent_anims {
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
            pa.cur_eff_world = ev.world * pa.root_mat;
            pa.visible = ev.visible && ev.vfx_active;
        }

        for md in &mut self.model_draws {
            if let Some(pidx) = md.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                md.visible = pa.visible;
                md.base_world =
                    pa.cur_eff_world * Mat4::from_translation(md.binder_vec) * md.desc.emit_parent;
                md.inst_world = md.base_world * md.static_emit_mat;
                md.world_origin = (md.inst_world * Vec4::W).truncate();
            }
        }
        for dd in &mut self.decal_draws {
            if let Some(pidx) = dd.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                dd.visible = pa.visible;
                dd.base_world =
                    pa.cur_eff_world * Mat4::from_translation(dd.binder_vec) * dd.desc.emit_parent;
                dd.inst_world = dd.base_world * dd.static_emit_mat;
                dd.world_origin = (dd.inst_world * Vec4::W).truncate();
            }
        }
        for em in &mut self.quad_emitters {
            if let Some(pidx) = em.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                em.visible = pa.visible;
                em.base_world =
                    pa.cur_eff_world * Mat4::from_translation(em.binder_vec) * em.desc.emit_parent;
                em.inst_world = em.base_world * em.static_emit_mat;
                em.inst_scale_x = em.inst_world.x_axis.truncate().length().clamp(0.05, 4.0);
                em.inst_scale_y = em.inst_world.y_axis.truncate().length().clamp(0.05, 4.0);
                em.world_pos = (em.inst_world
                    * Vec4::new(em.desc.offset[0], em.desc.offset[1], em.desc.offset[2], 1.0))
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
        let (ticks, reset) = self.sim_clock.ticks_to_advance(elapsed_sec);
        if reset {
            for md in &mut self.model_draws {
                md.pool = EmitterPoolState::new(&md.desc, 1, md.seed);
            }
            for em in &mut self.quad_emitters {
                em.pool = EmitterPoolState::new(&em.desc, em.count, em.seed);
            }
            for dd in &mut self.decal_draws {
                dd.pool = EmitterPoolState::new(&dd.desc, 1, dd.seed);
            }
            return;
        }
        let max_d2 = 72.0 * 72.0;
        let check_sleep = |visible: bool, origin: Vec3, from_fur: bool, is_chan: bool| {
            !visible
                || (from_fur && !show_furniture)
                || (is_chan && level_scale <= 0.001)
                || (origin - camera_pos).length_squared() > max_d2
        };
        for md in &mut self.model_draws {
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
            dd.pool.set_sleeping(check_sleep(
                dd.visible,
                dd.world_origin,
                dd.from_furniture,
                dd.is_chandelier,
            ));
        }
        if ticks == 0 {
            return;
        }
        for _ in 0..ticks {
            for md in &mut self.model_draws {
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
        self.model_draws.iter().any(|m| m.render_bucket == bucket)
            || self.quad_emitters.iter().any(|q| q.render_bucket == bucket)
            || self
                .decal_draws
                .iter()
                .any(|d| !d.gbuffer_decal && d.render_bucket == bucket)
    }

    pub fn has_gbuffer_decals(&self) -> bool {
        self.decal_draws.iter().any(|d| d.gbuffer_decal)
    }

    pub fn bucket_needs_hdr_copy(&self, bucket: ApricotRenderBucket) -> bool {
        self.model_draws
            .iter()
            .any(|m| m.render_bucket == bucket && m.desc.tc1.use_screen_copy)
            || self
                .quad_emitters
                .iter()
                .any(|q| q.render_bucket == bucket && q.desc.tc1.use_screen_copy)
            || self.decal_draws.iter().any(|d| {
                !d.gbuffer_decal && d.render_bucket == bucket && d.desc.tc1.use_screen_copy
            })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: carry typed frame inputs through the existing VFX draw path"
    )]
    pub fn render(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        inv_view: Mat4,
        vp_mat: Mat4,
        proj: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        scene_lights: &[SceneLight],
        ambient_lin: [f32; 3],
        dir_toward_surface: Vec3,
        dir_col_lin: [f32; 3],
        hdr_scale: f32,
        tm_blend: f32,
        level_scale: f32,
        ds_read_only: &ID3D11DepthStencilState,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_back: &ID3D11RasterizerState,
        rs_cull_front: &ID3D11RasterizerState,
        rs_cull_none: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        elapsed_sec: f32,
        show_furniture: bool,
        legacy_vfx_hlsl: bool,
        bucket_filter: Option<ApricotRenderBucket>,
        dof_lut_override: Option<(&ID3D11ShaderResourceView, f32, f32)>,
    ) -> Result<usize> {
        let cam_right = inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_true_up = inv_view.y_axis.truncate().normalize_or(Vec3::Y);
        let cam_up = cam_true_up.lerp(Vec3::Y, 0.35).normalize_or(Vec3::Y);

        let pass = VfxFrame {
            device,
            ctx,
            camera_pos,
            vp_mat,
            proj,
            frustum,
            hiz,
            cam_near,
            cam_far,
            width,
            height,
            depth_copy_srv,
            hdr_copy_srv,
            reflection_cube_srv,
            adapted_lum_srv,
            scene_lights,
            ambient_lin,
            dir_toward_surface,
            dir_col_lin,
            hdr_scale,
            tm_blend,
            level_scale,
            ds_read_only,
            ds_disabled,
            rs_cull_back,
            rs_cull_front,
            rs_cull_none,
            point_clamp,
            linear_clamp,
            elapsed_sec,
            show_furniture,
            bucket_filter,
            dof_lut_override,
            cam_up,
            cam_true_up,
            cam_right,
        };
        if legacy_vfx_hlsl {
            self.render_legacy_hlsl(&pass)
        } else {
            self.render_native_apricot(&pass)
        }
    }
}
#[expect(
    clippy::too_many_arguments,
    reason = "remediation: carry typed frame inputs through the existing VFX draw path"
)]
fn is_vfx_visible(
    origin: Vec3,
    bound_radius: f32,
    from_furniture: bool,
    is_chandelier: bool,
    item_bucket: ApricotRenderBucket,
    bucket_filter: Option<ApricotRenderBucket>,
    show_furniture: bool,
    level_scale: f32,
    camera_pos: Vec3,
    frustum: &Frustum,
    hiz: Option<&HiZOcclusion>,
) -> bool {
    if let Some(target_bucket) = bucket_filter
        && item_bucket != target_bucket
    {
        return false;
    }
    if (from_furniture && !show_furniture) || (is_chandelier && level_scale <= 0.001) {
        return false;
    }
    if (origin - camera_pos).length_squared() > 68.0 * 68.0 {
        return false;
    }
    if !frustum.intersects_sphere(origin, bound_radius) {
        return false;
    }
    if let Some(hz) = hiz {
        let r = Vec3::splat(bound_radius);
        if hz.is_aabb_occluded(origin - r, origin + r, camera_pos) {
            return false;
        }
    }
    true
}
