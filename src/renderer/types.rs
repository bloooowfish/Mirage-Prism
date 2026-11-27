use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11InputLayout, ID3D11PixelShader, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::renderer::gpu_cache::{CbRole, SysTexRole};

pub(super) const SHADOW_MAP_SIZE: u32 = 2048;
pub(super) const DIR_SHADOW_CASCADE_COUNT: usize = 3;

/// Retail `ShadowManager` (`0x1402C3633` + `0x1402D3AB0`): `g_ShadowBiasParameter = [0.0, 0.05, 1.0, 0.0]`.
pub const RETAIL_SHADOW_BIAS_PARAM: [f32; 4] = [0.0, 0.05, 1.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GtaoQuality {
    #[default]
    High,
    Medium,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SsrQuality {
    Off,
    Low,
    #[default]
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OutputLutMode {
    #[default]
    Off,
    Deuteranopia,
    Protanopia,
    Tritanopia,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    pub is_indoor: bool,
    pub debug_mode: u32,
    pub light_level: u8,
    pub show_furniture: bool,
    pub enable_point_lights: bool,
    pub enable_gtao: bool,
    pub gtao_quality: GtaoQuality,
    pub ssr_quality: SsrQuality,
    pub enable_shadows: bool,
    pub enable_omni_shadows: bool,
    pub enable_housing_ssao: bool,
    pub enable_vfx: bool,
    pub legacy_vfx_hlsl: bool,
    pub enable_lightshafts: bool,
    pub enable_light_flicker: bool,
    pub enable_sgb_anim: bool,
    pub sgb_anim_speed: f32,
    pub enable_bloom: bool,
    pub enable_taa: bool,
    pub enable_fxaa: bool,
    pub enable_vignette: bool,
    pub enable_auto_exposure: bool,
    pub enable_dof: bool,
    pub dof_focus_dist: f32,
    pub dof_aperture: f32,
    pub enable_motion_blur: bool,
    pub motion_blur_strength: f32,
    pub enable_godrays: bool,
    pub output_lut_mode: OutputLutMode,
    pub output_lut_strength: f32,
    pub max_fps: u32,
    pub eorzea_hour: f32,
    pub weather_id: u16,
    pub exposure: f32,
    pub gamma: f32,
    pub soft_focus: f32,
    pub chromatic_aberration: f32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            is_indoor: true,
            debug_mode: 1,
            light_level: 0,
            show_furniture: true,
            enable_point_lights: true,
            enable_gtao: true,
            gtao_quality: GtaoQuality::High,
            ssr_quality: SsrQuality::High,
            enable_shadows: true,
            enable_omni_shadows: true,
            enable_housing_ssao: true,
            enable_vfx: true,
            legacy_vfx_hlsl: false,
            enable_lightshafts: true,
            enable_light_flicker: false,
            enable_sgb_anim: true,
            sgb_anim_speed: 1.0,
            enable_bloom: true,
            enable_taa: true,
            enable_fxaa: true,
            enable_vignette: false,
            enable_auto_exposure: true,
            enable_dof: false,
            dof_focus_dist: 5.0,
            dof_aperture: 2.8,
            enable_motion_blur: false,
            motion_blur_strength: 0.5,
            enable_godrays: false,
            output_lut_mode: OutputLutMode::Off,
            output_lut_strength: 1.0,
            max_fps: 60,
            eorzea_hour: 12.0,
            weather_id: 0,
            exposure: 1.0,
            gamma: 1.0,
            soft_focus: 0.0,
            chromatic_aberration: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    pub unique_mdls: usize,
    pub unique_mtrls: usize,
    pub unique_texs: usize,
    pub total_tex_bytes: usize,
    pub shpk_count: usize,
    pub vs_count: usize,
    pub ps_count: usize,
    pub skipped_materials: usize,
    pub draw_calls: usize,
    pub triangles: usize,
    pub has_cubemap: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct PresentParam {
    pub mode: u32,
    pub exposure: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub(crate) struct BatchInstance {
    pub(crate) world: Mat4,
    pub(crate) prev_world: Mat4,
    pub(crate) root_world: Mat4,
    pub(crate) stain_linear: [f32; 3],
    pub(crate) is_furniture: bool,
    pub(crate) receives_room_brightness: bool,
    pub(crate) owner_furniture_id: Option<u32>,
    pub(crate) owner: crate::scene::ids::SceneOwner,
    pub(crate) is_chandelier: bool,
    pub(crate) cast_dir_shadow: bool,
    pub(crate) cast_omni_shadow: bool,
    pub(crate) clip_distance: f32,
    pub(crate) emissive_enabled: bool,
    pub(crate) base_emissive_enabled: bool,
    pub(crate) object_behavior: Option<crate::scene::obsb::ObjectBehavior>,
    pub(crate) shaft_light: Option<usize>,
    pub(crate) obset_emissive_weight: f32,
    pub(crate) emissive_override: [f32; 4],
    pub(crate) base_visible: bool,
    pub(crate) editor_hidden: bool,
    pub(crate) shadow_dynamic: bool,
    pub(crate) visible: bool,
    pub(crate) local_bounds: Option<(Vec3, Vec3)>,
    pub(crate) aabb_min: Vec3,
    pub(crate) aabb_max: Vec3,
    pub(crate) always_visible: bool,
    pub(crate) is_animated: bool,
    pub(crate) anim_list_slot: Option<usize>,
    pub(crate) anim_seed: u64,
    pub(crate) anim_chain: Vec<crate::scene::AnimChainStep>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BatchPass {
    #[expect(
        dead_code,
        reason = "remediation: retain the opaque pass tag alongside the alternate material pass tags"
    )]
    Opaque,
    Transparent,
}

#[derive(Clone)]
pub(crate) struct PreparedSubPass {
    pub(crate) layout: ID3D11InputLayout,
    pub(crate) vs: ID3D11VertexShader,
    pub(crate) ps: ID3D11PixelShader,
    pub(crate) vs_sys_srvs: Vec<(u32, crate::renderer::gpu_cache::VsSrvRole)>,
    pub(crate) sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub(crate) sys_sampler_slots: Vec<(u32, SysTexRole)>,
    pub(crate) ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub(crate) max_srv_slot: u32,
    pub(crate) ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub(crate) max_sampler_slot: u32,
    pub(crate) vs_cbs: Vec<(u32, CbRole)>,
    pub(crate) ps_cbs: Vec<(u32, CbRole)>,
}

#[derive(Clone)]
pub(crate) struct PreparedBatch {
    pub(crate) vb: ID3D11Buffer,
    pub(crate) ib: ID3D11Buffer,
    pub(crate) layout: ID3D11InputLayout,
    pub(crate) shadow_layout: ID3D11InputLayout,
    pub(crate) shadow_cutout_layout: Option<ID3D11InputLayout>,
    pub(crate) cutout_srv: Option<ID3D11ShaderResourceView>,
    pub(crate) cutout_sampler: Option<ID3D11SamplerState>,
    pub(crate) mesh_start_index: u32,
    pub(crate) mesh_index_count: u32,
    pub(crate) vb_offsets: [u32; 3],
    pub(crate) vb_strides: [u32; 3],
    pub(crate) material_cb: ID3D11Buffer,
    pub(crate) vs: ID3D11VertexShader,
    pub(crate) ps: ID3D11PixelShader,
    pub(crate) two_sided: bool,
    pub(crate) local_shadow_two_sided: bool,
    pub(crate) uses_discard: bool,
    pub(crate) is_transparent: bool,
    pub(crate) is_water: bool,
    pub(crate) is_lightshaft: bool,
    pub(crate) directional_shaft: bool,
    pub(crate) is_decal: bool,
    pub(crate) uses_prev_instancing: bool,
    #[expect(
        dead_code,
        reason = "remediation: retain the selected material dither flag in the prepared batch"
    )]
    pub(crate) has_dither_clip: bool,
    pub(crate) caustics_refract_rgb: [f32; 3],
    pub(crate) decal_param: [f32; 4],
    pub(crate) decal_mat0: [f32; 4],
    pub(crate) decal_mat1: [f32; 4],
    pub(crate) vs_sys_srvs: Vec<(u32, crate::renderer::gpu_cache::VsSrvRole)>,
    pub(crate) sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub(crate) sys_sampler_slots: Vec<(u32, SysTexRole)>,
    #[expect(
        dead_code,
        reason = "remediation: retain the pixel shader output count alongside the prepared bindings"
    )]
    pub(crate) ps_rt_count: u32,
    pub(crate) ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub(crate) max_srv_slot: u32,
    pub(crate) ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub(crate) max_sampler_slot: u32,
    pub(crate) vs_cbs: Vec<(u32, CbRole)>,
    pub(crate) ps_cbs: Vec<(u32, CbRole)>,
    pub(crate) water_g_semi: Option<PreparedSubPass>,
    pub(crate) water_light_semi: Option<PreparedSubPass>,
    pub(crate) water_rlr: Option<PreparedSubPass>,
    pub(crate) water_refl_layout: Option<ID3D11InputLayout>,
    pub(crate) water_caustics_layout: Option<ID3D11InputLayout>,
    pub(crate) batch_aabb_min: Vec3,
    pub(crate) batch_aabb_max: Vec3,
    pub(crate) any_always_visible: bool,
    pub(crate) instances: Vec<BatchInstance>,
}

