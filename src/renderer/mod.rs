use crate::renderer::frame_state::FrameInputs;
mod gpu_context;
use gpu_context::GpuDeviceAndTargets;
mod states;
use states::RenderPipelineStates;
mod frame_state;
use frame_state::FrameClockAndHistory;
mod scene_gpu;
use scene_gpu::SceneGpuData;
mod scratch;
use scratch::PassFrameScratch;
mod animation;
mod batches;
pub mod camera;
pub mod culling;
mod d3d_helpers;
pub mod gpu_cache;
mod gpu_wait;
pub mod gtao;
mod lighting_passes;
pub(crate) mod native_passes;
pub mod omni_shadow;
mod params;
mod passes;
pub mod posteffect;
pub mod shaders;
pub mod ssr;
mod types;
pub mod vfx;
pub mod water_caustics;

#[cfg(test)]
pub use crate::assets::avfx::{ApricotRenderBucket, bucket_from_avfx_layer};
#[cfg(test)]
pub use crate::assets::shpk::build_bg_scene_overrides;
#[cfg(test)]
pub use crate::renderer::gpu_cache::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
#[cfg(test)]
pub use crate::renderer::posteffect::{
    CINEMATIC_SHCD_PATHS, DOF_SHCD_PATHS, OUTPUT_LUT_PATHS_TEST, build_color_filter_matrix,
    build_dark_filter_matrix, dof_disc_offsets_16, dof_upscale_offsets_4, generate_cf_lut_test,
    is_cf_active_test, pack_chromatic_aberration_params_test, pack_dof_weight_param,
    pack_glare_source_param_test, pack_halo_param, pack_radial_blur_param,
    pack_view_depth_factor_test, pack_vignetting_param_test, parse_output_lut_3d_bgrx,
    step_hdr_scale_ema_test,
};
#[cfg(test)]
pub use crate::renderer::ssr::{pack_general_reflection_param, pack_water_reflection_param};
#[cfg(test)]
pub(crate) use crate::renderer::vfx::eval_fresnel_params;
#[cfg(test)]
pub use crate::renderer::vfx::native_apricot::{
    APRICOT_PASS_0, APRICOT_SAMPLER_DOF_LUT, APRICOT_SAMPLER_TONEMAP, APRICOT_SHPK_PATHS,
};
#[cfg(test)]
pub(crate) use d3d_helpers::{dxbc_ps_output_count, dxbc_ps_uses_discard};
#[cfg(test)]
pub(crate) use native_passes::{build_unit_box_mesh, build_unit_cone_mesh, build_unit_sphere_mesh};
#[cfg(test)]
pub use omni_shadow::{
    MAX_OMNI_SHADOWS, TETRA_HALF_FOV_TAN, compute_plane_skew, compute_shadow_near_far,
    rank_shadow_candidates, should_exclude_self_shadow, step_shadow_fade,
};
#[cfg(test)]
pub use params::{
    pack_ambient_param_array, pack_ambient_param_array_multi, pack_ambient_param_single,
    pack_caustics_material_param, pack_decal_parameter, pack_fake_specular_param,
    pack_local_light_param, pack_local_light_param_with_slot, pack_water_parameter,
    pack_water_parameter_dynamic, pack_water_parameter_ex, pack_waving_param, pack_wetness_param,
};
pub(crate) use types::PreparedBatch;
#[cfg(test)]
pub(crate) use types::encode_instance_sky_vis;
pub use types::{
    GtaoQuality, OutputLutMode, RenderOptions, RenderStats, SsrQuality, light_level_scale,
    sky_visibility_scale,
};
#[cfg(test)]
pub use types::{RETAIL_SHADOW_BIAS_PARAM, env_light_level_scale};

use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D11_SRV_DIMENSION_BUFFER,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_COMPARISON_GREATER_EQUAL, D3D11_COMPARISON_LESS_EQUAL, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CULL_BACK, D3D11_CULL_FRONT, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILL_WIREFRAME,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_QUERY_DESC,
    D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SDK_VERSION,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11Query, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_FORMAT_UNKNOWN, DXGI_MODE_DESC, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice, IDXGIFactory, IDXGISwapChain,
};
use windows::core::Interface;

