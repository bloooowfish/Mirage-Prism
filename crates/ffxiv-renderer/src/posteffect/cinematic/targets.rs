use anyhow::Result;
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_COLOR_WRITE_ENABLE_BLUE,
    D3D11_COLOR_WRITE_ENABLE_GREEN, D3D11_COLOR_WRITE_ENABLE_RED, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11InputLayout,
    ID3D11RenderTargetView, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::core::s;

use crate::renderer::d3d_helpers::{BlendSeparateSpec, create_blend_separate, create_rt_target};
use crate::renderer::gpu_cache::create_immutable_buffer;

pub(super) struct CinematicTargets {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) half_w: u32,
    pub(super) half_h: u32,
    pub(super) q_w: u32,
    pub(super) q_h: u32,
    pub(super) dof_weight_rtv: ID3D11RenderTargetView,
    pub(super) dof_weight_srv: ID3D11ShaderResourceView,
    pub(super) dof_source_rtv: [ID3D11RenderTargetView; 2],
    pub(super) dof_source_srv: [ID3D11ShaderResourceView; 2],
    pub(super) dof_near1_rtv: ID3D11RenderTargetView,
    pub(super) dof_near1_srv: ID3D11ShaderResourceView,
    pub(super) dof_far1_rtv: ID3D11RenderTargetView,
    pub(super) dof_far1_srv: ID3D11ShaderResourceView,
    pub(super) dof_near2_up_rtv: ID3D11RenderTargetView,
    pub(super) dof_near2_up_srv: ID3D11ShaderResourceView,
    pub(super) dof_q_tmp_rtv: ID3D11RenderTargetView,
    pub(super) dof_q_tmp_srv: ID3D11ShaderResourceView,
    pub(super) dof_near2_rtv: ID3D11RenderTargetView,
    pub(super) dof_near2_srv: ID3D11ShaderResourceView,
    pub(super) dof_far2_rtv: ID3D11RenderTargetView,
    pub(super) dof_far2_srv: ID3D11ShaderResourceView,
    pub(super) mb_vel_rtv: ID3D11RenderTargetView,
    pub(super) mb_vel_srv: ID3D11ShaderResourceView,
    pub(super) mb_speed_rtv: ID3D11RenderTargetView,
    pub(super) mb_speed_srv: ID3D11ShaderResourceView,
    pub(super) mb_blur_rtv: ID3D11RenderTargetView,
    pub(super) mb_blur_srv: ID3D11ShaderResourceView,
    pub(super) godrays_a_rtv: ID3D11RenderTargetView,
    pub(super) godrays_a_srv: ID3D11ShaderResourceView,
    pub(super) godrays_b_rtv: ID3D11RenderTargetView,
    pub(super) godrays_b_srv: ID3D11ShaderResourceView,
    pub(super) halo_rtv: ID3D11RenderTargetView,
    pub(super) halo_srv: ID3D11ShaderResourceView,
}

