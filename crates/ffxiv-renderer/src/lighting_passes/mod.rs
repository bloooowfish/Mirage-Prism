mod bank1;
mod csm_casters;
mod csm_shadow;
mod csm_static;
mod directional;
mod local_cull;
mod local_submit;

pub(crate) use csm_casters::{
    CASTER_RING_WINDOWS, CHUNK_INSTANCES, CHUNK_MAX_WINDOWS, INSTANCE_FLOATS, ShadowCasterDraw,
};
pub(crate) use csm_static::DirShadowStaticDepth;
#[cfg(test)]
pub(crate) use {
    csm_casters::CasterLayer,
    csm_static::{CascadeUpdate, plan_cascade_update},
    local_submit::local_light_sort_key,
};

use anyhow::Result;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11Buffer, ID3D11DepthStencilView, ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use super::Renderer;
use super::culling::light_volume::{DepthSideMode, ScissorProjection, project_aabb_scissor};
use super::d3d_helpers::{scissor_to_rect, unbind_ps_srvs, update_dynamic_buffer};
use super::params::{ScissorRect, pack_directional_light_param, pack_fake_specular_param};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::omni_shadow::{BakedLocalShadow, BakedShadowKind};

struct LightBankTargets {
    light_diff_rtv: ID3D11RenderTargetView,
    light_spec_rtv: ID3D11RenderTargetView,
    depth_dsv: ID3D11DepthStencilView,
    depth_copy_srv: ID3D11ShaderResourceView,
    occlusion_srv: ID3D11ShaderResourceView,
    gbuf_0: ID3D11ShaderResourceView,
    gbuf_1: ID3D11ShaderResourceView,
    gbuf_2: ID3D11ShaderResourceView,
    gbuf_3: ID3D11ShaderResourceView,
    gbuf_4: ID3D11ShaderResourceView,
    light_draw_cb: ID3D11Buffer,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum VolMeshKind {
    Quad,
    Sphere,
    Cone,
    Box,
}

#[derive(Clone, Copy)]
pub(crate) struct PreparedLocalLight {
    pub(crate) light_idx: usize,
    pub(crate) l_scale: f32,
    pub(crate) vol_mesh: VolMeshKind,
    pub(crate) depth_mode: DepthSideMode,
    pub(crate) vol_world: Mat4,
    pub(crate) scissor: ScissorRect,
}