use self::batches::VisibleBatchSpan;
use self::culling::{Frustum, HiZOcclusion, transform_aabb};
use self::d3d_helpers::{
    Bank1Targets, FrameTargets, create_additive_blend_state_hdr, create_alpha_blend_state,
    create_alpha_blend_state_hdr, create_bank1_targets, create_black_cube_array_srv,
    create_blend_state, create_composite_bg_ds, create_composite_chara_ds,
    create_depth_read_only_ds, create_dir_light_ds, create_disabled_ds, create_dynamic_cb,
    create_frame_targets, create_gbuffer_ds, create_gbuffer_equal_ds, create_local_light_depth_ds,
    create_local_light_ds, create_rasterizer_state, create_shadow_cmp_sampler,
    create_shadow_depth_ds, create_shadow_depth_target, create_simple_sampler,
    create_ssr_merge_blend_state, create_water_surface_ds, update_dynamic_buffer,
};
use self::native_passes::{NativePasses, create_native_passes};
use self::types::SHADOW_MAP_SIZE;
use crate::assets::GameAssets;
use crate::assets::env::ZoneEnvironment;
use crate::assets::skeleton::{MAX_SKIN_JOINTS, pack_identity_joint_palette};
use crate::assets::spm::build_shader_type_table;
use crate::renderer::camera::{
    Camera, halton_jitter_ndc, pack_camera_parameter, pack_common_parameter_scaled,
};
use crate::renderer::gpu_cache::{
    GpuCache, SystemTextures, create_2d_srv, create_immutable_buffer, load_multi_cubemap_array_srv,
};
use crate::renderer::gtao::GtaoPass;
use crate::renderer::omni_shadow::{OmniShadowBank, ShadowChanges, ShadowDepthPass, ShadowScene};
use crate::renderer::posteffect::PostEffectPipeline;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::ssr::SsrPipeline;
use crate::renderer::vfx::VfxRenderer;
use crate::renderer::water_caustics::WaterCausticsPipeline;
use crate::scene::{AnimEvalContext, Scene, SceneLight, SceneLightShape, eval_anim_chain};

pub struct Renderer {
    gpu: GpuDeviceAndTargets,
    states: RenderPipelineStates,
    history: FrameClockAndHistory,
    scene_gpu: SceneGpuData,
    scratch: PassFrameScratch,
    ssr: SsrPipeline,
    water_caustics: WaterCausticsPipeline,
    shaders: ShaderCache,
    native: NativePasses,
    gtao: GtaoPass,
    omni_shadows: OmniShadowBank,
    post: PostEffectPipeline,
    vfx: VfxRenderer,
    pub stats: RenderStats,
}

pub(super) struct CachedDirShadow {
    pub shadow_view: Mat4,
    pub shadow_proj: Mat4,
    pub focus: Vec3,
    pub floor_band: u8,
    pub key_dir: Vec3,
    pub show_furniture: bool,
    pub anim_epoch: u64,
}

