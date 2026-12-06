//! FFXIV 7.58 Direct3D 11 renderer built on `ffxiv-assets` and `ffxiv-scene`.

// Keep the historical `crate::{renderer, scene, assets}` paths of the former single crate
// resolvable.
use crate as renderer;
use ffxiv_assets as assets;
use ffxiv_scene as scene;

pub mod diag;

#[cfg(test)]
mod tests;

use crate::renderer::frame_state::FrameInputs;
pub(crate) mod gpu_context;
pub use self::gpu_cache::SceneAssetPrefetch;
pub use self::gpu_context::PreparedD3dDevice;
use gpu_context::GpuDeviceAndTargets;
pub(crate) mod states;
use states::RenderPipelineStates;
mod frame_state;
use self::frame_state::{FrameClockAndHistory, StaticRenderKey};
mod scene_gpu;
use scene_gpu::SceneGpuData;
mod scratch;
use scratch::PassFrameScratch;
mod animation;
#[cfg(test)]
pub(crate) mod batches;
#[cfg(not(test))]
mod batches;
pub mod camera;
mod cb_ring;
pub mod character;
pub mod culling;
pub mod d3d_helpers;
pub mod dynamic_scene;
mod frame_parallel;
pub mod gpu_cache;
mod gpu_wait;
pub mod gtao;
#[cfg(test)]
pub(crate) mod lighting_passes;
#[cfg(not(test))]
mod lighting_passes;
pub(crate) mod lightshaft;
pub(crate) mod native_passes;
pub mod omni_shadow;
pub mod overlay_context;
mod params;
mod passes;
pub mod posteffect;
mod precipitation;
mod profiler;
mod row_min;
pub mod shaders;
mod sky_pass;
pub mod ssr;
#[cfg(any(test, feature = "test-hooks"))]
pub mod test_hooks;
pub mod types;
pub mod vfx;
pub mod water_caustics;
mod water_occlusion;

pub(crate) use animation::collect_animated_indices_and_tag;
pub(crate) use scene_gpu::load_scene_cubemaps;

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
pub(crate) use d3d_helpers::{dxbc_ps_discard_count, dxbc_ps_output_count, dxbc_ps_uses_discard};
#[cfg(test)]
pub(crate) use native_passes::{build_unit_box_mesh, build_unit_cone_mesh, build_unit_sphere_mesh};
#[cfg(test)]
pub use omni_shadow::{
    MAX_OMNI_SHADOWS, TETRA_HALF_FOV_TAN, compute_plane_skew, compute_shadow_near_far,
    rank_shadow_candidates, should_exclude_self_shadow, step_shadow_fade,
};
#[cfg(test)]
pub use params::{
    LocalLightPackCamera, pack_ambient_param_array, pack_ambient_param_array_multi,
    pack_ambient_param_single, pack_caustics_material_param, pack_decal_parameter,
    pack_fake_specular_param, pack_local_light_param, pack_local_light_param_with_slot,
    pack_water_parameter, pack_water_parameter_dynamic, pack_water_parameter_ex, pack_waving_param,
    pack_wetness_param,
};
pub(crate) use types::PreparedBatch;
#[cfg(any(test, feature = "test-hooks"))]
pub use types::encode_instance_sky_vis;
pub use types::{
    AtmosphereOptions, GlareQuality, GtaoQuality, OutputLutMode, PostFxOptions, RenderOptions,
    RenderStats, SceneFilterOptions, ShadowCascades, ShadowLightLimit, ShadowOptions,
    ShadowResolution, ShadowSoftness, SsrQuality, TextureAnisotropy, decode_ffxiv_gamma,
    encode_ffxiv_gamma, light_level_scale, sky_visibility_scale,
};
#[cfg(test)]
pub use types::{RETAIL_SHADOW_BIAS_PARAM, env_light_level_scale};

use std::time::Instant;

