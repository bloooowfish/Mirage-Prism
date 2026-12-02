mod blend;
mod decal_particle;
mod eval;
mod live;
mod material;
pub(crate) mod motion;
pub mod native_apricot;
mod prepare;
mod shader;
mod shapes;
pub mod sim;
mod submit_legacy;
mod submit_native;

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
use crate::renderer::vfx::material::eval_uv_point;
use crate::renderer::vfx::motion::to_int4_scaled;
use crate::renderer::vfx::native_apricot::{
    ApricotPowderVertex, ApricotShapeVertex, NativeApricotShaders,
};
use crate::renderer::vfx::shader::{VfxDrawData, VfxVertex};
use crate::renderer::vfx::sim::{EmitterPoolState, VfxClock};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::scene::{AnimChainStep, AnimEvalContext, OwnerTag, SceneLight, eval_anim_chain};
use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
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

pub struct VfxRenderer {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    dynamic_vb: ID3D11Buffer,
    draw_id_vb: ID3D11Buffer,
    cb_frame: ID3D11Buffer,
    draw_buf: ID3D11Buffer,
    draw_srv: ID3D11ShaderResourceView,
    pub(crate) white_srv: ID3D11ShaderResourceView,
    flat_dist_srv: ID3D11ShaderResourceView,
    flat_normal_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    depth_write_state: ID3D11DepthStencilState,
    blend_states: blend::BlendStates,
    pub(crate) native_apricot: NativeApricotShaders,
    sim_clock: VfxClock,
    pub(crate) parent_anims: Vec<VfxParentAnim>,
    free_parent_anims: Vec<usize>,
    owner_map: HashMap<OwnerTag, live::VfxOwnerSlots>,
    pub(crate) next_live_seed_idx: usize,
    last_parent_anim_eval: Option<(bool, f32, f32)>,
    model_draws: Vec<VfxModelDraw>,
    pub(crate) quad_emitters: Vec<VfxQuadEmitter>,
    pub(crate) decal_draws: Vec<VfxDecalDraw>,
    bucket_mask: u16,
    bucket_hdr_copy_mask: u16,
    has_gbuffer_decals_flag: bool,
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
    pub(crate) decal_cmd_scratch: Vec<NativeDecalCmd>,
    decal_frame: decal_budget::DecalFrame,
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