impl Renderer {
    pub fn new(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        assets: &mut GameAssets,
        scene: &Scene,
    ) -> Result<Self> {
        let width = width.max(64);
        let height = height.max(64);

        let gpu_targets = GpuDeviceAndTargets::new(hwnd, width, height)?;
        let device = gpu_targets.device.clone();
        let ctx = gpu_targets.ctx.clone();
        let mut shaders = ShaderCache::new(&device)?;
        let mut gpu = GpuCache::new(&device)?;

        let native = create_native_passes(&device, assets, &mut shaders)?;
        let gtao = GtaoPass::new(&device, assets, width, height)?;
        let post = PostEffectPipeline::new(&device, assets, &scene.env, width, height)?;

        let states = RenderPipelineStates::new(&device, assets, &mut gpu)?;
        let cube_paths = scene.env.unique_env_map_paths();
        let (reflection_srv, reflection_cube_srv, reflection_mapping) =
            match load_multi_cubemap_array_srv(
                &device,
                &ctx,
                assets,
                &states.linear_clamp,
                &cube_paths,
            ) {
                Ok(result) => result,
                Err(err) => {
                    eprintln!("[renderer] warning: cubemap load failed ({cube_paths:?}): {err:#}");
                    let (arr_srv, cube_srv) = create_black_cube_array_srv(&device)?;
                    (arr_srv, cube_srv, gpu_cache::EnvSlicePlan::default())
                }
            };

        let has_cubemap = reflection_mapping.has_cubemap();
        let ssr = SsrPipeline::new(&device, &ctx, assets, width, height)?;
        let water_caustics = WaterCausticsPipeline::new(&device, assets, width, height)?;

        let (shadow_dsv, shadow_srv) = create_shadow_depth_target(&device, SHADOW_MAP_SIZE)?;
        let (batches, total_triangles) = self::batches::build_prepared_batches(
            &device,
            assets,
            &mut shaders,
            &mut gpu,
            scene,
            &ssr.water_refl_vs_bytecode,
            water_caustics.prism_vs_bytecode(),
        )?;

        let mut animated_batch_instances = Vec::new();
        let mut animated_batches = Vec::new();
        for (bi, b) in batches.iter().enumerate() {
            let mut batch_has_anim = false;
            for (ii, inst) in b.instances.iter().enumerate() {
                if !inst.anim_chain.is_empty() {
                    animated_batch_instances.push((bi, ii));
                    batch_has_anim = true;
                }
            }
            if batch_has_anim {
                animated_batches.push(bi);
            }
        }
        let animated_lights: Vec<usize> = scene
            .point_lights
            .iter()
            .enumerate()
            .filter_map(|(li, l)| (!l.anim_chain.is_empty()).then_some(li))
            .collect();

        let mut light_gobo_srvs = Vec::with_capacity(scene.point_lights.len());
        for l in &scene.point_lights {
            let srv = l
                .texture_path
                .as_deref()
                .and_then(|p| gpu.get_or_load_texture(&device, assets, p).ok());
            light_gobo_srvs.push(srv);
        }
        let light_flicker_amp: Vec<f32> = scene
            .point_lights
            .iter()
            .map(|l| {
                let warm_point = l.from_furniture
                    && l.shape == SceneLightShape::Point
                    && l.color_linear[0] > l.color_linear[2] * 1.35;
                let near_vfx = warm_point
                    && scene.vfx_instances.iter().any(|v| {
                        v.world.w_axis.truncate().distance_squared(l.position) <= 1.25 * 1.25
                    });
                if near_vfx { 0.14 } else { 0.0 }
            })
            .collect();
        let vfx = VfxRenderer::new(
            &device,
            assets,
            &mut gpu,
            &scene.vfx_instances,
            width,
            height,
        )?;

        let (vs_count, ps_count) = shaders.shader_stage_counts();
        let draw_calls: usize = batches.iter().map(|b| b.instances.len().div_ceil(33)).sum();
        let stats = RenderStats {
            unique_mdls: gpu.models.len(),
            unique_mtrls: gpu.materials.len(),
            unique_texs: gpu.textures.len(),
            total_tex_bytes: gpu.total_tex_bytes,
            shpk_count: shaders.shpk_count(),
            vs_count,
            ps_count,
            skipped_materials: gpu.skipped_materials.len(),
            draw_calls,
            triangles: total_triangles,
            has_cubemap,
        };

        let hiz = HiZOcclusion::new(&device)?;
        let omni_shadows = OmniShadowBank::new(states.sys_tex.omni_shadow_index_cube.clone());

        let scratch = PassFrameScratch::new(&device, draw_calls)?;
        Ok(Self {
            gpu: gpu_targets,
            states,
            history: FrameClockAndHistory::new(),
            scene_gpu: SceneGpuData {
                shadow_changes: ShadowChanges::default(),
                last_sgb_anim_eval: None,
                anim_motion_epoch: 0,
                batches,
                scene_lights: scene.point_lights.clone(),
                light_gobo_srvs,
                env: scene.env.clone(),
                has_cubemap,
                bounds_min: scene.bounds_min,
                bounds_max: scene.bounds_max,
                territory_id: scene.territory_id,
                reflection_srv,
                reflection_cube_srv,
                reflection_mapping,
                shadow_dsv,
                shadow_srv,
                hiz,
                cached_dir_shadow: None,
                light_flicker_amp,
                animated_batch_instances,
                animated_batches,
                animated_lights,
            },
            scratch,
            ssr,
            water_caustics,
            shaders,
            native,
            gtao,
            omni_shadows,
            post,
            vfx,
            stats,
        })
    }

    pub fn transparent_draws(&self) -> usize {
        self.scratch.transparent_draws
    }

    pub fn last_draw_calls(&self) -> usize {
        self.scratch.last_draw_calls
    }

    pub fn set_synthetic_elapsed(&mut self, sec: Option<f32>) {
        self.history.synthetic_elapsed_sec = sec;
    }