use anyhow::{Context, Result};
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
    Bank1Targets, FrameTargets, RasterizerDescSpec, create_additive_blend_state_hdr,
    create_alpha_blend_state, create_alpha_blend_state_hdr, create_bank1_targets,
    create_black_cube_array_srv, create_blend_state, create_composite_bg_ds,
    create_depth_read_only_ds, create_dir_light_ds, create_disabled_ds, create_dynamic_cb,
    create_frame_targets, create_gbuffer_ds, create_gbuffer_equal_ds, create_local_light_depth_ds,
    create_local_light_ds, create_rasterizer_state, create_shadow_cmp_sampler,
    create_shadow_depth_ds, create_shadow_depth_target, create_simple_sampler,
    create_ssr_merge_blend_state, create_water_surface_ds, update_dynamic_buffer,
};
use self::native_passes::{NativePasses, create_native_passes};
pub use self::profiler::{BatchLoadBreakdown, LoadProfile, LoadReportRow};
use self::profiler::{LoadTimer, PassProfiler, ProfilePass};
use self::types::SHADOW_MAP_SIZE;
use crate::assets::GameAssets;
use crate::assets::env::ZoneEnvironment;
use crate::assets::skeleton::{MAX_SKIN_JOINTS, pack_identity_joint_palette};
use crate::assets::spm::build_shader_type_table;
use crate::renderer::camera::{
    Camera, halton_jitter_ndc, pack_camera_parameter, pack_common_parameter_scaled,
};
use crate::renderer::gpu_cache::{
    GpuCache, SystemTextures, create_2d_srv, create_immutable_buffer,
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
    sky: Option<sky_pass::SkyPass>,
    precipitation: Option<precipitation::PrecipitationPass>,
    native: NativePasses,
    gtao: GtaoPass,
    omni_shadows: OmniShadowBank,
    post: PostEffectPipeline,
    vfx: VfxRenderer,
    gpu_sync: gpu_wait::FrameGpuSync,
    profiler: Option<PassProfiler>,
    pub load_profile: LoadProfile,
    pub stats: RenderStats,
}

#[derive(Clone, Copy)]
pub(crate) struct CachedDirShadowCascade {
    pub shadow_view: Mat4,
    pub shadow_proj: Mat4,
    pub focus: Vec3,
    pub ext: f32,
    pub key_dir: Vec3,
    pub show_furniture: bool,
    pub anim_epoch: u64,
    /// Static epoch the cascade's static layer was copied at (`None`: no static copy).
    pub static_epoch: Option<u64>,
}

pub(crate) struct CachedDirShadow {
    pub cascades: [Option<CachedDirShadowCascade>; types::DIR_SHADOW_CASCADE_COUNT],
}

#[derive(Clone, Copy, Default)]
pub struct RendererConfig<'a> {
    pub enable_dynamic_scene: bool,
    pub window_dpi: Option<u32>,
    pub diag: Option<&'a dyn crate::diag::CoreDiagSink>,
    /// Device created ahead of time (see [`PreparedD3dDevice`]); `None` creates one inline.
    pub prepared_device: Option<&'a PreparedD3dDevice>,
    /// Scene decode started after `Scene::build` (see [`SceneAssetPrefetch`]); `None` reads
    /// materials, shader packages and textures during the batch build.
    pub scene_prefetch: Option<&'a SceneAssetPrefetch>,
}

fn build_initial_render_stats(
    gpu: &GpuCache,
    shaders: &ShaderCache,
    draw_calls: usize,
    triangles: usize,
    has_cubemap: bool,
) -> RenderStats {
    let (vs_count, ps_count) = shaders.shader_stage_counts();
    RenderStats {
        unique_mdls: gpu.models.len(),
        unique_mtrls: gpu.materials.len(),
        unique_texs: gpu.textures.len(),
        total_tex_bytes: gpu.total_tex_bytes,
        shpk_count: shaders.shpk_count(),
        vs_count,
        ps_count,
        skipped_materials: gpu.skipped_materials.len(),
        draw_calls,
        triangles,
        has_cubemap,
    }
}

impl Renderer {
    pub fn new(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        assets: &mut GameAssets,
        scene: &Scene,
    ) -> Result<Self> {
        Self::new_with_config(
            hwnd,
            width,
            height,
            assets,
            scene,
            RendererConfig::default(),
        )
    }

