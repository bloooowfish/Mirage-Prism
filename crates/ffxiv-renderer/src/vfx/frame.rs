use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};

use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::scene::SceneLight;

#[derive(Clone, Copy)]
pub struct VfxRenderFrame<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub camera_pos: Vec3,
    pub inv_view: Mat4,
    pub vp_mat: Mat4,
    pub proj: Mat4,
    pub frustum: &'a Frustum,
    pub hiz: Option<&'a HiZOcclusion>,
    pub cam_near: f32,
    pub cam_far: f32,
    pub width: f32,
    pub height: f32,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub reflection_cube_srv: &'a ID3D11ShaderResourceView,
    pub adapted_lum_srv: &'a ID3D11ShaderResourceView,
    pub scene_lights: &'a [SceneLight],
    pub ambient_lin: [f32; 3],
    pub dir_toward_surface: Vec3,
    pub dir_col_lin: [f32; 3],
    pub hdr_scale: f32,
    pub tm_blend: f32,
    pub level_scale: f32,
    pub ds_read_only: &'a ID3D11DepthStencilState,
    pub ds_disabled: &'a ID3D11DepthStencilState,
    pub rs_cull_back: &'a ID3D11RasterizerState,
    pub rs_cull_front: &'a ID3D11RasterizerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub elapsed_sec: f32,
    pub show_furniture: bool,
    pub legacy_vfx_hlsl: bool,
    pub bucket_filter: Option<ApricotRenderBucket>,
    pub dof_lut_override: Option<(&'a ID3D11ShaderResourceView, f32, f32)>,
}

#[derive(Clone, Copy)]
pub struct VfxDecalFrame<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub vp_mat: Mat4,
    pub proj: Mat4,
    pub cam_near: f32,
    pub cam_far: f32,
    pub width: f32,
    pub height: f32,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub reflection_cube_srv: &'a ID3D11ShaderResourceView,
    pub adapted_lum_srv: &'a ID3D11ShaderResourceView,
    pub ds_disabled: &'a ID3D11DepthStencilState,
    pub rs_cull_front: &'a ID3D11RasterizerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_clamp: &'a ID3D11SamplerState,
}