    #[expect(
        dead_code,
        reason = "offscreen viewport inspection for renderer verification"
    )]
    pub fn viewport_size(&self) -> (u32, u32) {
        (self.gpu.targets.width, self.gpu.targets.height)
    }

    pub fn present_ui_targets(
        &self,
    ) -> (
        &ID3D11Device,
        &ID3D11DeviceContext,
        &ID3D11RenderTargetView,
        u32,
        u32,
    ) {
        (
            &self.gpu.device,
            &self.gpu.ctx,
            &self.gpu.targets.present_rtv,
            self.gpu.targets.width,
            self.gpu.targets.height,
        )
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let width = width.max(64);
        let height = height.max(64);
        if width == self.gpu.targets.width && height == self.gpu.targets.height {
            return Ok(());
        }
        self.gpu.resize_targets(width, height)?;
        self.gtao.resize(&self.gpu.device, width, height)?;
        self.ssr
            .resize(&self.gpu.device, &self.gpu.ctx, width, height)?;
        self.water_caustics
            .resize(&self.gpu.device, width, height)?;
        self.post.resize(&self.gpu.device, width, height)?;
        self.vfx.resize(&self.gpu.device, width, height)?;
        self.scene_gpu.hiz.invalidate();
        self.history.reset_view();
        Ok(())
    }

    pub fn present(&self, vsync: bool) -> Result<()> {
        self.gpu.present(vsync)
    }

    pub fn finish_gpu(&self) -> Result<()> {
        self.gpu.finish_gpu()
    }

    fn update_local_shadows(
        &mut self,
        camera: &Camera,
        eval_env: &crate::assets::env::EvaluatedEnv,
        dt_sec: f32,
        options: RenderOptions,
    ) -> Result<()> {
        if options.enable_omni_shadows {
            self.omni_shadows.update(
                ShadowScene {
                    lights: &self.scene_gpu.scene_lights,
                    env: eval_env,
                    changes: &self.scene_gpu.shadow_changes,
                    camera: camera.pos,
                    show_furniture: options.show_furniture,
                    hour: options.eorzea_hour,
                    dt: dt_sec,
                    synthetic: self.history.synthetic_elapsed_sec.is_some(),
                },
                &mut ShadowDepthPass {
                    device: &self.gpu.device,
                    ctx: &self.gpu.ctx,
                    shaders: &self.shaders,
                    depth_state: &self.states.ds_shadow_depth,
                    back: &self.states.raster.omni_shadow_back,
                    two_sided: &self.states.raster.omni_shadow_none,
                    projection: &self.scratch.cb_shadow_proj,
                    instances: &self.scratch.cb_instancing,
                    scratch: &mut self.scratch.instance_scratch,
                    batches: &self.scene_gpu.batches,
                    show_furniture: options.show_furniture,
                },
            )?;
        } else {
            self.omni_shadows.suspend();
        }

        Ok(())
    }

    pub fn render(&mut self, camera: &Camera, options: RenderOptions) -> Result<()> {
        let result = self.render_frame(camera, options);
        if result.is_err() {
            // CPU simulation has already advanced. Keep the last completed frame for diagnostics,
            // and reject partially written temporal buffers on the next submission.
            self.history.discard_incomplete_frame();
        }
        result
    }

    fn render_frame(&mut self, camera: &Camera, options: RenderOptions) -> Result<()> {
        let w = self.gpu.targets.width as f32;
        let h = self.gpu.targets.height as f32;
        let aspect = w / h;

        let taa_active = options.enable_taa && (options.debug_mode == 1 || options.debug_mode == 7);
        let jitter_ndc = if taa_active {
            halton_jitter_ndc(self.history.frame_index, w, h)
        } else {
            [0.0, 0.0]
        };

        self.scene_gpu.hiz.try_readback(&self.gpu.ctx);

        let view = camera.view_matrix();
        let proj = camera.projection_matrix_jittered(aspect, jitter_ndc);
        let vp_mat = proj * view;
        let frustum = Frustum::from_view_proj(vp_mat);

        let cam_jumped = self.history.camera_jumped(camera);
        if cam_jumped {
            self.gtao.reset_history();
            self.post.reset_history();
            self.scene_gpu.hiz.invalidate();
        } else if !taa_active {
            self.post.reset_history();
        }
        let use_hiz = options.debug_mode != 7
            && self.scene_gpu.hiz.is_active_for(
                camera.pos,
                camera.forward(),
                options.show_furniture,
            );

        let (prev_view, prev_proj, prev_jitter) = if cam_jumped {
            (view, proj, jitter_ndc)
        } else {
            (
                self.history.prev_view.unwrap_or(view),
                self.history.prev_proj.unwrap_or(proj),
                self.history.prev_jitter,
            )
        };

        let cam_bytes =
            pack_camera_parameter(view, proj, prev_view, prev_proj, jitter_ndc, prev_jitter);
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_camera, &cam_bytes)?;

        let elapsed_sec = self
            .history
            .synthetic_elapsed_sec
            .unwrap_or_else(|| self.history.start_time.elapsed().as_secs_f32());
        let prev_elapsed_for_vel = if cam_jumped {
            elapsed_sec
        } else {
            self.history.prev_elapsed_sec
        };
        let (anim_t, anim_reset_vel) =
            self.history
                .animation_time(elapsed_sec, cam_jumped, options);
        self.scene_gpu
            .update_animated_instances(anim_t, anim_reset_vel, options);
        let dt_sec = (elapsed_sec - self.history.prev_elapsed_sec).clamp(0.001, 0.1);
        let mut pbr_floats = [0.0f32; 20];
        pbr_floats[0] = elapsed_sec;
        pbr_floats[1] = self.history.prev_elapsed_sec;
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_pbr_common,
            cast_slice(&pbr_floats),
        )?;

        let eval_env = self
            .scene_gpu
            .env
            .evaluate_at(options.eorzea_hour, camera.pos);
        let waving_bytes = params::pack_waving_param(
            eval_env.wind_dir_world,
            eval_env.wind_strength,
            options.is_indoor,
            view,
            elapsed_sec,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_waving, &waving_bytes)?;
        let prev_waving = if cam_jumped {
            waving_bytes
        } else {
            self.history.prev_waving_bytes.unwrap_or(waving_bytes)
        };
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_prev_waving, &prev_waving)?;
        let wetness_bytes = params::pack_wetness_param(eval_env.wetness_0, eval_env.wetness_1);
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_wetness, &wetness_bytes)?;

        self.update_local_shadows(camera, &eval_env, dt_sec, options)?;
        let hdr_scale = self
            .post
            .begin_frame_hdr_scale(&self.gpu.ctx, options.enable_auto_exposure);
        let common_bytes = pack_common_parameter_scaled(w, h, 0.0, hdr_scale);
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_common, &common_bytes)?;

        let proj_unjittered = camera.projection_matrix(aspect);
        let cam_vel_mat = if cam_jumped {
            Mat4::IDENTITY
        } else {
            let prev_vp_un =
                self.history.prev_proj_unjittered.unwrap_or(proj_unjittered) * prev_view;
            prev_vp_un * (proj_unjittered * view).inverse()
        };

        let vp = self.gpu.bind_full_viewport();
        self.gpu.bank1_active = false;
        let level_scale = light_level_scale(options.light_level);
        let sky_vis = if self.scene_gpu.territory_id == 0 {
            1.0
        } else {
            sky_visibility_scale(options.light_level)
        };
        if options.enable_vfx {
            self.vfx.update_animated_transforms(
                anim_t,
                options.eorzea_hour,
                options.enable_sgb_anim,
            );
            self.vfx
                .step_simulation(elapsed_sec, camera.pos, options.show_furniture, level_scale);
        }

        let frame = FrameInputs {
            camera,
            frustum: &frustum,
            use_hiz,
            view,
            prev_view,
            proj,
            vp_mat,
            eval_env: &eval_env,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_sec: prev_elapsed_for_vel,
            hdr_scale,
            w,
            h,
            vp: &vp,
            dt_sec,
            cam_vel_mat,
            options,
        };
        self.render_gbuffer_pass(&frame)?;
        let active_occlusion_srv = self.render_viewpos_and_gtao(camera, options)?;
        self.render_directional_shadow_and_lighting(&frame, &active_occlusion_srv)?;
        self.render_local_lights(&frame, &active_occlusion_srv)?;
        self.render_bank1_pass(&frame)?;
        self.render_composite_and_forward(&frame, &active_occlusion_srv)?;
        self.render_post_or_debug(&frame, &active_occlusion_srv)?;

        self.history
            .complete_frame(&frame, proj_unjittered, jitter_ndc, waving_bytes);
        Ok(())
    }
}