    pub fn new_interactive(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        assets: &mut GameAssets,
        scene: &Scene,
    ) -> Result<Self> {
        Self::new_with_config(
            hwnd,
            width,
            height,
            assets,
            scene,
            RendererConfig {
                enable_dynamic_scene: true,
                ..Default::default()
            },
        )
    }

    pub fn new_with_config(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        assets: &mut GameAssets,
        scene: &Scene,
        config: RendererConfig<'_>,
    ) -> Result<Self> {
        let enable_dynamic_scene = config.enable_dynamic_scene;
        let noop_diag = crate::diag::NoopDiagSink;
        let diag: &dyn crate::diag::CoreDiagSink = config.diag.unwrap_or(&noop_diag);
        let width = width.max(64);
        let height = height.max(64);
        let mut load_timer = LoadTimer::start();

        let gpu_targets = crate::diag::run_operation(diag, "device_create", || {
            GpuDeviceAndTargets::from_config(hwnd, width, height, &config, diag)
        })?;
        load_timer.profile_mut().gpu_device_ms = load_timer.lap();
        let device = gpu_targets.device.clone();
        let ctx = gpu_targets.ctx.clone();
        let mut shaders =
            crate::diag::run_operation(diag, "shader_initialize", || ShaderCache::new(&device))?;
        load_timer.profile_mut().shaders_hlsl_ms = load_timer.lap();
        let mut gpu = GpuCache::new(&device)?;
        load_timer.profile_mut().gpu_cache_ms = load_timer.lap();

        let native = create_native_passes(&device, assets, &mut shaders)?;
        load_timer.profile_mut().native_passes_ms = load_timer.lap();
        let gtao = GtaoPass::new(&device, assets, width, height)?;
        load_timer.profile_mut().gtao_init_ms = load_timer.lap();
        let post = PostEffectPipeline::new(&device, assets, &scene.env, width, height)?;
        load_timer.profile_mut().post_init_ms = load_timer.lap();

        let states = RenderPipelineStates::new(&device, assets, &mut gpu)?;
        load_timer.profile_mut().states_systex_ms = load_timer.lap();
        let (reflection_srv, reflection_cube_srv, reflection_mapping) = load_scene_cubemaps(
            &device,
            &ctx,
            assets,
            &states.linear_clamp,
            &scene.env.unique_env_map_paths(),
            states.copy_env_location_cs.as_ref(),
        )?;
        load_timer.profile_mut().cubemap_ms = load_timer.lap();

        let has_cubemap = reflection_mapping.has_cubemap();
        let ssr = SsrPipeline::new(&device, assets, width, height)?;
        load_timer.profile_mut().ssr_init_ms = load_timer.lap();
        let water_caustics = WaterCausticsPipeline::new(&device, assets)?;
        load_timer.profile_mut().caustics_init_ms = load_timer.lap();

        let (shadow_dsvs, shadow_srv) = create_shadow_depth_target(&device, SHADOW_MAP_SIZE)?;
        let mut initial_meta = Vec::new();
        let mut build = self::batches::build_prepared_batches(
            &device,
            assets,
            &mut shaders,
            &mut gpu,
            scene,
            self::batches::BatchBuildInputs {
                water_vs: (
                    &ssr.water_refl_vs_bytecode,
                    water_caustics.prism_vs_bytecode(),
                ),
                scene_prefetch: config.scene_prefetch,
                meta_out: enable_dynamic_scene.then_some(&mut initial_meta),
            },
        )?;
        let (animated_batch_instances, animated_batches, animated_lights) =
            collect_animated_indices_and_tag(&mut build.batches, &scene.point_lights);
        load_timer.profile_mut().batches_ms = load_timer.lap();
        load_timer.profile_mut().batches = build.timings;
        let (batches, total_triangles) = (build.batches, build.total_triangles);

        let light_gobo_srvs = scene_gpu::load_light_gobos(&device, assets, &mut gpu, scene);
        let light_flicker_amp = scene_gpu::light_flicker_amplitudes(scene);
        load_timer.profile_mut().light_gobos_ms = load_timer.lap();
        gpu.adopt_prefetched_apricot(config.scene_prefetch);
        let mut vfx = VfxRenderer::new(
            &device,
            assets,
            &mut gpu,
            &scene.vfx_instances,
            width,
            height,
        )?;
        load_timer.profile_mut().vfx_prep_ms = load_timer.lap();

        let draw_calls: usize = batches.iter().map(|b| b.instances.len().div_ceil(33)).sum();
        let stats =
            build_initial_render_stats(&gpu, &shaders, draw_calls, total_triangles, has_cubemap);

        let (light_alive, dynamic_scene) = if enable_dynamic_scene {
            let rt = dynamic_scene::DynamicSceneRuntime::from_initial_scene(
                gpu,
                scene,
                &batches,
                initial_meta,
                &mut vfx,
            );
            (vec![true; scene.point_lights.len()], Some(rt))
        } else {
            (Vec::new(), None)
        };

        let hiz = HiZOcclusion::new(&device)?;
        let omni_shadows = OmniShadowBank::new(states.sys_tex.omni_shadow_index_cube.clone());

        let scratch = PassFrameScratch::new(&device, draw_calls)?;
        let gpu_sync = gpu_wait::FrameGpuSync::new(&device, &ctx);
        load_timer.profile_mut().hiz_scratch_ms = load_timer.lap();
        let load_profile = load_timer.finish();
        load_profile.log_initialization(&stats);
        Self {
            gpu: gpu_targets,
            states,
            history: FrameClockAndHistory::new(),
            scene_gpu: SceneGpuData {
                shadow_changes: ShadowChanges::default(),
                last_sgb_anim_eval: None,
                anim_motion_epoch: 0,
                dir_shadow_anim_epoch: 0,
                dir_shadow_static_epoch: 0,
                batches,
                scene_lights: scene.point_lights.clone(),
                light_alive,
                light_gobo_srvs,
                env: scene.env.clone(),
                default_weather_id: scene.env.active.weather_id,
                weather_catalog: scene.weather_catalog.clone(),
                has_cubemap,
                has_chara_stencil: false,
                bounds_min: scene.bounds_min,
                bounds_max: scene.bounds_max,
                territory_id: scene.territory_id,
                reflection_srv,
                reflection_cube_srv,
                reflection_mapping,
                shadow_dsvs,
                shadow_srv,
                shadow_map_size: SHADOW_MAP_SIZE,
                hiz,
                cached_dir_shadow: None,
                light_flicker_amp,
                animated_batch_instances,
                animated_batches,
                animated_lights,
                dynamic_scene,
                characters: None,
            },
            scratch,
            ssr,
            water_caustics,
            shaders,
            sky: None,
            precipitation: None,
            native,
            gtao,
            omni_shadows,
            post,
            vfx,
            gpu_sync,
            profiler: None,
            load_profile,
            stats,
        }
        .finish_initial_characters(assets, &scene.characters)
    }

