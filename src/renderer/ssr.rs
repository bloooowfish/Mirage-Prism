use anyhow::{Context, Result, anyhow};
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D11_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_UNORDERED_ACCESS, D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_COMPARISON_ALWAYS,
    D3D11_COMPARISON_EQUAL, D3D11_COMPARISON_GREATER_EQUAL, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ALL,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_RENDER_TARGET_VIEW_DESC,
    D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_STENCIL_OP_KEEP,
    D3D11_STENCIL_OP_REPLACE, D3D11_TEXTURE2D_DESC, D3D11_UAV_DIMENSION_TEXTURE2D,
    D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11BlendState,
    ID3D11Buffer, ID3D11ComputeShader, ID3D11DepthStencilState, ID3D11DepthStencilView,
    ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11UnorderedAccessView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R24G8_TYPELESS,
    DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;
use crate::assets::shcd::ShcdProgram;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::d3d_helpers::{
    create_disabled_ds, create_dynamic_cb, create_rt_target, unbind_ps_srvs, update_dynamic_buffer,
};
use crate::renderer::types::SsrQuality;

/// Packs the 80-byte (`5 * float4`) `g_ReflectionParameter` CB for `Reflection*.shcd`.
pub fn pack_general_reflection_param(
    w: f32,
    h: f32,
    mip_level: u32,
    power_scale: f32,
    roughness_threshold: f32,
    enable_adjust_spec_mask: bool,
) -> [u8; 80] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let rows: [[f32; 4]; 5] = [
        [inv_w, inv_h, 0.5 * inv_w, 0.5 * inv_h],
        [16.0, 32.0, 1.0 / 16.0, 0.5],
        [0.0, power_scale, f32::from_bits(mip_level), roughness_threshold],
        [1.0, 1.0, 0.0, 0.0],
        [
            0.0,
            0.0,
            if enable_adjust_spec_mask { 1.0 } else { 0.0 },
            0.0,
        ],
    ];
    let mut out = [0u8; 80];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 144-byte (`9 * float4`) `g_ReflectionParameter` CB for `WaterReflection*.shcd` and