        for md in &mut self.model_draws {
            if let Some(pidx) = md.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                md.visible = pa.visible && !md.editor_hidden;
                md.base_world =
                    pa.cur_eff_world * Mat4::from_translation(md.binder_vec) * md.desc.emit_parent;
                md.inst_world = md.base_world * md.static_emit_mat;
                md.world_origin = (md.inst_world * Vec4::W).truncate();
            }
        }
        for dd in &mut self.decal_draws {
            if let Some(pidx) = dd.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                dd.visible = pa.visible && !dd.editor_hidden;
                dd.base_world =
                    pa.cur_eff_world * Mat4::from_translation(dd.binder_vec) * dd.desc.emit_parent;
                dd.inst_world = dd.base_world * dd.static_emit_mat;
                dd.world_origin = (dd.inst_world * Vec4::W).truncate();
            }
        }
        for em in &mut self.quad_emitters {
            if let Some(pidx) = em.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                em.visible = pa.visible && !em.editor_hidden;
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
            let awake = dd.visible
                && (!dd.from_furniture || show_furniture)
                && (!dd.is_chandelier || level_scale > 0.001)
                && decal_particle::in_simulation_range(dd, elapsed_sec, camera_pos);
            dd.pool.set_sleeping(!awake);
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
        (self.bucket_mask & bucket_bit(bucket)) != 0
    }

    pub fn has_gbuffer_decals(&self) -> bool {
        self.has_gbuffer_decals_flag
    }

    pub fn bucket_needs_hdr_copy(&self, bucket: ApricotRenderBucket) -> bool {
        (self.bucket_hdr_copy_mask & bucket_bit(bucket)) != 0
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
        let bf = Some(bucket);
        if self.model_draws.iter().any(|m| {
            m.visible
                && m.desc.tc1.use_screen_copy
                && is_vfx_visible(
                    m.world_origin,
                    m.bound_radius,
                    m.from_furniture,
                    m.is_chandelier,
                    m.render_bucket,
                    bf,
                    show_furniture,
                    level_scale,
                    camera_pos,
                    frustum,
                    if m.parent_anim_idx.is_some() {
                        None
                    } else {
                        hiz
                    },
                )
        }) {
            return true;
        }
        if self.quad_emitters.iter().any(|q| {
            q.visible
                && q.desc.tc1.use_screen_copy
                && is_vfx_visible(
                    q.world_pos,
                    q.bound_radius,
                    q.from_furniture,
                    q.is_chandelier,
                    q.render_bucket,
                    bf,
                    show_furniture,
                    level_scale,
                    camera_pos,
                    frustum,
                    if q.parent_anim_idx.is_some() {
                        None
                    } else {
                        hiz
                    },
                )
        }) {
            return true;
        }
        self.decal_frame.hdr.iter().any(|cmd| {
            let dd = &self.decal_draws[cmd.dd_idx];
            dd.render_bucket == bucket && dd.desc.tc1.use_screen_copy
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
pub(super) const fn bucket_bit(bucket: ApricotRenderBucket) -> u16 {
    1u16 << (bucket as u8)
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
pub mod decal_budget;
#[cfg(test)]
pub(crate) use submit_native::DecalPass;
pub(crate) use submit_native::DecalView;

#[cfg(any(test, feature = "test-hooks"))]
pub fn plan_model_draws_for_test(
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
    alpha: f32,
    max: usize,
) -> usize {
    let camera = eval::ModelFrame {
        elapsed_sec: 0.5,
        camera_pos: Vec3::Z,
        cam_right: Vec3::X,
        cam_up: Vec3::Y,
    };
    let model = eval::ModelEmitter {
        index: 4,
        desc,
        pool,
        base_world: Mat4::IDENTITY,
        tint: [1.; 4],
        phase: 0.,
        alpha_scale: alpha,
        has_dist_texture: false,
    };
    let mut out = Vec::new();
    eval::append_model_draws(&mut out, max, &camera, &model);
    out.len()
}

#[cfg(any(test, feature = "test-hooks"))]
impl VfxRenderer {
    pub(crate) fn stage4_prepare_mixed_decal_budget_test(
        &mut self,
        device: &ID3D11Device,
        early: ApricotRenderBucket,
        late: ApricotRenderBucket,
    ) -> Result<()> {
        assert!(
            self.decal_draws.len() >= 9,
            "fixture provides enough retail emitters"
        );
        for (i, d) in self.decal_draws.iter_mut().enumerate() {
            d.gbuffer_decal = i % 3 == 0;
            d.render_bucket = if i % 3 == 1 { early } else { late };
        }
        for d in self.decal_draws.iter().filter(|d| d.gbuffer_decal) {
            let req = submit_native::build_apricot_request(&d.desc, &d.extra, false, 0, false);
            self.native_apricot.prepare_variant(
                device,
                native_apricot::ApricotShpkKind::GBufferDecal,
                req,
            )?;
        }
        (
            self.bucket_mask,
            self.bucket_hdr_copy_mask,
            self.has_gbuffer_decals_flag,
        ) = prepare::compute_vfx_masks(&self.model_draws, &self.quad_emitters, &self.decal_draws);
        Ok(())
    }

    pub(crate) fn owner_slot_counts_for_test(&self, owner: OwnerTag) -> [usize; 4] {
        [
            self.parent_anims
                .iter()
                .filter(|p| p.alive && p.owner == owner)
                .count(),
            self.model_draws.iter().filter(|d| d.owner == owner).count(),
            self.quad_emitters
                .iter()
                .filter(|d| d.owner == owner)
                .count(),
            self.decal_draws.iter().filter(|d| d.owner == owner).count(),
        ]
    }

    pub(crate) fn owner_first_parent_state_for_test(&self, owner: OwnerTag) -> (f32, bool, bool) {
        let p = self
            .parent_anims
            .iter()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent");
        (
            p.cur_eff_world.w_axis.y,
            p.cur_eff_world.is_finite(),
            p.visible,
        )
    }

    pub(crate) fn owner_first_parent_root_for_test(&self, owner: OwnerTag) -> Mat4 {
        self.parent_anims
            .iter()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent")
            .root_world
    }

    pub(crate) fn set_owner_first_parent_root_for_test(
        &mut self,
        owner: OwnerTag,
        root_world: Mat4,
    ) {
        let p = self
            .parent_anims
            .iter_mut()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent");
        p.root_world = root_world;
    }
}

#[cfg(any(test, feature = "test-hooks"))]
pub mod decal_trace {
    use std::cell::RefCell;

    use crate::assets::avfx::ApricotRenderBucket;

    #[derive(Default)]
    pub struct DecalTraceSnapshot {
        pub submitted: [Vec<(ApricotRenderBucket, usize)>; 2],
        pub maps: [usize; 2],
    }

    #[derive(Default)]
    struct TraceState {
        active: bool,
        limit: usize,
        target: Option<bool>,
        snapshot: DecalTraceSnapshot,
    }

    thread_local! {
        static TRACE: RefCell<TraceState> = RefCell::default();
    }

    pub fn start(limit: usize) {
        TRACE.with_borrow_mut(|t| {
            *t = TraceState {
                active: true,
                limit,
                target: None,
                snapshot: DecalTraceSnapshot::default(),
            };
        });
    }

    pub fn take() -> DecalTraceSnapshot {
        TRACE.with_borrow_mut(|t| {
            let state = std::mem::take(t);
            state.snapshot
        })
    }

    pub(super) fn override_budget() -> Option<usize> {
        TRACE.with_borrow(|t| t.active.then_some(t.limit))
    }

    pub(super) struct Record;

    pub(super) fn enter_command(gbuffer: bool) -> Record {
        TRACE.with_borrow_mut(|t| {
            if t.active {
                t.target = Some(gbuffer);
            }
        });
        Record
    }

    impl Drop for Record {
        fn drop(&mut self) {
            TRACE.with_borrow_mut(|t| t.target = None);
        }
    }

    pub(super) fn mapped() {
        TRACE.with_borrow_mut(|t| {
            if let Some(target) = t.target {
                t.snapshot.maps[usize::from(target)] += 1;
            }
        });
    }

    pub(super) fn issued(gbuffer: bool, bucket: ApricotRenderBucket, index: usize) {
        TRACE.with_borrow_mut(|t| {
            if t.active {
                t.snapshot.submitted[usize::from(gbuffer)].push((bucket, index));
            }
        });
    }
}
