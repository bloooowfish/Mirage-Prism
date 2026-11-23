mod batches;
pub mod camera;
pub mod culling;
mod d3d_helpers;
pub mod gpu_cache;
pub mod gtao;
mod lighting_passes;
pub(crate) mod native_passes;
mod params;
mod passes;
pub mod omni_shadow;
pub mod posteffect;
pub mod shaders;
pub mod ssr;
mod types;
pub mod vfx;
pub mod water_caustics;

#[cfg(test)]
pub(crate) use types::encode_instance_sky_vis;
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
pub use crate::renderer::vfx::native_apricot::{
    APRICOT_PASS_0, APRICOT_SAMPLER_DOF_LUT, APRICOT_SAMPLER_TONEMAP, APRICOT_SHPK_PATHS,
};
#[cfg(test)]
pub(crate) use crate::renderer::vfx::eval_fresnel_params;
#[cfg(test)]
pub use types::{RETAIL_SHADOW_BIAS_PARAM, env_light_level_scale};
pub(crate) use types::PreparedBatch;
pub use types::{
    GtaoQuality, OutputLutMode, RenderOptions, RenderStats, SsrQuality, light_level_scale,
    sky_visibility_scale,
};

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
    create_blend_state, create_composite_bg_ds, create_composite_chara_ds, create_depth_read_only_ds,
    create_dir_light_ds, create_disabled_ds, create_dynamic_cb, create_frame_targets,
    create_gbuffer_ds, create_gbuffer_equal_ds, create_local_light_depth_ds, create_local_light_ds,
    create_rasterizer_state, create_shadow_cmp_sampler, create_shadow_depth_ds,
    create_shadow_depth_target, create_simple_sampler, create_ssr_merge_blend_state,
    create_water_surface_ds, update_dynamic_buffer,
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
use crate::renderer::omni_shadow::OmniShadowBank;
use crate::renderer::posteffect::PostEffectPipeline;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::ssr::SsrPipeline;
use crate::renderer::vfx::VfxRenderer;
use crate::renderer::water_caustics::WaterCausticsPipeline;
use crate::scene::{AnimEvalContext, Scene, SceneLight, SceneLightShape, eval_anim_chain};

pub struct Renderer {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap_chain: Option<IDXGISwapChain>,
    targets: FrameTargets,
    bank1: Bank1Targets,
    bank1_active: bool,
    ssr: SsrPipeline,
    water_caustics: WaterCausticsPipeline,
    shaders: ShaderCache,
    native: NativePasses,
    gtao: GtaoPass,
    omni_shadows: OmniShadowBank,
    omni_baked_furniture_state: Option<bool>,
    post: PostEffectPipeline,
    vfx: VfxRenderer,
    batches: Vec<PreparedBatch>,
    scene_lights: Vec<SceneLight>,
    light_gobo_srvs: Vec<Option<ID3D11ShaderResourceView>>,
    env: ZoneEnvironment,
    has_cubemap: bool,
    bounds_min: Vec3,
    bounds_max: Vec3,
    territory_id: u16,
    pub stats: RenderStats,

    // Static global resources
    spm_srv: ID3D11ShaderResourceView,
    srv_joint_identity: ID3D11ShaderResourceView,
    dummy_occlusion_srv: ID3D11ShaderResourceView,
    sss_zero_srv: ID3D11ShaderResourceView,
    reflection_srv: ID3D11ShaderResourceView,
    reflection_cube_srv: ID3D11ShaderResourceView,
    sys_tex: SystemTextures,
    attenuation_lut_srv: ID3D11ShaderResourceView,
    white_1x1_srv: ID3D11ShaderResourceView,
    dummy_vb_white: ID3D11Buffer,
    dummy_vb_zero: ID3D11Buffer,

    // Shadow map resources
    shadow_dsv: ID3D11DepthStencilView,
    shadow_srv: ID3D11ShaderResourceView,
    shadow_cmp_sampler: ID3D11SamplerState,

    // Samplers
    point_clamp: ID3D11SamplerState,
    point_wrap: ID3D11SamplerState,
    linear_clamp: ID3D11SamplerState,
    linear_wrap: ID3D11SamplerState,

    // Constant buffers
    cb_common: ID3D11Buffer,
    cb_camera: ID3D11Buffer,
    cb_instancing: ID3D11Buffer,
    cb_prev_instancing: ID3D11Buffer,
    cb_pbr_common: ID3D11Buffer,
    cb_pbr_zero: ID3D11Buffer,
    cb_wetness: ID3D11Buffer,
    cb_waving: ID3D11Buffer,
    cb_prev_waving: ID3D11Buffer,
    cb_decal: ID3D11Buffer,
    cb_dir_light: ID3D11Buffer,
    cb_dir_draw_zero: ID3D11Buffer,
    cb_light_draw_semi: ID3D11Buffer,
    cb_fake_specular: ID3D11Buffer,
    cb_dir_shadow: ID3D11Buffer,
    cb_cloud_zero: ID3D11Buffer,
    cb_shadow_proj: ID3D11Buffer,
    cb_shadow_bias: ID3D11Buffer,
    cb_omni_shadow: ID3D11Buffer,
    cb_ambient_array: ID3D11Buffer,
    cb_ambient_single: ID3D11Buffer,
    cb_ambient_extra_water: ID3D11Buffer,
    cb_bg_ambient: ID3D11Buffer,
    cb_water: ID3D11Buffer,
    cb_lightshaft_param: ID3D11Buffer,
    cb_lightshaft_inst: ID3D11Buffer,
    cb_present: ID3D11Buffer,