/// `WaterRaytracing*.shcd`.
pub fn pack_water_reflection_param(
    full_w: f32,
    full_h: f32,
    half_w: f32,
    half_h: f32,
    base_mip: u32,
) -> [u8; 144] {
    let fw = full_w.max(1.0);
    let fh = full_h.max(1.0);
    let hw = half_w.max(1.0);
    let hh = half_h.max(1.0);
    let inv_fw = 1.0 / fw;
    let inv_fh = 1.0 / fh;
    let inv_hw = 1.0 / hw;
    let inv_hh = 1.0 / hh;

    // 8 symmetric half-weights for offsets [1, 3, 5, 7, 9, 11, 13, 15], sigma = 3.5 -> sum = 0.5.
    let offsets = [1.0f32, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0];
    let sigma = 3.5f32;
    let two_sigma2 = 2.0 * sigma * sigma;
    let mut w = [0.0f32; 8];
    let mut sum = 0.0f32;
    for (i, &x) in offsets.iter().enumerate() {
        let g = (-x * x / two_sigma2).exp();
        w[i] = g;
        sum += g;
    }
    let norm = 0.5 / sum;
    for wi in &mut w {
        *wi *= norm;
    }

    let rows: [[f32; 4]; 9] = [
        [inv_hw, inv_hh, 0.5 * inv_hw, 0.5 * inv_hh],
        [inv_fw, inv_fh, 0.5 * inv_fw, 0.5 * inv_fh],
        [inv_fw, inv_fh, 0.5 * inv_fw, 0.5 * inv_fh],
        [0.0; 4],
        [0.0, 0.0, 1.0, 0.0],
        [w[0], w[1], w[2], w[3]],
        [w[4], w[5], w[6], w[7]],
        [1.0, 1.0, 0.0, 0.0],
        [f32::from_bits(base_mip), 0.0, 0.0, 0.0],
    ];
    let mut out = [0u8; 144];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 48-byte (`3 * float4`) `g_ScreenParameter` CB expected by raytracing shaders.
pub fn pack_screen_param(w: f32, h: f32) -> [u8; 48] {
    let w = w.max(1.0);
    let h = h.max(1.0);
    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;
    let rows: [[f32; 4]; 3] = [
        [w, h, inv_w, inv_h],
        [w, h, inv_w, inv_h],
        [1.0, 1.0, 1.0, 1.0],
    ];
    let mut out = [0u8; 48];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs transposed 3x4 `(view * world)` rows into the 64-byte `g_InstanceParameter` CB
/// expected by `WaterReflectionVS.shcd`.
pub fn pack_water_instance_matrix(view: Mat4, world: Mat4) -> [u8; 64] {
    let mut rows = [[0.0f32; 4]; 4];
    write_mat4_rows(&mut rows, 0, view * world, 3);
    rows[3] = [1.0, 1.0, 1.0, 1.0];
    let mut out = [0u8; 64];
    out.copy_from_slice(cast_slice(&rows));
    out
}

struct SsrTargets {
    half_w: u32,
    half_h: u32,
    mips: u32,
    hiz_srv: ID3D11ShaderResourceView,
    hiz_uavs: [ID3D11UnorderedAccessView; 4],
    ssr_dsv: ID3D11DepthStencilView,
    ssr_normal_rtv: ID3D11RenderTargetView,
    ssr_normal_srv: ID3D11ShaderResourceView,
    ssr_mask_rtv: ID3D11RenderTargetView,
    ssr_mask_srv: ID3D11ShaderResourceView,
    ssr_ray_rtvs: Vec<ID3D11RenderTargetView>,
    ssr_ray_srv: ID3D11ShaderResourceView,
    ssr_tmp_rtvs: Vec<ID3D11RenderTargetView>,
    ssr_tmp_srv: ID3D11ShaderResourceView,
    water_ray_rtv: ID3D11RenderTargetView,
    water_ray_srv: ID3D11ShaderResourceView,
    water_tmp_rtv: ID3D11RenderTargetView,
    water_tmp_srv: ID3D11ShaderResourceView,
    water_blur_rtv: ID3D11RenderTargetView,
    water_blur_srv: ID3D11ShaderResourceView,
}

pub struct SsrPipeline {
    cs_hiz: ID3D11ComputeShader,
    refl_vs: ID3D11VertexShader,
    refl_normal_ps: ID3D11PixelShader,
    refl_mask_ps: ID3D11PixelShader,
    refl_raytrace_ps: ID3D11PixelShader,
    refl_blur_x_ps: ID3D11PixelShader,
    refl_blur_y_ps: ID3D11PixelShader,
    refl_distortion_ps: ID3D11PixelShader,
    refl_merge_vs: ID3D11VertexShader,
    refl_merge_ps: ID3D11PixelShader,

    pub water_refl_vs_bytecode: Vec<u8>,
    water_refl_vs: ID3D11VertexShader,
    water_mask_low_ps: ID3D11PixelShader,
    water_mask_high_ps: ID3D11PixelShader,
    water_ray_low_ps: ID3D11PixelShader,
    water_ray_high_ps: ID3D11PixelShader,
    water_blur1_x_vs: ID3D11VertexShader,
    water_blur1_y_vs: ID3D11VertexShader,
    water_blur1_ps: ID3D11PixelShader,
    water_blur_merge_vs: ID3D11VertexShader,
    water_blur_merge_ps: ID3D11PixelShader,

    cb_refl: ID3D11Buffer,
    cb_water_refl: ID3D11Buffer,
    cb_screen: ID3D11Buffer,
    cb_water_inst: ID3D11Buffer,

    ds_disabled: ID3D11DepthStencilState,
    ds_ssr_mask: ID3D11DepthStencilState,
    ds_ssr_raytrace: ID3D11DepthStencilState,
    ds_water_refl_mask: ID3D11DepthStencilState,
    ds_water_refl_ray: ID3D11DepthStencilState,

    targets: SsrTargets,
}

impl SsrPipeline {
    pub fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let cs_hiz = load_cs(device, assets, "shader/sm5/compute/CreateHierarchicalZ.shcd")?;
        let refl_vs = load_vs(device, assets, "shader/sm5/shcd/ReflectionVS.shcd")?.0;
        let refl_normal_ps = load_ps(device, assets, "shader/sm5/shcd/ReflectionNormalPS.shcd")?;
        let refl_mask_ps = load_ps(device, assets, "shader/sm5/shcd/ReflectionMaskPS.shcd")?;
        let refl_raytrace_ps =
            load_ps(device, assets, "shader/sm5/shcd/ReflectionRaytracingPS.shcd")?;
        let refl_blur_x_ps = load_ps(device, assets, "shader/sm5/shcd/ReflectionBlurXPS.shcd")?;
        let refl_blur_y_ps = load_ps(device, assets, "shader/sm5/shcd/ReflectionBlurYPS.shcd")?;
        let refl_distortion_ps =
            load_ps(device, assets, "shader/sm5/shcd/ReflectionDistortionPS.shcd")?;
        let refl_merge_vs = load_vs(device, assets, "shader/sm5/shcd/ReflectionMergeVS.shcd")?.0;
        let refl_merge_ps = load_ps(device, assets, "shader/sm5/shcd/ReflectionMergePS.shcd")?;

        let (water_refl_vs, water_refl_vs_bytecode) =
            load_vs(device, assets, "shader/sm5/shcd/WaterReflectionVS.shcd")?;
        let water_mask_low_ps =
            load_ps(device, assets, "shader/sm5/shcd/WaterReflectionMaskLowPS.shcd")?;
        let water_mask_high_ps = load_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionMaskHighPS.shcd",
        )?;
        let water_ray_low_ps = load_ps(device, assets, "shader/sm5/shcd/WaterRaytracingLowPS.shcd")?;
        let water_ray_high_ps =
            load_ps(device, assets, "shader/sm5/shcd/WaterRaytracingHighPS.shcd")?;
        let water_blur1_x_vs = load_vs(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurXVS.shcd",
        )?
        .0;
        let water_blur1_y_vs = load_vs(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurYVS.shcd",
        )?
        .0;
        let water_blur1_ps = load_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionFirstBlurPS.shcd",
        )?;
        let water_blur_merge_vs = load_vs(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionBlurMergeVS.shcd",
        )?
        .0;
        let water_blur_merge_ps = load_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterReflectionBlurMergePS.shcd",
        )?;

        let cb_refl = create_dynamic_cb(device, 80)?;
        let cb_water_refl = create_dynamic_cb(device, 144)?;
        let cb_screen = create_dynamic_cb(device, 48)?;
        let cb_water_inst = create_dynamic_cb(device, 64)?;

        let ds_disabled = create_disabled_ds(device)?;
        let ds_ssr_mask = create_stencil_write_ds(device, false, D3D11_COMPARISON_ALWAYS)?;
        let ds_ssr_raytrace = create_stencil_equal_ds(device, false, D3D11_COMPARISON_ALWAYS)?;
        let ds_water_refl_mask =
            create_stencil_write_ds(device, true, D3D11_COMPARISON_GREATER_EQUAL)?;
        let ds_water_refl_ray =
            create_stencil_equal_ds(device, true, D3D11_COMPARISON_EQUAL)?;

        let targets = create_ssr_targets(device, ctx, width, height)?;

        Ok(Self {
            cs_hiz,
            refl_vs,
            refl_normal_ps,
            refl_mask_ps,
            refl_raytrace_ps,
            refl_blur_x_ps,
            refl_blur_y_ps,
            refl_distortion_ps,
            refl_merge_vs,
            refl_merge_ps,
            water_refl_vs_bytecode,
            water_refl_vs,
            water_mask_low_ps,
            water_mask_high_ps,
            water_ray_low_ps,
            water_ray_high_ps,
            water_blur1_x_vs,
            water_blur1_y_vs,
            water_blur1_ps,
            water_blur_merge_vs,
            water_blur_merge_ps,
            cb_refl,
            cb_water_refl,
            cb_screen,
            cb_water_inst,
            ds_disabled,
            ds_ssr_mask,
            ds_ssr_raytrace,
            ds_water_refl_mask,
            ds_water_refl_ray,
            targets,
        })
    }

    pub fn resize(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.targets = create_ssr_targets(device, ctx, width, height)?;
        Ok(())
    }

    pub fn water_reflection_srv(&self) -> &ID3D11ShaderResourceView {
        &self.targets.water_tmp_srv
    }

    /// Generates half-res 4-mip min/max Hi-Z pyramid via `CreateHierarchicalZ.shcd` (`u1..u4`).
    pub fn dispatch_hiz(
        &self,
        ctx: &ID3D11DeviceContext,
        depth_copy_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
    ) {
        let uavs = [
            Some(self.targets.hiz_uavs[0].clone()),
            Some(self.targets.hiz_uavs[1].clone()),
            Some(self.targets.hiz_uavs[2].clone()),
            Some(self.targets.hiz_uavs[3].clone()),
        ];
        let srvs = [Some(depth_copy_srv.clone())];
        let samplers = [Some(point_clamp.clone())];
        let empty_uavs: [Option<ID3D11UnorderedAccessView>; 4] = Default::default();
        let empty_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];

        // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
        unsafe {
            ctx.CSSetShader(&self.cs_hiz, None);
            ctx.CSSetShaderResources(0, Some(&srvs));
            ctx.CSSetSamplers(0, Some(&samplers));
            ctx.CSSetUnorderedAccessViews(1, 4, Some(uavs.as_ptr()), None);
            ctx.Dispatch(
                self.targets.half_w.div_ceil(8),
                self.targets.half_h.div_ceil(8),
                1,
            );
            ctx.CSSetUnorderedAccessViews(1, 4, Some(empty_uavs.as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&empty_srvs));
            ctx.CSSetShader(None, None);
        }
    }

    /// Executes Pass 9 General SSR (`ReflectionNormal -> Mask -> Raytrace -> Mip Blur -> Distortion -> Merge`).
    #[expect(clippy::too_many_arguments, reason = "remediation: group the frame targets and immutable SSR pipeline state")]
    #[expect(clippy::too_many_lines, reason = "remediation: extract the SSR mask, ray trace, blur and composite stages")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting render_general_ssr into draw stages")]
    pub fn render_general_ssr(
        &self,
        ctx: &ID3D11DeviceContext,
        full_w: f32,
        full_h: f32,
        comp_layout: &ID3D11InputLayout,
        comp_vb: &ID3D11Buffer,
        cb_camera: &ID3D11Buffer,
        spm_srv: &ID3D11ShaderResourceView,
        gbuf_srv: &[ID3D11ShaderResourceView; 5],
        hdr_copy_srv: &ID3D11ShaderResourceView,
        hdr_rtv: &ID3D11RenderTargetView,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        rs_cull_back: &ID3D11RasterizerState,
        bs_opaque: &ID3D11BlendState,
        bs_ssr_merge: &ID3D11BlendState,
    ) -> Result<()> {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let half_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: hw,
            Height: hh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let full_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: full_w,
            Height: full_h,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        unbind_ps_srvs(ctx);
        let base_cb = pack_general_reflection_param(hw, hh, 0, 2.5, 0.8, false);
        update_dynamic_buffer(ctx, &self.cb_refl, &base_cb)?;
        let screen_cb = pack_screen_param(hw, hh);
        update_dynamic_buffer(ctx, &self.cb_screen, &screen_cb)?;

        unsafe {
            ctx.ClearDepthStencilView(
                &self.targets.ssr_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&self.targets.ssr_mask_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.ssr_ray_rtvs[0], &[0.0; 4]);
            ctx.RSSetState(rs_cull_back);
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.IASetInputLayout(comp_layout);
            let stride = 16u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(comp_vb.clone())), Some(&stride), Some(&offset));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            // 1. ReflectionNormalPS (t0..t2 = GB0, GB1, GB4)
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.ssr_normal_rtv.clone())]), None);
            ctx.VSSetShader(&self.refl_vs, None);
            ctx.VSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShader(&self.refl_normal_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(gbuf_srv[0].clone()),
                    Some(gbuf_srv[1].clone()),
                    Some(gbuf_srv[4].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 2. ReflectionMaskPS (Stencil ALWAYS REPLACE Ref 1 -> ssr_mask + ssr_dsv)
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_ssr_mask, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.ssr_mask_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.PSSetShader(&self.refl_mask_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(cb_camera.clone()), None, Some(self.cb_refl.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(spm_srv.clone()),
                    Some(self.targets.hiz_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                    Some(gbuf_srv[0].clone()),
                    Some(gbuf_srv[1].clone()),
                    Some(gbuf_srv[2].clone()),
                    Some(gbuf_srv[4].clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 3. ReflectionRaytracingPS (Stencil EQUAL Ref 1 -> ssr_ray[0])
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_ssr_raytrace, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.ssr_ray_rtvs[0].clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.PSSetShader(&self.refl_raytrace_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(cb_camera.clone()),
                    None,
                    Some(self.cb_refl.clone()),
                    Some(self.cb_screen.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(hdr_copy_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                    Some(self.targets.ssr_mask_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(point_clamp.clone()),
                    Some(point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 4. Mip blur chain (ReflectionVS + BlurXPS/BlurYPS reading v2.xy)
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
        }
        for m in 1..self.targets.mips {
            let mw = (self.targets.half_w >> m).max(1) as f32;
            let mh = (self.targets.half_h >> m).max(1) as f32;
            let src_w = (self.targets.half_w >> (m - 1)).max(1) as f32;
            let src_h = (self.targets.half_h >> (m - 1)).max(1) as f32;
            let mip_vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: mw,
                Height: mh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };

            let cb_x = pack_general_reflection_param(src_w, src_h, m, 2.5, 0.8, false);
            update_dynamic_buffer(ctx, &self.cb_refl, &cb_x)?;
            unsafe {
                ctx.RSSetViewports(Some(&[mip_vp]));
                ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.ssr_tmp_rtvs[m as usize].clone())]),
                    None,
                );
                ctx.PSSetShader(&self.refl_blur_x_ps, None);
                ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_ray_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.OMSetRenderTargets(None, None);
            }
            unbind_ps_srvs(ctx);

            let cb_y = pack_general_reflection_param(mw, mh, m, 2.5, 0.8, false);
            update_dynamic_buffer(ctx, &self.cb_refl, &cb_y)?;
            unsafe {
                ctx.OMSetRenderTargets(
                    Some(&[Some(self.targets.ssr_ray_rtvs[m as usize].clone())]),
                    None,
                );
                ctx.PSSetShader(&self.refl_blur_y_ps, None);
                ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_tmp_srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.Draw(3, 0);
                ctx.OMSetRenderTargets(None, None);
            }
            unbind_ps_srvs(ctx);
        }

        // 5. ReflectionDistortionPS -> ssr_tmp[0]
        let max_mip = self.targets.mips.saturating_sub(1).min(6);
        let cb_dist = pack_general_reflection_param(hw, hh, max_mip, 2.5, 0.8, false);
        update_dynamic_buffer(ctx, &self.cb_refl, &cb_dist)?;
        unsafe {
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.ssr_tmp_rtvs[0].clone())]), None);
            ctx.PSSetShader(&self.refl_distortion_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(cb_camera.clone()), None, Some(self.cb_refl.clone())]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(self.targets.ssr_ray_srv.clone()),
                    Some(self.targets.ssr_normal_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(point_clamp.clone()),
                    Some(linear_clamp.clone()),
                    Some(point_clamp.clone()),
                ]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 6. ReflectionMergePS -> hdr_rtv (bs_ssr_merge: SRC_COLOR + ONE, RGB mask)
        update_dynamic_buffer(ctx, &self.cb_refl, &base_cb)?;
        unsafe {
            ctx.RSSetViewports(Some(&[full_vp]));
            ctx.OMSetBlendState(bs_ssr_merge, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.VSSetShader(&self.refl_merge_vs, None);
            ctx.PSSetShader(&self.refl_merge_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_refl.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.ssr_tmp_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        unbind_ps_srvs(ctx);
        Ok(())
    }

    /// Executes Water SSR (`WaterReflectionMask -> WaterRaytracing -> FirstBlurX -> FirstBlurY -> BlurMerge`).
    #[expect(clippy::too_many_arguments, reason = "remediation: group the water reflection pass resources and samplers")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting render_water_ssr into draw stages")]
    pub fn render_water_ssr(
        &self,
        ctx: &ID3D11DeviceContext,
        quality: SsrQuality,
        full_w: f32,
        full_h: f32,
        comp_layout: &ID3D11InputLayout,
        comp_vb: &ID3D11Buffer,
        cb_camera: &ID3D11Buffer,
        view_pos_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        rs_cull_back: &ID3D11RasterizerState,
        bs_opaque: &ID3D11BlendState,
        mut draw_water_geom: impl FnMut(&ID3D11DeviceContext, &ID3D11Buffer) -> Result<()>,
    ) -> Result<()> {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let half_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: hw,
            Height: hh,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let base_mip = if quality == SsrQuality::High { 0 } else { 1 };
        let water_cb = pack_water_reflection_param(full_w, full_h, hw, hh, base_mip);
        update_dynamic_buffer(ctx, &self.cb_water_refl, &water_cb)?;
        let screen_cb = pack_screen_param(hw, hh);
        update_dynamic_buffer(ctx, &self.cb_screen, &screen_cb)?;

        let mask_ps = if quality == SsrQuality::High {
            &self.water_mask_high_ps
        } else {
            &self.water_mask_low_ps
        };
        let ray_ps = if quality == SsrQuality::High {
            &self.water_ray_high_ps
        } else {
            &self.water_ray_low_ps
        };

        unbind_ps_srvs(ctx);
        unsafe {
            ctx.ClearDepthStencilView(
                &self.targets.ssr_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&self.targets.water_ray_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.water_tmp_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.water_blur_rtv, &[0.0; 4]);
            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);

            // 1. WaterReflectionMask (writes ssr_dsv depth + stencil Ref 1)
            ctx.OMSetDepthStencilState(&self.ds_water_refl_mask, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.water_tmp_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.VSSetShader(&self.water_refl_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(cb_camera.clone())]));
            ctx.PSSetShader(mask_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(cb_camera.clone()),
                    None,
                    Some(self.cb_water_refl.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(view_pos_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
        }
        draw_water_geom(ctx, &self.cb_water_inst)?;
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 2. WaterRaytracing (Depth EQUAL + Stencil EQUAL Ref 1 -> water_ray_rtv)
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_water_refl_ray, 1);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.water_ray_rtv.clone())]),
                Some(&self.targets.ssr_dsv),
            );
            ctx.VSSetShader(&self.water_refl_vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(cb_camera.clone())]));
            ctx.PSSetShader(ray_ps, None);
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(cb_camera.clone()),
                    None,
                    Some(self.cb_water_refl.clone()),
                    Some(self.cb_screen.clone()),
                ]),
            );
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.hiz_srv.clone()),
                    Some(hdr_copy_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(point_clamp.clone()), Some(linear_clamp.clone())]),
            );
        }
        draw_water_geom(ctx, &self.cb_water_inst)?;
        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        // 3. FirstBlurX -> FirstBlurY -> BlurMerge -> water_tmp_rtv
        unsafe {
            ctx.RSSetState(rs_cull_back);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.IASetInputLayout(comp_layout);
            let stride = 16u32;
            let offset = 0u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(comp_vb.clone())), Some(&stride), Some(&offset));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            ctx.OMSetRenderTargets(Some(&[Some(self.targets.water_tmp_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur1_x_vs, None);
            ctx.VSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShader(&self.water_blur1_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.water_ray_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.water_blur_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur1_y_vs, None);
            ctx.PSSetShader(&self.water_blur1_ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.water_tmp_srv.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);

        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.water_tmp_rtv.clone())]), None);
            ctx.VSSetShader(&self.water_blur_merge_vs, None);
            ctx.PSSetShader(&self.water_blur_merge_ps, None);
            ctx.PSSetConstantBuffers(2, Some(&[Some(self.cb_water_refl.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.targets.water_ray_srv.clone()),
                    Some(self.targets.water_blur_srv.clone()),
                ]),
            );
            ctx.PSSetSamplers(
                0,
                Some(&[Some(linear_clamp.clone()), Some(linear_clamp.clone())]),
            );
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(ctx);
        Ok(())
    }
}