pub fn light_level_scale(light_level: u8) -> f32 {
    match light_level {
        0 => 1.0,
        1 => 0.8,
        2 => 0.6,
        3 => 0.4,
        4 => 0.2,
        _ => 0.0,
    }
}

/// Retail `EnvManager + 0x88C` (`0x140073650`): never reaches 0.0 (floor 0.1 at level 5).
#[cfg(test)]
pub fn env_light_level_scale(light_level: u8) -> f32 {
    0.1 + 0.9 * light_level_scale(light_level)
}

/// Retail `BgObject + 0xCB` (`0x1406F931C`): `clamp(lightLevel, 0.01, 1.0)`.
pub fn sky_visibility_scale(light_level: u8) -> f32 {
    light_level_scale(light_level).clamp(0.01, 1.0)
}

/// Retail `HousingSSAOEnable == 0` (`0x14028B481..0x14028BD7E`) + `bg.shpk PS[3]`:
/// negates `m_SkyVisibility` sign bit on furniture instances so `GB3.w = 0.0`, suppressing SSAO
/// only on housing furniture while preserving room SSAO.
pub fn encode_instance_sky_vis(
    room_sky_vis: Option<f32>,
    is_furniture: bool,
    enable_housing_ssao: bool,
) -> f32 {
    // BGObject::ctor (0x140450FF5) initializes the sky-visibility byte to 255.
    let base = room_sky_vis.unwrap_or(1.0).abs();
    if is_furniture && !enable_housing_ssao {
        -base
    } else {
        base
    }
}