    // Pipeline states
    rs_cull_back: ID3D11RasterizerState,
    rs_cull_front: ID3D11RasterizerState,
    rs_cull_back_scissor: ID3D11RasterizerState,
    rs_cull_front_scissor: ID3D11RasterizerState,
    rs_cull_none: ID3D11RasterizerState,
    rs_wireframe: ID3D11RasterizerState,
    rs_shadow_back: ID3D11RasterizerState,
    rs_shadow_none: ID3D11RasterizerState,
    rs_omni_shadow_back: ID3D11RasterizerState,
    rs_omni_shadow_none: ID3D11RasterizerState,
    bs_opaque: ID3D11BlendState,
    bs_additive: ID3D11BlendState,
    bs_additive_hdr: ID3D11BlendState,
    bs_alpha: ID3D11BlendState,
    bs_alpha_hdr: ID3D11BlendState,
    bs_ssr_merge: ID3D11BlendState,
    ds_gbuffer: ID3D11DepthStencilState,
    ds_gbuffer_equal: ID3D11DepthStencilState,
    ds_disabled: ID3D11DepthStencilState,
    ds_shadow_depth: ID3D11DepthStencilState,
    ds_dir_light: ID3D11DepthStencilState,
    ds_local_light: ID3D11DepthStencilState,
    ds_local_light_front: ID3D11DepthStencilState,
    ds_local_light_back: ID3D11DepthStencilState,
    ds_composite_bg: ID3D11DepthStencilState,
    ds_composite_chara: ID3D11DepthStencilState,
    ds_depth_read_only: ID3D11DepthStencilState,
    ds_water_surface: ID3D11DepthStencilState,
    frame_query: ID3D11Query,

    // Culling & shadow caching
    hiz: HiZOcclusion,
    cached_dir_shadow: Option<CachedDirShadow>,

    // Temporal / timing state
    prev_view: Option<Mat4>,
    prev_proj: Option<Mat4>,
    prev_proj_unjittered: Option<Mat4>,
    prev_jitter: [f32; 2],
    prev_waving_bytes: Option<[u8; 48]>,
    prev_cam_pos: Vec3,
    prev_cam_forward: Vec3,
    frame_index: u32,
    start_time: Instant,
    synthetic_elapsed_sec: Option<f32>,
    prev_elapsed_sec: f32,
    anim_time_sec: f32,
    last_wall_elapsed_sec: Option<f32>,
    prev_enable_sgb_anim: bool,
    anim_motion_epoch: u64,
    last_omni_anim_epoch: u64,
    last_plane_shadow_hour: Option<f32>,
    last_sgb_anim_eval: Option<(bool, f32, f32)>,
    light_flicker_amp: Vec<f32>,
    animated_batch_instances: Vec<(usize, usize)>,
    animated_batches: Vec<usize>,
    animated_lights: Vec<usize>,