fn create_ssr_targets(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    width: u32,
    height: u32,
) -> Result<SsrTargets> {
    let half_w = (width / 2).max(8);
    let half_h = (height / 2).max(8);
    let mips = ((half_w.min(half_h) as f32).log2().floor() as u32 + 1).clamp(1, 7);

    // 4-mip half-res R16G16_FLOAT Hi-Z texture for CreateHierarchicalZ.shcd
    let hiz_desc = D3D11_TEXTURE2D_DESC {
        Width: half_w,
        Height: half_h,
        MipLevels: 4,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut hiz_tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&hiz_desc, None, Some(&mut hiz_tex))?;
    }
    let hiz_tex = hiz_tex.unwrap();
    let mut hiz_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16G16_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    hiz_srv_desc.Anonymous.Texture2D.MipLevels = 4;
    let mut hiz_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&hiz_tex, Some(&hiz_srv_desc), Some(&mut hiz_srv))?;
    }
    let hiz_srv = hiz_srv.unwrap();
    let mut hiz_uavs_vec = Vec::with_capacity(4);
    for mip in 0..4u32 {
        let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16_FLOAT,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        uav_desc.Anonymous.Texture2D.MipSlice = mip;
        let mut uav = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateUnorderedAccessView(&hiz_tex, Some(&uav_desc), Some(&mut uav))?;
        }
        hiz_uavs_vec.push(uav.unwrap());
    }
    let hiz_uavs: [ID3D11UnorderedAccessView; 4] = hiz_uavs_vec.try_into().unwrap();

    // Half-res D24S8 depth/stencil buffer
    let d_desc = D3D11_TEXTURE2D_DESC {
        Width: half_w,
        Height: half_h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R24G8_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut d_tex: Option<ID3D11Texture2D> = None;
    let mut ssr_dsv = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&d_desc, None, Some(&mut d_tex))?;
        let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        device.CreateDepthStencilView(&d_tex.unwrap(), Some(&dsv_desc), Some(&mut ssr_dsv))?;
    }
    let ssr_dsv = ssr_dsv.unwrap();

    let (_, ssr_normal_rtv, ssr_normal_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R8G8B8A8_UNORM)?;
    let (_, ssr_mask_rtv, ssr_mask_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R8G8B8A8_UNORM)?;

    let (ssr_ray_rtvs, ssr_ray_srv) =
        create_mip_rt_chain(device, half_w, half_h, mips, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (ssr_tmp_rtvs, ssr_tmp_srv) =
        create_mip_rt_chain(device, half_w, half_h, mips, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    let (_, water_ray_rtv, water_ray_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, water_tmp_rtv, water_tmp_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let (_, water_blur_rtv, water_blur_srv) =
        create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

    // SAFETY: The render-target view belongs to the context device and the clear color supplies four floats.
    unsafe {
        ctx.ClearRenderTargetView(&water_tmp_rtv, &[0.0; 4]);
    }

    Ok(SsrTargets {
        half_w,
        half_h,
        mips,
        hiz_srv,
        hiz_uavs,
        ssr_dsv,
        ssr_normal_rtv,
        ssr_normal_srv,
        ssr_mask_rtv,
        ssr_mask_srv,
        ssr_ray_rtvs,
        ssr_ray_srv,
        ssr_tmp_rtvs,
        ssr_tmp_srv,
        water_ray_rtv,
        water_ray_srv,
        water_tmp_rtv,
        water_tmp_srv,
        water_blur_rtv,
        water_blur_srv,
    })
}

fn create_mip_rt_chain(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    mips: u32,
    fmt: DXGI_FORMAT,
) -> Result<(Vec<ID3D11RenderTargetView>, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: mips,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = mips;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }

    let mut rtvs = Vec::with_capacity(mips as usize);
    for m in 0..mips {
        let mut rtv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: fmt,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        rtv_desc.Anonymous.Texture2D.MipSlice = m;
        let mut rtv = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateRenderTargetView(&tex, Some(&rtv_desc), Some(&mut rtv))?;
        }
        rtvs.push(rtv.unwrap());
    }

    Ok((rtvs, srv.unwrap()))
}

