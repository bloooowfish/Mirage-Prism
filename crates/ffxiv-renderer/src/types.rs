use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11InputLayout, ID3D11PixelShader, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::renderer::gpu_cache::{CbRole, SysTexRole};
#[cfg(test)]
pub use crate::scene::render_types::env_light_level_scale;
pub use crate::scene::render_types::{
    AtmosphereOptions, GlareQuality, GtaoQuality, OutputLutMode, PostFxOptions,
    RETAIL_SHADOW_BIAS_PARAM, RenderOptions, RenderStats, SceneFilterOptions, ShadowCascades,
    ShadowLightLimit, ShadowOptions, ShadowResolution, ShadowSoftness, SsrQuality,
    TextureAnisotropy, decode_ffxiv_gamma, encode_ffxiv_gamma, encode_instance_sky_vis,
    light_level_scale, sky_visibility_scale,
};

pub(super) const SHADOW_MAP_SIZE: u32 = 2048;
pub(super) const DIR_SHADOW_CASCADE_COUNT: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct PresentParam {
    pub mode: u32,
    pub exposure: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct BatchInstance {
    pub world: Mat4,
    pub prev_world: Mat4,
    pub root_world: Mat4,
    pub stain_linear: [f32; 3],
    pub is_furniture: bool,
    pub receives_room_brightness: bool,
    pub owner_furniture_id: Option<u32>,
    pub owner: crate::scene::OwnerTag,
    pub is_chandelier: bool,
    pub cast_dir_shadow: bool,
    pub cast_omni_shadow: bool,
    pub clip_distance: f32,
    pub emissive_enabled: bool,
    pub base_emissive_enabled: bool,
    pub object_behavior: Option<crate::scene::obsb::ObjectBehavior>,
    pub shaft_light: Option<usize>,
    pub obset_emissive_weight: f32,
    pub emissive_override: [f32; 4],
    pub base_visible: bool,
    pub editor_hidden: bool,
    pub shadow_dynamic: bool,
    pub visible: bool,
    pub local_bounds: Option<(Vec3, Vec3)>,
    pub aabb_min: Vec3,
    pub aabb_max: Vec3,
    pub always_visible: bool,
    pub is_animated: bool,
    pub anim_list_slot: Option<usize>,
    pub anim_seed: u64,
    pub anim_chain: Vec<crate::scene::AnimChainStep>,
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
    pub(crate) ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
    pub(crate) max_sampler_slot: u32,
    pub(crate) vs_cbs: Vec<(u32, CbRole)>,
    pub(crate) ps_cbs: Vec<(u32, CbRole)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiscardMode {
    None,
    DitherOnly,
    Always,
}

#[derive(Clone)]
pub struct PreparedBatch {
    pub(crate) vb: ID3D11Buffer,
    pub(crate) ib: ID3D11Buffer,
    pub(crate) layout: ID3D11InputLayout,
    pub(crate) shadow_layout: ID3D11InputLayout,
    pub(crate) shadow_cutout_layout: Option<ID3D11InputLayout>,
    pub(crate) cutout_srv: Option<ID3D11ShaderResourceView>,
    pub(crate) cutout_sampler: Option<ID3D11SamplerState>,
    pub(crate) cutout_sampler_uv_mode: Option<(u8, u8)>,
    pub(crate) mesh_start_index: u32,
    pub(crate) mesh_index_count: u32,
    pub(crate) vb_offsets: [u32; 3],
    pub(crate) vb_strides: [u32; 3],
    pub(crate) material_cb: ID3D11Buffer,
    pub(crate) vs: ID3D11VertexShader,
    pub(crate) ps: ID3D11PixelShader,
    pub(crate) two_sided: bool,
    pub(crate) local_shadow_two_sided: bool,
    pub(crate) discard_mode: DiscardMode,
    pub(crate) uses_discard: bool,
    pub(crate) pipeline_sort_key: (u64, u32, u32, u64),
    pub(crate) is_transparent: bool,
    pub(crate) is_water: bool,
    pub(crate) is_lightshaft: bool,
    pub(crate) directional_shaft: bool,
    pub(crate) is_decal: bool,
    pub(crate) uses_prev_instancing: bool,
    pub(crate) caustics_refract_rgb: [f32; 3],
    pub(crate) decal_param: [f32; 4],
    pub(crate) decal_mat0: [f32; 4],
    pub(crate) decal_mat1: [f32; 4],
    pub(crate) vs_sys_srvs: Vec<(u32, crate::renderer::gpu_cache::VsSrvRole)>,
    pub(crate) sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub(crate) sys_sampler_slots: Vec<(u32, SysTexRole)>,
    pub(crate) ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub(crate) max_srv_slot: u32,
    pub(crate) ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub(crate) ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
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
    /// Some instance is drawn regardless of its bounds (`always_visible`, or the bounds are not
    /// finite). Without one, `batch_aabb_*` contains every instance's bounds, animated ones
    /// included, so a frustum miss of the batch is a miss of every instance.
    pub(crate) any_unbounded: bool,
    pub(crate) instances: Vec<BatchInstance>,
}