    fn finish_initial_characters(
        self,
        assets: &mut GameAssets,
        specs: &[crate::scene::character::CharacterSpawnSpec],
    ) -> Result<Self> {
        let started = std::time::Instant::now();
        let mut renderer = self.spawn_initial_characters(assets, specs)?;
        renderer.sync_dynamic_scene_initial_characters();
        renderer.load_profile.characters_init_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(renderer)
    }

    pub fn transparent_draws(&self) -> usize {
        self.scratch.transparent_draws
    }

    pub fn decal_stats(&self) -> vfx::decal_budget::DecalFrameStats {
        self.vfx.decal_stats()
    }

    pub fn last_draw_calls(&self) -> usize {
        self.scratch.last_draw_calls
    }

    pub fn is_indoor_housing(&self) -> bool {
        self.scene_gpu.env.is_indoor_housing
    }

    pub fn default_weather_id(&self) -> u16 {
        self.scene_gpu.default_weather_id
    }

    pub fn weather_catalog(&self) -> &crate::assets::env::WeatherCatalog {
        &self.scene_gpu.weather_catalog
    }

    pub fn set_synthetic_elapsed(&mut self, sec: Option<f32>) {
        self.history.synthetic_elapsed_sec = sec;
    }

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
        self.scratch.depth_prev_swap_pending = false;
        self.gtao.resize(&self.gpu.device, width, height)?;
        self.ssr.resize(&self.gpu.device, width, height)?;
        self.water_caustics.resize(width, height);
        self.post.resize(&self.gpu.device, width, height)?;
        self.vfx.resize(width, height);
        self.scene_gpu.hiz.invalidate();
        self.history.reset_view();
        Ok(())
    }

    pub fn present(&self, vsync: bool) -> Result<()> {
        self.gpu.present(vsync)
    }

    pub fn wait_for_frame_latency(&self) {
        self.gpu.wait_for_frame_latency();
    }

    pub fn mark_static_dirty(&mut self) {
        self.history.reset_convergence();
    }

    pub fn needs_continuous_redraw(&self, options: &RenderOptions) -> bool {
        if self.history.frame_index < 2
            || self.character_count() > 0
            || self.omni_shadows.has_pending_refresh_or_fades()
            || self.history.last_frame_had_water
        {
            return true;
        }
        if options.scene.enable_sgb_anim
            && (!self.scene_gpu.animated_batch_instances.is_empty()
                || !self.scene_gpu.animated_lights.is_empty())
        {
            return true;
        }
        if options.scene.enable_light_flicker
            && self.scene_gpu.light_flicker_amp.iter().any(|&a| a > 0.0)
        {
            return true;
        }
        if options.scene.enable_vfx && self.vfx.emitter_count > 0 {
            return true;
        }
        if self.history.last_frame_precipitating {
            return true;
        }
        let taa_converging = options.postfx.enable_taa
            && (options.scene.debug_mode == 1 || options.scene.debug_mode == 7)
            && self.history.converged_static_frames < 16;
        let exposure_converging = options.postfx.enable_auto_exposure
            && options.scene.debug_mode == 1
            && self.history.converged_static_frames < 90;
        taa_converging || exposure_converging
    }

    pub fn finish_gpu(&self) -> Result<()> {
        if !self.gpu_sync.try_wait(&self.gpu.device, &self.gpu.ctx)? {
            self.gpu.finish_gpu()?;
        }
        Ok(())
    }

    pub fn enable_pass_profiler(&mut self) -> Result<()> {
        if self.profiler.is_none() {
            self.profiler = Some(PassProfiler::new(&self.gpu.device)?);
        }
        Ok(())
    }

    pub fn reset_profiler_stats(&mut self) {
        if let Some(p) = &mut self.profiler {
            p.reset_stats();
        }
    }

    pub fn resolve_profiler_frame(&mut self) -> Result<()> {
        if let Some(p) = &mut self.profiler {
            p.resolve_frame(&self.gpu.device, &self.gpu.ctx)?;
        }
        Ok(())
    }

    pub fn print_profiler_report(&self) {
        if let Some(p) = &self.profiler {
            p.print_report(self.gpu.targets.width, self.gpu.targets.height);
        }
    }

    fn profile_begin(&mut self, pass: ProfilePass) {
        if let Some(p) = &mut self.profiler {
            p.begin_pass(&self.gpu.ctx, pass);
        }
    }

    fn profile_end(&mut self, pass: ProfilePass) {
        if let Some(p) = &mut self.profiler {
            p.end_pass(&self.gpu.ctx, pass);
        }
    }

    fn sync_texture_anisotropy(&mut self, target: TextureAnisotropy) -> Result<()> {
        self.states.apply_texture_anisotropy(
            &self.gpu.device,
            &mut self.scene_gpu.batches,
            self.scene_gpu.dynamic_scene.as_mut(),
            target,
        )
    }

    fn update_local_shadows(
        &mut self,
        camera: &Camera,
        eval_env: &crate::assets::env::EvaluatedEnv,
        dt_sec: f32,
        options: RenderOptions,
    ) -> Result<()> {
        if options.shadow.omni_enabled {
            self.omni_shadows.set_quality(
                options.shadow.softness,
                options.shadow.resolution,
                options.shadow.light_limit.max_dynamic_shadows(),
            );
            self.omni_shadows.update(
                ShadowScene {
                    lights: &self.scene_gpu.scene_lights,
                    env: eval_env,
                    changes: &self.scene_gpu.shadow_changes,
                    camera: camera.pos,
                    show_furniture: options.scene.show_furniture,
                    hour: options.atmosphere.eorzea_hour,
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
                    characters: self.scene_gpu.characters.as_mut(),
                    show_furniture: options.scene.show_furniture,
                    animated_batches: &self.scene_gpu.animated_batches,
                    dynamic_scene: self.scene_gpu.dynamic_scene.as_ref(),
                    dynamic_casters: None,
                    ring: &mut self.scratch.shadow_caster_ring,
                    ring_draws: &mut self.scratch.shadow_caster_draws,
                    casters: &mut self.scratch.omni_casters,
                },
            )?;
        } else {
            self.omni_shadows.suspend();
        }
        self.scene_gpu.shadow_changes.clear();

        Ok(())
    }

    pub fn sync_active_weather(&mut self, weather_id: u16) {
        if weather_id != 0
            && weather_id != self.scene_gpu.env.active.weather_id
            && self.scene_gpu.env.select_weather(weather_id)
        {
            self.post.reset_history();
            self.history.prev_waving_bytes = None;
            self.history.reset_convergence();
        }
    }

    pub fn render(&mut self, camera: &Camera, options: RenderOptions) -> Result<()> {
        if let Some(p) = &mut self.profiler {
            p.begin_frame(&self.gpu.ctx);
        }
        let result = self.render_frame(camera, options);
        if result.is_err() {
            if let Some(p) = &mut self.profiler {
                p.abort_frame(&self.gpu.ctx);
            }
            // CPU simulation has already advanced. Keep the last completed frame for diagnostics,
            // and reject partially written temporal buffers on the next submission.
            self.history.discard_incomplete_frame();
        } else if let Some(p) = &mut self.profiler {
            p.end_frame(&self.gpu.ctx);
        }
        result
    }

    fn render_passes(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        self.vfx.prepare_decal_frame(
            vfx::DecalView {
                camera_pos: frame.camera.pos,
                frustum: frame.frustum,
                hiz: frame.use_hiz.then_some(&self.scene_gpu.hiz),
                level_scale: frame.level_scale,
                elapsed_sec: frame.elapsed_sec,
                show_furniture: frame.options.scene.show_furniture,
            },
            frame.options.scene.enable_vfx && !frame.options.scene.legacy_vfx_hlsl,
        );
        self.render_gbuffer_pass(frame)?;
        let has_water = self.has_visible_forward_batches(
            frame.frustum,
            frame.camera.pos,
            frame.use_hiz,
            frame.options.scene.show_furniture,
            "water",
        );
        let active_occlusion_srv =
            self.render_viewpos_and_gtao(frame.camera, frame.options, has_water)?;
        self.profile_begin(ProfilePass::DirShadowLight);
        self.render_directional_shadow_and_lighting(frame, &active_occlusion_srv)?;
        self.profile_end(ProfilePass::DirShadowLight);
        self.profile_begin(ProfilePass::LocalLights);
        self.render_local_lights(frame, &active_occlusion_srv)?;
        self.profile_end(ProfilePass::LocalLights);
        self.profile_begin(ProfilePass::Bank1Water);
        self.render_bank1_pass(frame, has_water)?;
        self.profile_end(ProfilePass::Bank1Water);
        self.render_composite_and_forward(frame, &active_occlusion_srv, has_water)?;
        self.render_post_or_debug(frame, &active_occlusion_srv)?;
        self.history.last_frame_had_water = has_water;
        Ok(())
    }

    fn prepare_frame_animations(
        &mut self,
        cam_jumped: bool,
        options: RenderOptions,
    ) -> Result<(f32, f32, f32, f32, RenderOptions)> {
        let elapsed_sec = self.history.elapsed_seconds();
        let prev_elapsed_for_vel = if cam_jumped {
            elapsed_sec
        } else {
            self.history.prev_elapsed_sec
        };
        let (anim_t, anim_reset_vel) =
            self.history
                .animation_time(elapsed_sec, cam_jumped, options);
        self.sync_active_weather(options.atmosphere.weather_id);
        self.scene_gpu.update_animated_instances(
            anim_t,
            anim_reset_vel,
            options,
            &mut self.scratch.anim,
        );
        if self.scene_gpu.characters.is_some() {
            self.evaluate_character_poses(anim_t, anim_reset_vel);
        }
        let dt_sec = (elapsed_sec - self.history.prev_elapsed_sec).clamp(0.001, 0.1);
        let prev_t = self.history.prev_elapsed_sec;
        self.scratch
            .update_pbr_time(&self.gpu.ctx, elapsed_sec, prev_t, options)?;
        let options = RenderOptions {
            atmosphere: AtmosphereOptions {
                is_indoor: resolve_effective_is_indoor(
                    self.scene_gpu.env.is_indoor_housing,
                    options.atmosphere.is_indoor,
                ),
                ..options.atmosphere
            },
            ..options
        };
        Ok((elapsed_sec, prev_elapsed_for_vel, anim_t, dt_sec, options))
    }

    fn render_frame(&mut self, camera: &Camera, options: RenderOptions) -> Result<()> {
        self.profile_begin(ProfilePass::FramePrep);
        self.sync_texture_anisotropy(options.scene.texture_anisotropy)?;
        let w = self.gpu.targets.width as f32;
        let h = self.gpu.targets.height as f32;
        let aspect = w / h;

        let taa_active = options.postfx.enable_taa
            && (options.scene.debug_mode == 1 || options.scene.debug_mode == 7);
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
        let use_hiz = options.scene.debug_mode != 7
            && self.scene_gpu.hiz.is_active_for(
                camera.pos,
                camera.forward(),
                options.scene.show_furniture,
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

        let (elapsed_sec, prev_elapsed_for_vel, anim_t, dt_sec, options) =
            self.prepare_frame_animations(cam_jumped, options)?;
        let is_indoor_housing = self.scene_gpu.env.is_indoor_housing;

        let eval_env = self
            .scene_gpu
            .env
            .evaluate_at(options.atmosphere.eorzea_hour, camera.pos);
        self.history.last_frame_precipitating = !options.atmosphere.is_indoor
            && (eval_env.rain_density > 1e-3 || eval_env.snow_density > 1e-3);
        let previous_waving = if cam_jumped {
            None
        } else {
            self.history.prev_waving_bytes
        };
        let waving_bytes = self.scratch.update_environment_buffers(
            &self.gpu.ctx,
            &eval_env,
            options,
            view,
            elapsed_sec,
            previous_waving,
        )?;

        self.profile_end(ProfilePass::FramePrep);
        self.profile_begin(ProfilePass::OmniShadow);
        self.update_local_shadows(camera, &eval_env, dt_sec, options)?;
        self.profile_end(ProfilePass::OmniShadow);
        self.profile_begin(ProfilePass::VfxSim);
        let hdr_scale = self.post.begin_frame_hdr_scale(
            &self.gpu.ctx,
            options.postfx.enable_auto_exposure,
            self.history.synthetic_elapsed_sec.is_some(),
        );
        let common_bytes = pack_common_parameter_scaled(
            w,
            h,
            0.0,
            hdr_scale,
            crate::assets::env::normalized_glare(eval_env.glare_inputs),
        );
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
        self.scratch.water_visible.invalidate();
        let (level_scale, sky_vis) = resolve_scene_light_scales(
            is_indoor_housing,
            self.scene_gpu.territory_id,
            options.atmosphere.light_level,
        );
        if options.scene.enable_vfx {
            self.vfx.update_animated_transforms(
                anim_t,
                options.atmosphere.eorzea_hour,
                options.scene.enable_sgb_anim,
            );
            self.vfx.step_simulation(
                elapsed_sec,
                camera.pos,
                options.scene.show_furniture,
                level_scale,
            );
        }
        self.profile_end(ProfilePass::VfxSim);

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
        self.render_passes(&frame)?;

        self.history
            .complete_frame(&frame, proj_unjittered, jitter_ndc, waving_bytes);
        self.record_static_convergence(camera, options);
        Ok(())
    }

    fn record_static_convergence(&mut self, camera: &Camera, options: RenderOptions) {
        let static_key = StaticRenderKey::capture(
            camera,
            options,
            self.gpu.targets.width,
            self.gpu.targets.height,
            self.scene_gpu.anim_motion_epoch,
            self.scene_gpu.batches.len(),
            self.stats.draw_calls,
        );
        self.history.record_static_frame(static_key);
    }
}