    // Staging CPU scratch to minimize allocs per frame
    instance_scratch: Vec<f32>,
    prev_instance_scratch: Vec<f32>,
    active_indices_scratch: Vec<usize>,
    visible_inst_pool: Vec<usize>,
    visible_prepass_spans: Vec<VisibleBatchSpan>,
    visible_discard_spans: Vec<VisibleBatchSpan>,
    last_draw_calls: usize,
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
    #[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn new(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        assets: &mut GameAssets,
        scene: &Scene,
    ) -> Result<Self> {
        let width = width.max(64);
        let height = height.max(64);

        let mut device = None;
        let mut ctx = None;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .context("D3D11CreateDevice failed")?;
        }
        let device = device.ok_or_else(|| anyhow!("D3D11 device was null"))?;
        let ctx = ctx.ok_or_else(|| anyhow!("D3D11 immediate context was null"))?;

        let swap_chain = if let Some(hwnd) = hwnd {
            let dxgi_dev: IDXGIDevice = device.cast()?;
            let adapter: IDXGIAdapter = unsafe { dxgi_dev.GetAdapter()? };
            let factory: IDXGIFactory = unsafe { adapter.GetParent()? };
            let sc_desc = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC {
                    Width: width,
                    Height: height,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    ..Default::default()
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                OutputWindow: hwnd,
                Windowed: true.into(),
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                Flags: 0,
            };
            let mut sc = None;
            unsafe {
                factory
                    .CreateSwapChain(&device, &sc_desc, &mut sc)
                    .ok()
                    .context("CreateSwapChain failed")?;
            }
            Some(sc.ok_or_else(|| anyhow!("SwapChain returned null"))?)
        } else {
            None
        };

        let targets = create_frame_targets(&device, swap_chain.as_ref(), width, height)?;

        let mut shaders = ShaderCache::new(&device)?;
        let mut gpu = GpuCache::new(&device)?;

        let native = create_native_passes(&device, assets, &mut shaders)?;
        let gtao = GtaoPass::new(&device, assets, width, height)?;
        let post = PostEffectPipeline::new(&device, assets, &scene.env, width, height)?;

        // Build 32 KiB retail SPM table
        let common_spm = assets.read_bytes("common/graphics/common_shader_param.spm")?;
        let chara_spm = assets.read_bytes("common/graphics/chara_shader_param.spm")?;
        let bg_spm = assets.read_bytes("common/graphics/bg_shader_param.spm")?;
        let spm_table = build_shader_type_table(&common_spm, &chara_spm, &bg_spm)?;
        let spm_buf = create_immutable_buffer(
            &device,
            &spm_table,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            128,
        )?;
        let mut spm_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
            ..Default::default()
        };
        spm_srv_desc.Anonymous.Buffer.Anonymous2.NumElements = 256;
        let mut spm_srv = None;
        unsafe {
            device.CreateShaderResourceView(&spm_buf, Some(&spm_srv_desc), Some(&mut spm_srv))?;
        }
        let spm_srv = spm_srv.unwrap();

        let joint_identity_data = pack_identity_joint_palette(MAX_SKIN_JOINTS);
        let joint_buf = create_immutable_buffer(
            &device,
            cast_slice(&joint_identity_data),
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            48,
        )?;
        let mut joint_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
            ..Default::default()
        };
        joint_srv_desc.Anonymous.Buffer.Anonymous2.NumElements = joint_identity_data.len() as u32;
        let mut srv_joint_identity = None;
        unsafe {
            device.CreateShaderResourceView(
                &joint_buf,
                Some(&joint_srv_desc),
                Some(&mut srv_joint_identity),
            )?;
        }
        let srv_joint_identity = srv_joint_identity.unwrap();

        let occlusion_bytes = [0xFFu8, 0xFF, 0xFF, 0x00].repeat(16);
        let dummy_occlusion_srv = create_2d_srv(
            &device,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            4,
            4,
            &[D3D11_SUBRESOURCE_DATA {
                pSysMem: occlusion_bytes.as_ptr().cast(),
                SysMemPitch: 16,
                SysMemSlicePitch: 0,
            }],
        )?;

        let sss_zero = [0.0f32; 4];
        let sss_zero_srv = create_2d_srv(
            &device,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            1,
            1,
            &[D3D11_SUBRESOURCE_DATA {
                pSysMem: sss_zero.as_ptr().cast(),
                SysMemPitch: 16,
                SysMemSlicePitch: 0,
            }],
        )?;

        let white_bytes = [255u8; 4];
        let white_1x1_srv = create_2d_srv(
            &device,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            1,
            1,
            &[D3D11_SUBRESOURCE_DATA {
                pSysMem: white_bytes.as_ptr().cast(),
                SysMemPitch: 4,
                SysMemSlicePitch: 0,
            }],
        )?;

        let point_clamp = create_simple_sampler(
            &device,
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_TEXTURE_ADDRESS_CLAMP,
        )?;
        let point_wrap = create_simple_sampler(
            &device,
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_TEXTURE_ADDRESS_WRAP,
        )?;
        let linear_clamp = create_simple_sampler(
            &device,
            D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            D3D11_TEXTURE_ADDRESS_CLAMP,
        )?;
        let linear_wrap = create_simple_sampler(
            &device,
            D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            D3D11_TEXTURE_ADDRESS_WRAP,
        )?;

        let cube_paths = scene.env.unique_env_map_paths();
        let (reflection_srv, reflection_cube_srv, has_cubemap) = match load_multi_cubemap_array_srv(
            &device,
            &ctx,
            assets,
            &linear_clamp,
            &cube_paths,
        ) {
            Ok((arr_srv, cube_srv, count)) => (arr_srv, cube_srv, count > 0),
            Err(err) => {
                eprintln!("[renderer] warning: cubemap load failed ({cube_paths:?}): {err:#}");
                let (arr_srv, cube_srv) = create_black_cube_array_srv(&device)?;
                (arr_srv, cube_srv, false)
            }
        };

        let sys_tex = SystemTextures::load(&device, assets, &mut gpu)?;
        let bank1 = create_bank1_targets(&device, width, height)?;
        let ssr = SsrPipeline::new(&device, &ctx, assets, width, height)?;
        let water_caustics = WaterCausticsPipeline::new(&device, assets, width, height)?;

        let attenuation_lut_srv =
            gpu.get_or_load_texture(&device, assets, "common/graphics/texture/-attenuation.tex")?;

        let (shadow_dsv, shadow_srv) = create_shadow_depth_target(&device, SHADOW_MAP_SIZE)?;
        let shadow_cmp_sampler = create_shadow_cmp_sampler(&device)?;

        let dummy_vb_white = create_immutable_buffer(
            &device,
            cast_slice(&[1.0f32, 1.0, 1.0, 1.0]),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;
        let dummy_vb_zero = create_immutable_buffer(
            &device,
            cast_slice(&[0.0f32, 0.0, 0.0, 1.0]),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let cb_common = create_dynamic_cb(&device, 64)?;
        let cb_camera = create_dynamic_cb(&device, 944)?;
        let cb_instancing = create_dynamic_cb(&device, 3168)?;
        let cb_prev_instancing = create_dynamic_cb(&device, 2112)?;
        let cb_pbr_common = create_dynamic_cb(&device, 80)?;
        let cb_pbr_zero = create_immutable_buffer(
            &device,
            &vec![0u8; 12352],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_wetness = create_dynamic_cb(&device, 32)?;
        let cb_waving = create_dynamic_cb(&device, 48)?;
        let cb_prev_waving = create_dynamic_cb(&device, 48)?;
        let cb_decal = create_dynamic_cb(&device, 272)?;
        let cb_dir_light = create_dynamic_cb(&device, 400)?;
        let cb_dir_draw_zero =
            create_immutable_buffer(&device, &[0u8; 16], D3D11_BIND_CONSTANT_BUFFER.0 as u32, 0, 0)?;
        let cb_light_draw_semi = create_immutable_buffer(
            &device,
            cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_fake_specular = create_dynamic_cb(&device, 96)?;
        let cb_dir_shadow = create_dynamic_cb(&device, 128)?;
        let cb_cloud_zero =
            create_immutable_buffer(&device, &[0u8; 64], D3D11_BIND_CONSTANT_BUFFER.0 as u32, 0, 0)?;
        let cb_shadow_proj = create_dynamic_cb(&device, 64)?;
        let cb_shadow_bias = create_immutable_buffer(
            &device,
            cast_slice(&types::RETAIL_SHADOW_BIAS_PARAM),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_omni_shadow = create_dynamic_cb(&device, 672)?;
        let cb_ambient_array = create_dynamic_cb(&device, 12352)?;
        let cb_ambient_single = create_dynamic_cb(&device, 160)?;
        let cb_ambient_extra_water =
            create_immutable_buffer(&device, &[0u8; 64], D3D11_BIND_CONSTANT_BUFFER.0 as u32, 0, 0)?;
        let cb_bg_ambient = create_immutable_buffer(
            &device,
            cast_slice(&[0.005f32, 0.005, 0.005, 10.0]),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_water = create_dynamic_cb(&device, 304)?;
        let cb_lightshaft_param = create_dynamic_cb(&device, 32)?;
        let cb_lightshaft_inst = create_dynamic_cb(&device, 160)?;
        let cb_present = create_dynamic_cb(&device, 16)?;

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
                    && scene
                        .vfx_instances
                        .iter()
                        .any(|v| v.world.w_axis.truncate().distance_squared(l.position) <= 1.25 * 1.25);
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
        let draw_calls: usize = batches
            .iter()
            .map(|b| b.instances.len().div_ceil(33))
            .sum();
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

        let rs_cull_back =
            create_rasterizer_state(&device, D3D11_FILL_SOLID, D3D11_CULL_BACK, true, false, 0, 0.0, 0.0)?;
        let rs_cull_front =
            create_rasterizer_state(&device, D3D11_FILL_SOLID, D3D11_CULL_FRONT, true, false, 0, 0.0, 0.0)?;
        let rs_cull_back_scissor =
            create_rasterizer_state(&device, D3D11_FILL_SOLID, D3D11_CULL_BACK, true, true, 0, 0.0, 0.0)?;
        let rs_cull_front_scissor =
            create_rasterizer_state(&device, D3D11_FILL_SOLID, D3D11_CULL_FRONT, true, true, 0, 0.0, 0.0)?;
        let rs_cull_none =
            create_rasterizer_state(&device, D3D11_FILL_SOLID, D3D11_CULL_NONE, true, false, 0, 0.0, 0.0)?;
        let rs_wireframe = create_rasterizer_state(
            &device,
            D3D11_FILL_WIREFRAME,
            D3D11_CULL_NONE,
            true,
            false,
            0,
            0.0,
            0.0,
        )?;
        let rs_shadow_back = create_rasterizer_state(
            &device,
            D3D11_FILL_SOLID,
            D3D11_CULL_BACK,
            true,
            false,
            1200,
            0.02,
            2.0,
        )?;
        let rs_shadow_none = create_rasterizer_state(
            &device,
            D3D11_FILL_SOLID,
            D3D11_CULL_NONE,
            true,
            false,
            1200,
            0.02,
            2.0,
        )?;
        let rs_omni_shadow_back = create_rasterizer_state(
            &device,
            D3D11_FILL_SOLID,
            D3D11_CULL_BACK,
            true,
            false,
            150,
            0.005,
            0.75,
        )?;
        let rs_omni_shadow_none = create_rasterizer_state(
            &device,
            D3D11_FILL_SOLID,
            D3D11_CULL_NONE,
            true,
            false,
            150,
            0.005,
            0.75,
        )?;
        let bs_opaque = create_blend_state(&device, false)?;
        let bs_additive = create_blend_state(&device, true)?;
        let bs_additive_hdr = create_additive_blend_state_hdr(&device)?;
        let bs_alpha = create_alpha_blend_state(&device)?;
        let bs_alpha_hdr = create_alpha_blend_state_hdr(&device)?;
        let bs_ssr_merge = create_ssr_merge_blend_state(&device)?;
        let ds_gbuffer = create_gbuffer_ds(&device)?;
        let ds_gbuffer_equal = create_gbuffer_equal_ds(&device)?;
        let ds_disabled = create_disabled_ds(&device)?;
        let ds_shadow_depth = create_shadow_depth_ds(&device)?;
        let ds_dir_light = create_dir_light_ds(&device)?;
        let ds_local_light = create_local_light_ds(&device)?;
        let ds_local_light_front =
            create_local_light_depth_ds(&device, D3D11_COMPARISON_GREATER_EQUAL)?;
        let ds_local_light_back =
            create_local_light_depth_ds(&device, D3D11_COMPARISON_LESS_EQUAL)?;
        let ds_composite_bg = create_composite_bg_ds(&device)?;
        let ds_composite_chara = create_composite_chara_ds(&device)?;
        let ds_depth_read_only = create_depth_read_only_ds(&device)?;
        let ds_water_surface = create_water_surface_ds(&device)?;
        let hiz = HiZOcclusion::new(&device)?;
        let omni_shadows = OmniShadowBank::new(
            &device,
            &scene.point_lights,
            sys_tex.omni_shadow_index_cube.clone(),
        )?;

        let mut frame_query = None;
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut frame_query),
            )?;
        }

        Ok(Self {
            device,
            ctx,
            swap_chain,
            targets,
            bank1,
            bank1_active: false,
            ssr,
            water_caustics,
            shaders,
            native,
            gtao,
            omni_shadows,
            omni_baked_furniture_state: None,
            post,
            vfx,
            batches,
            scene_lights: scene.point_lights.clone(),
            light_gobo_srvs,
            env: scene.env.clone(),
            has_cubemap,
            bounds_min: scene.bounds_min,
            bounds_max: scene.bounds_max,
            territory_id: scene.territory_id,
            stats,
            spm_srv,
            srv_joint_identity,
            dummy_occlusion_srv,
            sss_zero_srv,
            reflection_srv,
            reflection_cube_srv,
            sys_tex,
            attenuation_lut_srv,
            white_1x1_srv,
            dummy_vb_white,
            dummy_vb_zero,
            shadow_dsv,
            shadow_srv,
            shadow_cmp_sampler,
            point_clamp,
            point_wrap,
            linear_clamp,
            linear_wrap,
            cb_common,
            cb_camera,
            cb_instancing,
            cb_prev_instancing,
            cb_pbr_common,
            cb_pbr_zero,
            cb_wetness,
            cb_waving,
            cb_prev_waving,
            cb_decal,
            cb_dir_light,
            cb_dir_draw_zero,
            cb_light_draw_semi,
            cb_fake_specular,
            cb_dir_shadow,
            cb_cloud_zero,
            cb_shadow_proj,
            cb_shadow_bias,
            cb_omni_shadow,
            cb_ambient_array,
            cb_ambient_single,
            cb_ambient_extra_water,
            cb_bg_ambient,
            cb_water,
            cb_lightshaft_param,
            cb_lightshaft_inst,
            cb_present,
            rs_cull_back,
            rs_cull_front,
            rs_cull_back_scissor,
            rs_cull_front_scissor,
            rs_cull_none,
            rs_wireframe,
            rs_shadow_back,
            rs_shadow_none,
            rs_omni_shadow_back,
            rs_omni_shadow_none,
            bs_opaque,
            bs_additive,
            bs_additive_hdr,
            bs_alpha,
            bs_alpha_hdr,
            bs_ssr_merge,
            ds_gbuffer,
            ds_gbuffer_equal,
            ds_disabled,
            ds_shadow_depth,
            ds_dir_light,
            ds_local_light,
            ds_local_light_front,
            ds_local_light_back,
            ds_composite_bg,
            ds_composite_chara,
            ds_depth_read_only,
            ds_water_surface,
            frame_query: frame_query.unwrap(),
            hiz,
            cached_dir_shadow: None,
            prev_view: None,
            prev_proj: None,
            prev_proj_unjittered: None,
            prev_jitter: [0.0, 0.0],
            prev_waving_bytes: None,
            prev_cam_pos: Vec3::ZERO,
            prev_cam_forward: Vec3::NEG_Z,
            frame_index: 0,
            start_time: Instant::now(),
            synthetic_elapsed_sec: None,
            prev_elapsed_sec: 0.0,
            anim_time_sec: 0.0,
            last_wall_elapsed_sec: None,
            prev_enable_sgb_anim: true,
            anim_motion_epoch: 0,
            last_omni_anim_epoch: 0,
            last_plane_shadow_hour: None,
            last_sgb_anim_eval: None,
            light_flicker_amp,
            animated_batch_instances,
            animated_batches,
            animated_lights,
            instance_scratch: vec![0.0f32; 33 * 24],
            prev_instance_scratch: vec![0.0f32; 33 * 16],
            active_indices_scratch: Vec::with_capacity(128),
            visible_inst_pool: Vec::with_capacity(2048),
            visible_prepass_spans: Vec::with_capacity(256),
            visible_discard_spans: Vec::with_capacity(128),
            last_draw_calls: draw_calls,
        })
    }

    pub fn last_draw_calls(&self) -> usize {
        self.last_draw_calls
    }

    pub fn set_synthetic_elapsed(&mut self, sec: Option<f32>) {
        self.synthetic_elapsed_sec = sec;
    }

    fn update_animated_instances(
        &mut self,
        anim_time_sec: f32,
        reset_vel: bool,
        options: RenderOptions,
    ) {
        if self.animated_batch_instances.is_empty() && self.animated_lights.is_empty() {
            return;
        }
        let t = if options.enable_sgb_anim {
            anim_time_sec
        } else {
            0.0
        };
        let eorzea_hour = options.eorzea_hour;
        if self.last_sgb_anim_eval.is_some_and(|(en, lt, lh)| {
            en == options.enable_sgb_anim
                && (lt - t).abs() < 1e-6
                && (lh - eorzea_hour).abs() < 1e-5
        }) {
            // Keep previous-frame transform synced when animation is paused or timestamp unchanged.
            for &(bi, ii) in &self.animated_batch_instances {
                let inst = &mut self.batches[bi].instances[ii];
                inst.prev_world = inst.world;
            }
            return;
        }
        let first_eval = self.last_sgb_anim_eval.is_none();
        self.last_sgb_anim_eval = Some((options.enable_sgb_anim, t, eorzea_hour));
        let mut any_motion = false;

        for &(bi, ii) in &self.animated_batch_instances {
            let is_lightshaft = self.batches[bi].is_lightshaft;
            let inst = &mut self.batches[bi].instances[ii];
            let old_world = inst.world;
            let old_vis = inst.visible;
            let ev = eval_anim_chain(
                inst.root_world,
                &inst.anim_chain,
                AnimEvalContext {
                    time_sec: t,
                    eorzea_hour,
                    seed: inst.anim_seed,
                },
                inst.base_emissive_enabled,
                true,
                true,
            );
            inst.prev_world = if reset_vel || first_eval {
                ev.world
            } else {
                old_world
            };
            inst.world = ev.world;
            inst.emissive_enabled = ev.emissive;
            inst.emissive_override = ev.color_override.unwrap_or([0.0; 4]);
            inst.visible = ev.visible;
            if old_vis != ev.visible || !old_world.abs_diff_eq(ev.world, 1e-4) {
                any_motion = true;
            }
            if let Some((lmin, lmax)) = inst.local_bounds {
                let (mut bmin, mut bmax) = transform_aabb(lmin, lmax, ev.world, 0.15);
                if is_lightshaft {
                    bmin -= Vec3::splat(4.5);
                    bmax += Vec3::splat(4.5);
                }
                if bmin.is_finite() && bmax.is_finite() {
                    inst.aabb_min = bmin;
                    inst.aabb_max = bmax;
                }
            }
        }

        for &bi in &self.animated_batches {
            let batch = &mut self.batches[bi];
            let mut bmin = Vec3::splat(f32::INFINITY);
            let mut bmax = Vec3::splat(f32::NEG_INFINITY);
            for inst in &batch.instances {
                bmin = bmin.min(inst.aabb_min);
                bmax = bmax.max(inst.aabb_max);
            }
            if bmin.is_finite() && bmax.is_finite() {
                batch.batch_aabb_min = bmin;
                batch.batch_aabb_max = bmax;
            }
        }

        for &li in &self.animated_lights {
            let light = &mut self.scene_lights[li];
            let old_world = light.world;
            let old_vis = light.visible;
            let ev = eval_anim_chain(
                light.root_world,
                &light.anim_chain,
                AnimEvalContext {
                    time_sec: t,
                    eorzea_hour,
                    seed: light.anim_seed,
                },
                true,
                light.base_light_active,
                true,
            );
            light.world = ev.world;
            light.position = (ev.world * glam::Vec4::W).truncate();
            light.direction = (ev.world * glam::Vec4::Z)
                .truncate()
                .normalize_or(Vec3::NEG_Y);
            let c0 = ev.world.x_axis.truncate();
            let c1 = ev.world.y_axis.truncate();
            let c2 = ev.world.z_axis.truncate();
            light.world_scale = ((c0.length() + c1.length() + c2.length()) / 3.0).max(0.1);
            light.plane_extents = [c0.length().max(0.01), c1.length().max(0.01)];
            light.visible = ev.light_active && ev.visible;
            if let Some(ov) = ev.light_color_override
                && ov[3] > 0.0
            {
                if ev.light_color_is_scalar {
                    light.color_linear = [
                        light.base_color_linear[0] * ev.light_color_scalar_mul,
                        light.base_color_linear[1] * ev.light_color_scalar_mul,
                        light.base_color_linear[2] * ev.light_color_scalar_mul,
                    ];
                } else {
                    light.color_linear = [ov[0], ov[1], ov[2]];
                }
            } else {
                light.color_linear = light.base_color_linear;
            }
            if old_vis != light.visible || !old_world.abs_diff_eq(ev.world, 1e-4) {
                any_motion = true;
            }
        }

        if any_motion {
            self.anim_motion_epoch = self.anim_motion_epoch.wrapping_add(1);
        }
    }

    #[expect(dead_code, reason = "offscreen viewport inspection for renderer verification")]
    pub fn viewport_size(&self) -> (u32, u32) {
        (self.targets.width, self.targets.height)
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
            &self.device,
            &self.ctx,
            &self.targets.present_rtv,
            self.targets.width,
            self.targets.height,
        )
    }

    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let width = width.max(64);
        let height = height.max(64);
        if width == self.targets.width && height == self.targets.height {
            return Ok(());
        }
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.Flush();
        }
        if let Some(sc) = &self.swap_chain {
            let dummy = create_frame_targets(&self.device, None, 64, 64)?;
            self.targets = dummy;
            unsafe {
                sc.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
        }
        self.targets = create_frame_targets(&self.device, self.swap_chain.as_ref(), width, height)?;
        self.bank1 = create_bank1_targets(&self.device, width, height)?;
        self.gtao.resize(&self.device, width, height)?;
        self.ssr.resize(&self.device, &self.ctx, width, height)?;
        self.water_caustics.resize(&self.device, width, height)?;
        self.post.resize(&self.device, width, height)?;
        self.vfx.resize(&self.device, width, height)?;
        self.hiz.invalidate();
        self.prev_view = None;
        self.prev_proj = None;
        self.prev_proj_unjittered = None;
        self.prev_jitter = [0.0, 0.0];
        self.prev_waving_bytes = None;
        self.frame_index = 0;
        Ok(())
    }

    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn present(&self, vsync: bool) -> Result<()> {
        if let Some(sc) = &self.swap_chain {
            unsafe {
                let hr = sc.Present(if vsync { 1 } else { 0 }, Default::default());
                if hr.is_err() {
                    return Err(anyhow!("IDXGISwapChain::Present failed: {hr:?}"));
                }
            }
        }
        Ok(())
    }

    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn finish_gpu(&self) {
        unsafe {
            self.ctx.End(&self.frame_query);
            self.ctx.Flush();
            loop {
                if self.ctx.GetData(&self.frame_query, None, 0, 0).is_ok() {
                    break;
                }
                std::thread::yield_now();
            }
        }
    }

    #[expect(clippy::too_many_lines, clippy::undocumented_unsafe_blocks, reason = "remediation: split the legacy D3D11 pass and binding ownership")]
    pub fn render(&mut self, camera: &Camera, options: RenderOptions) -> Result<()> {
        let w = self.targets.width as f32;
        let h = self.targets.height as f32;
        let aspect = w / h;

        let taa_active = options.enable_taa && (options.debug_mode == 1 || options.debug_mode == 7);
        let jitter_ndc = if taa_active {
            halton_jitter_ndc(self.frame_index, w, h)
        } else {
            [0.0, 0.0]
        };

        self.hiz.try_readback(&self.ctx);

        let view = camera.view_matrix();
        let proj = camera.projection_matrix_jittered(aspect, jitter_ndc);
        let vp_mat = proj * view;
        let frustum = Frustum::from_view_proj(vp_mat);

        let cam_jumped = self.prev_view.is_none()
            || camera.pos.distance(self.prev_cam_pos) > 2.5
            || camera.forward().dot(self.prev_cam_forward) < 0.7;
        if cam_jumped {
            self.gtao.reset_history();
            self.post.reset_history();
            self.hiz.invalidate();
        } else if !taa_active {
            self.post.reset_history();
        }
        let use_hiz = options.debug_mode != 7
            && self
                .hiz
                .is_active_for(camera.pos, camera.forward(), options.show_furniture);

        let (prev_view, prev_proj, prev_jitter) = if cam_jumped {
            (view, proj, jitter_ndc)
        } else {
            (
                self.prev_view.unwrap_or(view),
                self.prev_proj.unwrap_or(proj),
                self.prev_jitter,
            )
        };

        let cam_bytes = pack_camera_parameter(view, proj, prev_view, prev_proj, jitter_ndc, prev_jitter);
        update_dynamic_buffer(&self.ctx, &self.cb_camera, &cam_bytes)?;

        let elapsed_sec = self
            .synthetic_elapsed_sec
            .unwrap_or_else(|| self.start_time.elapsed().as_secs_f32());
        let prev_elapsed_for_vel = if cam_jumped {
            elapsed_sec
        } else {
            self.prev_elapsed_sec
        };
        let (anim_t, anim_reset_vel) = if let Some(synth) = self.synthetic_elapsed_sec {
            let t = if options.enable_sgb_anim {
                synth * options.sgb_anim_speed
            } else {
                0.0
            };
            (
                t,
                cam_jumped || options.enable_sgb_anim != self.prev_enable_sgb_anim,
            )
        } else {
            let dt_wall = self
                .last_wall_elapsed_sec
                .map(|prev| (elapsed_sec - prev).clamp(0.0, 0.1))
                .unwrap_or(0.0);
            self.last_wall_elapsed_sec = Some(elapsed_sec);
            if options.enable_sgb_anim {
                self.anim_time_sec += dt_wall * options.sgb_anim_speed;
            }
            let t = if options.enable_sgb_anim {
                self.anim_time_sec
            } else {
                0.0
            };
            (
                t,
                cam_jumped || options.enable_sgb_anim != self.prev_enable_sgb_anim,
            )
        };
        self.prev_enable_sgb_anim = options.enable_sgb_anim;
        self.update_animated_instances(anim_t, anim_reset_vel, options);
        let dt_sec = (elapsed_sec - self.prev_elapsed_sec).clamp(0.001, 0.1);
        let mut pbr_floats = [0.0f32; 20];
        pbr_floats[0] = elapsed_sec;
        pbr_floats[1] = self.prev_elapsed_sec;
        update_dynamic_buffer(&self.ctx, &self.cb_pbr_common, cast_slice(&pbr_floats))?;

        let eval_env = self.env.evaluate_at(options.eorzea_hour, camera.pos);
        let waving_bytes = params::pack_waving_param(
            eval_env.wind_dir_world,
            eval_env.wind_strength,
            options.is_indoor,
            view,
            elapsed_sec,
        );
        update_dynamic_buffer(&self.ctx, &self.cb_waving, &waving_bytes)?;
        let prev_waving = if cam_jumped {
            waving_bytes
        } else {
            self.prev_waving_bytes.unwrap_or(waving_bytes)
        };
        update_dynamic_buffer(&self.ctx, &self.cb_prev_waving, &prev_waving)?;
        self.prev_waving_bytes = Some(waving_bytes);
        let wetness_bytes = params::pack_wetness_param(eval_env.wetness_0, eval_env.wetness_1);
        update_dynamic_buffer(&self.ctx, &self.cb_wetness, &wetness_bytes)?;

        if options.enable_omni_shadows
            && self.omni_baked_furniture_state != Some(options.show_furniture)
        {
            self.omni_shadows.bake_all(
                &self.ctx,
                &self.shaders,
                &self.ds_shadow_depth,
                &self.rs_omni_shadow_back,
                &self.rs_omni_shadow_none,
                &self.cb_shadow_proj,
                &self.cb_instancing,
                &mut self.instance_scratch,
                &self.batches,
                options.show_furniture,
            )?;
            self.omni_baked_furniture_state = Some(options.show_furniture);
            self.last_plane_shadow_hour = None;
            self.last_omni_anim_epoch = self.anim_motion_epoch;
        }

        if options.enable_omni_shadows
            && self
                .last_plane_shadow_hour
                .is_none_or(|h| (h - options.eorzea_hour).abs() >= 0.20)
        {
            self.omni_shadows.rebake_plane_shadows(
                &self.ctx,
                &self.shaders,
                &self.ds_shadow_depth,
                &self.rs_omni_shadow_back,
                &self.rs_omni_shadow_none,
                &self.cb_shadow_proj,
                &self.cb_instancing,
                &mut self.instance_scratch,
                &self.batches,
                &self.scene_lights,
                &eval_env,
                options.show_furniture,
            )?;
            self.last_plane_shadow_hour = Some(options.eorzea_hour);
        }

        if options.enable_omni_shadows && self.anim_motion_epoch != self.last_omni_anim_epoch {
            let max_rebakes = if self.synthetic_elapsed_sec.is_some() {
                usize::MAX
            } else {
                2
            };
            if self.omni_shadows.rebake_dynamic_shadows(
                &self.ctx,
                &self.shaders,
                &self.ds_shadow_depth,
                &self.rs_omni_shadow_back,
                &self.rs_omni_shadow_none,
                &self.cb_shadow_proj,
                &self.cb_instancing,
                &mut self.instance_scratch,
                &self.batches,
                &self.animated_batch_instances,
                &self.scene_lights,
                &eval_env,
                options.show_furniture,
                max_rebakes,
            )? {
                self.last_omni_anim_epoch = self.anim_motion_epoch;
            }
        }

        if options.enable_omni_shadows {
            self.omni_shadows
                .update_fades(&self.scene_lights, camera.pos, dt_sec);
        }

        let hdr_scale = self
            .post
            .begin_frame_hdr_scale(&self.ctx, options.enable_auto_exposure);
        let common_bytes = pack_common_parameter_scaled(w, h, 0.0, hdr_scale);
        update_dynamic_buffer(&self.ctx, &self.cb_common, &common_bytes)?;

        let proj_unjittered = camera.projection_matrix(aspect);
        let cam_vel_mat = if cam_jumped {
            Mat4::IDENTITY
        } else {
            let prev_vp_un = self.prev_proj_unjittered.unwrap_or(proj_unjittered) * prev_view;
            prev_vp_un * (proj_unjittered * view).inverse()
        };

        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: w,
            Height: h,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            self.ctx.RSSetViewports(Some(&[vp]));
        }

        self.bank1_active = false;
        let level_scale = light_level_scale(options.light_level);
        let sky_vis = if self.territory_id == 0 {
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
            self.vfx.step_simulation(
                elapsed_sec,
                camera.pos,
                options.show_furniture,
                level_scale,
            );
        }

        self.render_gbuffer_pass(
            camera,
            &frustum,
            use_hiz,
            view,
            prev_view,
            proj,
            vp_mat,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_for_vel,
            options,
        )?;
        let active_occlusion_srv = self.render_viewpos_and_gtao(camera, options)?;
        self.render_directional_shadow_and_lighting(
            camera,
            view,
            &eval_env,
            &active_occlusion_srv,
            level_scale,
            &vp,
            options,
        )?;
        self.render_local_lights(
            camera,
            &frustum,
            use_hiz,
            view,
            proj,
            &eval_env,
            &active_occlusion_srv,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
        )?;
        self.render_bank1_pass(
            camera,
            &frustum,
            use_hiz,
            view,
            proj,
            &eval_env,
            level_scale,
            sky_vis,
            elapsed_sec,
            &vp,
            w,
            h,
            options,
        )?;
        self.render_composite_and_forward(
            camera,
            &frustum,
            use_hiz,
            view,
            prev_view,
            proj,
            &eval_env,
            &active_occlusion_srv,
            level_scale,
            sky_vis,
            elapsed_sec,
            prev_elapsed_for_vel,
            hdr_scale,
            w,
            h,
            options,
        )?;
        self.render_post_or_debug(
            camera,
            &frustum,
            view,
            proj,
            cam_vel_mat,
            use_hiz,
            &eval_env,
            &active_occlusion_srv,
            level_scale,
            elapsed_sec,
            &vp,
            dt_sec,
            w,
            h,
            options,
        )?;

        self.prev_view = Some(view);
        self.prev_proj = Some(proj);
        self.prev_proj_unjittered = Some(proj_unjittered);
        self.prev_jitter = jitter_ndc;
        self.prev_cam_pos = camera.pos;
        self.prev_cam_forward = camera.forward();
        self.prev_elapsed_sec = elapsed_sec;
        self.frame_index = self.frame_index.wrapping_add(1);

        Ok(())
    }
}
