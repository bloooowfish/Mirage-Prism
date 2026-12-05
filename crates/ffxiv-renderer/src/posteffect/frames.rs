use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use super::PostOutputSlot;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::types::{GlareQuality, OutputLutMode};

#[derive(Clone, Copy, Debug)]
pub struct DofCocLutParams {
    pub cam_near: f32,
    pub cam_far: f32,
    pub focus_dist: f32,
    pub aperture_fstop: f32,
}

pub struct PreTonemapFrame<'a> {
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub hdr_srv: &'a ID3D11ShaderResourceView,
    pub view_pos_srv: &'a ID3D11ShaderResourceView,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub depth_prev_srv: &'a ID3D11ShaderResourceView,
    pub velocity_srv: &'a ID3D11ShaderResourceView,
    /// `None` until a DoF frame has created the mask.
    pub dof_mask_srv: Option<&'a ID3D11ShaderResourceView>,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub env: &'a EvaluatedEnv,
    pub view: Mat4,
    pub proj: Mat4,
    pub prev_proj_inv: Mat4,
    pub cam_near: f32,
    pub cam_far: f32,
    pub exposure: f32,
    pub dt_sec: f32,
    pub enable_auto_exposure: bool,
    pub enable_dof: bool,
    pub dof_focus_dist: f32,
    pub dof_aperture: f32,
    pub glare_quality: GlareQuality,
    pub enable_godrays: bool,
    pub enable_taa: bool,
}

pub struct PostTonemapFrame<'a> {
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub depth_prev_srv: &'a ID3D11ShaderResourceView,
    pub velocity_srv: &'a ID3D11ShaderResourceView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub env: &'a EvaluatedEnv,
    pub cam_vel_mat: Mat4,
    pub soft_focus: f32,
    pub chromatic_aberration: f32,
    pub enable_taa: bool,
    pub enable_fxaa: bool,
    pub enable_vignette: bool,
    pub enable_motion_blur: bool,
    pub motion_blur_strength: f32,
    pub has_overlay_vfx: bool,
}

pub struct ToneAdjustFrame<'a> {
    pub input_slot: PostOutputSlot,
    pub present_rtv: &'a ID3D11RenderTargetView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub gamma: f32,
    pub lut_mode: OutputLutMode,
    pub lut_strength: f32,
}

pub struct FogPassFrame<'a> {
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub point_clamp: &'a ID3D11SamplerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub env: &'a EvaluatedEnv,
    pub cam_pos: Vec3,
    pub view: Mat4,
    pub proj: Mat4,
    pub cam_near: f32,
    pub cam_far: f32,
    pub is_indoor: bool,
}