pub(crate) fn resolve_effective_is_indoor(
    is_indoor_housing: bool,
    options_is_indoor: bool,
) -> bool {
    is_indoor_housing && options_is_indoor
}

pub(crate) fn resolve_scene_light_scales(
    is_indoor_housing: bool,
    territory_id: u16,
    light_level: u8,
) -> (f32, f32) {
    if !is_indoor_housing {
        return (1.0, 1.0);
    }
    let level_scale = light_level_scale(light_level);
    let sky_vis = if territory_id == 0 {
        1.0
    } else {
        sky_visibility_scale(light_level)
    };
    (level_scale, sky_vis)
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn outdoor_scene_forces_full_light_level_and_sky_vis() {
        for territory_id in [0u16, 339, 340, 641, 979] {
            for light_level in 0u8..=6 {
                let (level_scale, sky_vis) =
                    resolve_scene_light_scales(false, territory_id, light_level);
                assert_eq!(
                    level_scale, 1.0,
                    "outdoor territory {territory_id} light_level {light_level} must not dim"
                );
                assert_eq!(
                    sky_vis, 1.0,
                    "outdoor territory {territory_id} light_level {light_level} must keep sky_vis=1.0"
                );
            }
        }
        assert!(!resolve_effective_is_indoor(false, true));
        assert!(!resolve_effective_is_indoor(false, false));
    }

    #[test]
    fn indoor_scene_respects_light_level_and_is_indoor() {
        let (lvl0, vis0) = resolve_scene_light_scales(true, 1251, 0);
        let (lvl3, vis3) = resolve_scene_light_scales(true, 1251, 3);
        let (lvl5, vis5) = resolve_scene_light_scales(true, 1251, 5);
        assert_eq!(lvl0, 1.0);
        assert_eq!(vis0, 1.0);
        assert!((lvl3 - 0.4).abs() < 1e-6);
        assert!((vis3 - 0.4).abs() < 1e-6);
        assert_eq!(lvl5, 0.0);
        assert!((vis5 - 0.01).abs() < 1e-6);
        assert_eq!(resolve_scene_light_scales(true, 0, 5), (0.0, 1.0));
        assert!(resolve_effective_is_indoor(true, true));
        assert!(!resolve_effective_is_indoor(true, false));
    }

    #[test]
    fn outdoor_midday_env_has_clear_daylight_sun_and_ambient() {
        let env = ZoneEnvironment {
            is_indoor_housing: false,
            ..ZoneEnvironment::default()
        };
        let eval = env.evaluate(12.0);
        assert!(eval.is_day);
        assert!(eval.sun_dir.y > 0.5, "midday sun should be high in the sky");
        assert!(
            eval.dir_light_color_sq.iter().all(|&c| c > 0.25),
            "midday sun diffuse should be bright: {:?}",
            eval.dir_light_color_sq
        );
        assert!(
            eval.amb_sh_r[3] > 0.1 && eval.amb_sh_g[3] > 0.1 && eval.amb_sh_b[3] > 0.1,
            "ambient SH L0 fill should be positive"
        );
    }
}
