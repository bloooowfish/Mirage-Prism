mod bank;
mod depth_render;
mod math;
mod refresh;
mod selection;
mod submission;

pub use bank::ShadowChanges;
pub(super) use bank::{OmniShadowBank, ShadowScene};
pub use depth_render::CasterFilter;
pub(crate) use depth_render::{CasterPrefilter, ShadowBindCache};
use depth_render::{
    ShadowFaceState, collect_light_candidate_batches, create_depth_target, dynamic_caster_batches,
    prefilter_casters, render_depth_face,
};
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) use math::plane_shadow_half_extent;
pub use math::{
    BakedLocalShadow, BakedShadowKind, LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16, MAX_LOCAL_SHADOW_DISTANCE,
    MAX_OMNI_SHADOWS, SHADOW_FADE_DURATION_SEC, TETRA_FACES, TETRA_FOV_DEG, compute_plane_skew,
    compute_shadow_near_far, frustum_reach, local_shadow_depth_bias_d16, local_shadow_two_sided,
    pack_omni_shadow_param, perspective_rh_d3d11, shadow_look_at_rh_dir,
    should_exclude_self_shadow,
};
use math::{
    ShadowTexture, create_omni_shadow_entry, create_plane_shadow_entry, create_spot_shadow_entry,
    is_dormant_window_light, ortho_rh_d3d11,
};
#[cfg(test)]
pub use math::{TETRA_HALF_FOV_TAN, d3d11_cubemap_face_dir, tetrahedral_face_for_dir};
pub use selection::step_shadow_fade;
#[cfg(test)]
pub use selection::{
    DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS, light_includes_furniture_casters, light_signed_distance,
    meets_retail_shadow_intensity_cutoff, rank_shadow_candidates, select_dynamic_shadow_slots,
};
pub(super) use submission::ShadowDepthPass;

#[cfg(any(test, feature = "test-hooks"))]
pub mod test_hooks {
    pub use super::bank::{OmniShadowBank, ShadowChanges, ShadowScene, target_spec_for_light};
    pub use super::selection::{
        assign_ranked, rank_visible_shadow_candidates, rank_visible_shadow_candidates_for_env,
    };
    pub use super::submission::ShadowWriter;
    pub type ShadowTexture = super::ShadowTexture;

    pub fn create_depth_target(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        size: u32,
    ) -> anyhow::Result<ShadowTexture> {
        super::create_depth_target(device, size)
    }

    pub fn create_black_cube_array_srv(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    ) -> anyhow::Result<(
        windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
        windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
    )> {
        crate::renderer::d3d_helpers::create_black_cube_array_srv(device)
    }
}

use anyhow::Result;
use bytemuck::cast_slice;
#[cfg(test)]
use glam::Mat4;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_VIEWPORT, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11ShaderResourceView,
};

use crate::assets::env::EvaluatedEnv;
use crate::renderer::PreparedBatch;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::{ShadowResolution, ShadowSoftness};
use crate::scene::{SceneLight, SceneLightShape};