fn create_stencil_write_ds(
    device: &ID3D11Device,
    depth_enable: bool,
    depth_func: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: depth_enable.into(),
        DepthWriteMask: if depth_enable {
            D3D11_DEPTH_WRITE_MASK_ALL
        } else {
            D3D11_DEPTH_WRITE_MASK_ZERO
        },
        DepthFunc: depth_func,
        StencilEnable: true.into(),
        StencilReadMask: 0xFF,
        StencilWriteMask: 0xFF,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (SSR write) returned null"))
}

fn create_stencil_equal_ds(
    device: &ID3D11Device,
    depth_enable: bool,
    depth_func: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: depth_enable.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: depth_func,
        StencilEnable: true.into(),
        StencilReadMask: 0xFF,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (SSR equal) returned null"))
}

fn load_cs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ComputeShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading CS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut cs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateComputeShader(&prog.bytecode, None, Some(&mut cs))
            .with_context(|| format!("CreateComputeShader failed for {path}"))?;
    }
    cs.ok_or_else(|| anyhow!("CreateComputeShader returned null for {path}"))
}

fn load_vs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<(ID3D11VertexShader, Vec<u8>)> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading VS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut vs = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateVertexShader(&prog.bytecode, None, Some(&mut vs))
            .with_context(|| format!("CreateVertexShader failed for {path}"))?;
    }
    Ok((
        vs.ok_or_else(|| anyhow!("CreateVertexShader returned null for {path}"))?,
        prog.bytecode,
    ))
}

fn load_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading PS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let mut ps = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreatePixelShader(&prog.bytecode, None, Some(&mut ps))
            .with_context(|| format!("CreatePixelShader failed for {path}"))?;
    }
    ps.ok_or_else(|| anyhow!("CreatePixelShader returned null for {path}"))
}