impl CinematicTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_w = (width / 2).max(16);
        let half_h = (height / 2).max(16);
        let q_w = (width / 4).max(16);
        let q_h = (height / 4).max(16);
        let f16 = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let u8 = DXGI_FORMAT_R8G8B8A8_UNORM;

        let (_, dof_weight_rtv, dof_weight_srv) = create_rt_target(device, width, height, f16)?;
        let (_, ds0_r, ds0_s) = create_rt_target(device, half_w, half_h, f16)?;
        let (_, ds1_r, ds1_s) = create_rt_target(device, half_w, half_h, f16)?;
        let (_, dof_near1_rtv, dof_near1_srv) = create_rt_target(device, half_w, half_h, f16)?;
        let (_, dof_far1_rtv, dof_far1_srv) = create_rt_target(device, half_w, half_h, f16)?;
        let (_, dof_near2_up_rtv, dof_near2_up_srv) =
            create_rt_target(device, half_w, half_h, f16)?;
        let (_, dof_q_tmp_rtv, dof_q_tmp_srv) = create_rt_target(device, q_w, q_h, f16)?;
        let (_, dof_near2_rtv, dof_near2_srv) = create_rt_target(device, q_w, q_h, f16)?;
        let (_, dof_far2_rtv, dof_far2_srv) = create_rt_target(device, q_w, q_h, f16)?;

        let (_, mb_vel_rtv, mb_vel_srv) = create_rt_target(device, half_w, half_h, f16)?;
        let (_, mb_speed_rtv, mb_speed_srv) = create_rt_target(device, half_w, half_h, u8)?;
        let (_, mb_blur_rtv, mb_blur_srv) = create_rt_target(device, half_w, half_h, u8)?;

        let (_, godrays_a_rtv, godrays_a_srv) = create_rt_target(device, q_w, q_h, f16)?;
        let (_, godrays_b_rtv, godrays_b_srv) = create_rt_target(device, q_w, q_h, f16)?;
        let (_, halo_rtv, halo_srv) = create_rt_target(device, q_w, q_h, f16)?;

        Ok(Self {
            width,
            height,
            half_w,
            half_h,
            q_w,
            q_h,
            dof_weight_rtv,
            dof_weight_srv,
            dof_source_rtv: [ds0_r, ds1_r],
            dof_source_srv: [ds0_s, ds1_s],
            dof_near1_rtv,
            dof_near1_srv,
            dof_far1_rtv,
            dof_far1_srv,
            dof_near2_up_rtv,
            dof_near2_up_srv,
            dof_q_tmp_rtv,
            dof_q_tmp_srv,
            dof_near2_rtv,
            dof_near2_srv,
            dof_far2_rtv,
            dof_far2_srv,
            mb_vel_rtv,
            mb_vel_srv,
            mb_speed_rtv,
            mb_speed_srv,
            mb_blur_rtv,
            mb_blur_srv,
            godrays_a_rtv,
            godrays_a_srv,
            godrays_b_rtv,
            godrays_b_srv,
            halo_rtv,
            halo_srv,
        })
    }
}

pub(super) fn create_sampling_triangle(
    device: &ID3D11Device,
    bc4: &[u8],
    bc16: &[u8],
) -> Result<(ID3D11InputLayout, ID3D11InputLayout, ID3D11Buffer)> {
    let elem = [D3D11_INPUT_ELEMENT_DESC {
        SemanticName: s!("POSITION"),
        SemanticIndex: 0,
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: 0,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    }];
    let mut layout_sampling4 = None;
    let mut layout_sampling16 = None;
    // SAFETY: The semantic names, element descriptors, and shader bytecodes remain live throughout layout creation.
    unsafe {
        device.CreateInputLayout(&elem, bc4, Some(&mut layout_sampling4))?;
        device.CreateInputLayout(&elem, bc16, Some(&mut layout_sampling16))?;
    }
    let tri_verts: [[f32; 4]; 3] = [
        [0.0, 0.0, 0.0, 0.0],
        [2.0, 0.0, 2.0, 0.0],
        [0.0, 2.0, 0.0, 2.0],
    ];
    let sampling_tri_vb = create_immutable_buffer(
        device,
        cast_slice(&tri_verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    Ok((
        layout_sampling4.unwrap(),
        layout_sampling16.unwrap(),
        sampling_tri_vb,
    ))
}

pub(super) fn create_add_rgb_blend(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let rgb_mask = (D3D11_COLOR_WRITE_ENABLE_RED.0
        | D3D11_COLOR_WRITE_ENABLE_GREEN.0
        | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8;
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: true,
            src_blend: D3D11_BLEND_ONE,
            dest_blend: D3D11_BLEND_ONE,
            src_blend_alpha: D3D11_BLEND_ONE,
            dest_blend_alpha: D3D11_BLEND_ZERO,
            write_mask: rgb_mask,
        },
    )
}
