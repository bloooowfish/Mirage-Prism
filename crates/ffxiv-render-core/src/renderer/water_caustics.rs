use anyhow::{Context, Result, anyhow};
use bytemuck::cast_slice;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BLEND_DESC, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_ZERO, D3D11_CLEAR_DEPTH, D3D11_CLEAR_STENCIL, D3D11_COLOR_WRITE_ENABLE_BLUE,
    D3D11_COLOR_WRITE_ENABLE_GREEN, D3D11_COLOR_WRITE_ENABLE_RED, D3D11_COMPARISON_ALWAYS,
    D3D11_COMPARISON_GREATER_EQUAL, D3D11_COMPARISON_NOT_EQUAL, D3D11_CULL_FRONT,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC,
    D3D11_DEPTH_WRITE_MASK_ALL, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_DSV_DIMENSION_TEXTURE2D,
    D3D11_FILL_SOLID, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_STENCIL_OP_DECR, D3D11_STENCIL_OP_INCR,
    D3D11_STENCIL_OP_KEEP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11GeometryShader, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R24G8_TYPELESS,
    DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;
use crate::assets::shcd::ShcdProgram;
use crate::assets::shpk::ShpkPackage;
use crate::renderer::d3d_helpers::{
    create_disabled_ds, create_dynamic_cb, create_rasterizer_state, create_rt_target,
    unbind_ps_srvs, update_dynamic_buffer,
};

struct CausticsTargets {
    half_w: u32,
    half_h: u32,
    depth_dsv: ID3D11DepthStencilView,
    result_rtv: ID3D11RenderTargetView,
    result_srv: ID3D11ShaderResourceView,
    pos_rtv: ID3D11RenderTargetView,
    pos_srv: ID3D11ShaderResourceView,
    work_rtv: ID3D11RenderTargetView,
    work_srv: ID3D11ShaderResourceView,
    blur_rtv: ID3D11RenderTargetView,
    blur_srv: ID3D11ShaderResourceView,
}

impl CausticsTargets {
    fn new(device: &ID3D11Device, full_w: u32, full_h: u32) -> Result<Self> {
        let half_w = (full_w / 2).max(1);
        let half_h = (full_h / 2).max(1);

        let depth_desc = D3D11_TEXTURE2D_DESC {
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
        let mut depth_tex = None;
        let mut depth_dsv = None;
        // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
        unsafe {
            device.CreateTexture2D(&depth_desc, None, Some(&mut depth_tex))?;
            let dt = depth_tex.unwrap();
            let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            dsv_desc.Anonymous.Texture2D.MipSlice = 0;
            device.CreateDepthStencilView(&dt, Some(&dsv_desc), Some(&mut depth_dsv))?;
        }

        let (_, result_rtv, result_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, pos_rtv, pos_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, work_rtv, work_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
        let (_, blur_rtv, blur_srv) =
            create_rt_target(device, half_w, half_h, DXGI_FORMAT_R16G16B16A16_FLOAT)?;

        Ok(Self {
            half_w,
            half_h,
            depth_dsv: depth_dsv.unwrap(),
            result_rtv,
            result_srv,
            pos_rtv,
            pos_srv,
            work_rtv,
            work_srv,
            blur_rtv,
            blur_srv,
        })
    }
}

/// Retail `watercaustics.shpk` + `WaterCaustics*.shcd` half-resolution projected water caustics.
pub struct WaterCausticsPipeline {
    prism_vs_bc: Vec<u8>,
    vs_prism: ID3D11VertexShader,
    gs_stencil: ID3D11GeometryShader,
    ps_stencil: ID3D11PixelShader,
    gs_height: ID3D11GeometryShader,
    ps_height: ID3D11PixelShader,

    ps_depth_down: ID3D11PixelShader,
    vs_render: ID3D11VertexShader,
    ps_render: ID3D11PixelShader,
    ps_blur: ID3D11PixelShader,
    vs_add: ID3D11VertexShader,
    ps_add: ID3D11PixelShader,

    cb_inst: ID3D11Buffer,
    cb_mat: ID3D11Buffer,
    cb_refl_param: ID3D11Buffer,

    ds_depth_write_always: ID3D11DepthStencilState,
    ds_stencil_prism: ID3D11DepthStencilState,
    ds_stencil_test: ID3D11DepthStencilState,
    ds_disabled: ID3D11DepthStencilState,
    rs_cw_cull_front: ID3D11RasterizerState,
    bs_add_rgb: ID3D11BlendState,

    targets: CausticsTargets,
}

impl WaterCausticsPipeline {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let shpk_bytes = assets
            .read_bytes("shader/sm5/shpk/watercaustics.shpk")
            .context("Reading watercaustics.shpk")?;
        let pkg = ShpkPackage::parse("shader/sm5/shpk/watercaustics.shpk", &shpk_bytes)?;
        if pkg.vertex_shaders.is_empty()
            || pkg.pixel_shaders.len() < 2
            || pkg.geometry_shaders.len() < 2
        {
            anyhow::bail!(
                "Unexpected stage counts in watercaustics.shpk: vs={} ps={} gs={}",
                pkg.vertex_shaders.len(),
                pkg.pixel_shaders.len(),
                pkg.geometry_shaders.len()
            );
        }

        let prism_vs_bc = pkg.vertex_shaders[0].bytecode.clone();
        let vs_prism = create_vs(device, &prism_vs_bc, "watercaustics VS[0]")?;
        let gs_stencil = create_gs(
            device,
            &pkg.geometry_shaders[0].bytecode,
            "watercaustics GS[0]",
        )?;
        let ps_stencil = create_ps(
            device,
            &pkg.pixel_shaders[0].bytecode,
            "watercaustics PS[0]",
        )?;
        let gs_height = create_gs(
            device,
            &pkg.geometry_shaders[1].bytecode,
            "watercaustics GS[1]",
        )?;
        let ps_height = create_ps(
            device,
            &pkg.pixel_shaders[1].bytecode,
            "watercaustics PS[1]",
        )?;

        let ps_depth_down = load_shcd_ps(
            device,
            assets,
            "shader/sm5/shcd/WaterCausticsDepthDownsampPS.shcd",
        )?;
        let vs_render = load_shcd_vs(device, assets, "shader/sm5/shcd/WaterCausticsRenderVS.shcd")?;
        let ps_render = load_shcd_ps(device, assets, "shader/sm5/shcd/WaterCausticsRenderPS.shcd")?;
        let ps_blur = load_shcd_ps(device, assets, "shader/sm5/shcd/WaterCausticsBlurPS.shcd")?;
        let vs_add = load_shcd_vs(device, assets, "shader/sm5/shcd/WaterCausticsAddVS.shcd")?;
        let ps_add = load_shcd_ps(device, assets, "shader/sm5/shcd/WaterCausticsAddPS.shcd")?;

        let cb_inst = create_dynamic_cb(device, 64)?;
        let cb_mat = create_dynamic_cb(device, 32)?;
        let cb_refl_param = create_dynamic_cb(device, 16)?;

        let keep_op = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_KEEP,
            StencilFunc: D3D11_COMPARISON_ALWAYS,
        };
        let ds_depth_write_always = create_ds(
            device,
            D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D11_COMPARISON_ALWAYS,
                StencilEnable: false.into(),
                StencilReadMask: 0,
                StencilWriteMask: 0,
                FrontFace: keep_op,
                BackFace: keep_op,
            },
        )?;
        let ds_stencil_prism = create_prism_stencil_state(device)?;
        let test_op = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_KEEP,
            StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
        };
        let ds_stencil_test = create_ds(
            device,
            D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: false.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
                StencilEnable: true.into(),
                StencilReadMask: 0xFF,
                StencilWriteMask: 0x00,
                FrontFace: test_op,
                BackFace: test_op,
            },
        )?;
        let ds_disabled = create_disabled_ds(device)?;
        // Retail prism geometry uses clockwise outward winding (FrontCounterClockwise = false).
        let rs_cw_cull_front = create_rasterizer_state(
            device,
            D3D11_FILL_SOLID,
            D3D11_CULL_FRONT,
            false,
            false,
            0,
            0.0,
            0.0,
        )?;

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ONE,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: (D3D11_COLOR_WRITE_ENABLE_RED.0
                | D3D11_COLOR_WRITE_ENABLE_GREEN.0
                | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8,
        };
        let mut bs_add_rgb = None;
        // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
        unsafe {
            device.CreateBlendState(&blend_desc, Some(&mut bs_add_rgb))?;
        }
        let bs_add_rgb = bs_add_rgb.ok_or_else(|| anyhow!("CreateBlendState (caustics) null"))?;

        let targets = CausticsTargets::new(device, width, height)?;

        Ok(Self {
            prism_vs_bc,
            vs_prism,
            gs_stencil,
            ps_stencil,
            gs_height,
            ps_height,
            ps_depth_down,
            vs_render,
            ps_render,
            ps_blur,
            vs_add,
            ps_add,
            cb_inst,
            cb_mat,
            cb_refl_param,
            ds_depth_write_always,
            ds_stencil_prism,
            ds_stencil_test,
            ds_disabled,
            rs_cw_cull_front,
            bs_add_rgb,
            targets,
        })
    }

    pub fn prism_vs_bytecode(&self) -> &[u8] {
        &self.prism_vs_bc
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let hw = (width / 2).max(1);
        let hh = (height / 2).max(1);
        if self.targets.half_w == hw && self.targets.half_h == hh {
            return Ok(());
        }
        self.targets = CausticsTargets::new(device, width, height)?;
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: group the caustic prism and composite pass inputs"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "remediation: extract the caustic volume draw, blur and final composite"
    )]
    #[expect(
        clippy::undocumented_unsafe_blocks,
        reason = "remediation: document the individual D3D11 bindings when splitting render into draw stages"
    )]
    pub fn render<F>(
        &self,
        ctx: &ID3D11DeviceContext,
        full_w: f32,
        full_h: f32,
        comp_layout: &ID3D11InputLayout,
        comp_vb: &ID3D11Buffer,
        cb_camera: &ID3D11Buffer,
        cb_water: &ID3D11Buffer,
        depth_copy_srv: &ID3D11ShaderResourceView,
        view_pos_srv: &ID3D11ShaderResourceView,
        gbuf0_srv: &ID3D11ShaderResourceView,
        caustics_3d_srv: &ID3D11ShaderResourceView,
        hdr_rtv: &ID3D11RenderTargetView,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        linear_wrap: &ID3D11SamplerState,
        rs_cull_back: &ID3D11RasterizerState,
        rs_cull_none: &ID3D11RasterizerState,
        bs_opaque: &ID3D11BlendState,
        mut draw_prism_geometry: F,
    ) -> Result<usize>
    where
        F: FnMut(&ID3D11DeviceContext, &ID3D11Buffer, Option<&ID3D11Buffer>) -> Result<usize>,
    {
        let hw = self.targets.half_w as f32;
        let hh = self.targets.half_h as f32;
        let inv_hw = 1.0 / hw;
        let inv_hh = 1.0 / hh;
        let refl_param = [inv_hw, inv_hh, 0.5 * inv_hw, 0.5 * inv_hh];
        update_dynamic_buffer(ctx, &self.cb_refl_param, cast_slice(&refl_param))?;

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
        let mut total_draws = 0usize;
        let comp_stride = 16u32;
        let comp_off = 0u32;

        // Pass 0: Downsample full-res reverse-Z depth to half-res DSV
        unbind_ps_srvs(ctx);
        unsafe {
            ctx.ClearDepthStencilView(
                &self.targets.depth_dsv,
                D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
                0.0,
                0,
            );
            ctx.ClearRenderTargetView(&self.targets.result_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.pos_rtv, &[0.0; 4]);
            ctx.ClearRenderTargetView(&self.targets.work_rtv, &[0.0; 4]);

            ctx.RSSetViewports(Some(&[half_vp]));
            ctx.RSSetState(rs_cull_back);
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_depth_write_always, 0);
            ctx.OMSetRenderTargets(None, Some(&self.targets.depth_dsv));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(comp_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(comp_vb.clone())),
                Some(&comp_stride),
                Some(&comp_off),
            );
            ctx.VSSetShader(&self.vs_render, None);
            ctx.GSSetShader(None, None);
            ctx.PSSetShader(&self.ps_depth_down, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(cb_water.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(depth_copy_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(point_clamp.clone())]));
            ctx.Draw(3, 0);
        }
        total_draws += 1;

        // Pass 1a: Extruded water prism stencil marking (Carmack's reverse depth-fail)
        unbind_ps_srvs(ctx);
        unsafe {
            ctx.RSSetState(rs_cull_none);
            ctx.OMSetDepthStencilState(&self.ds_stencil_prism, 0);
            ctx.OMSetRenderTargets(None, Some(&self.targets.depth_dsv));
            ctx.VSSetShader(&self.vs_prism, None);
            ctx.GSSetShader(&self.gs_stencil, None);
            ctx.PSSetShader(&self.ps_stencil, None);
            ctx.GSSetConstantBuffers(
                0,
                Some(&[Some(cb_camera.clone()), Some(self.cb_inst.clone())]),
            );
        }
        total_draws += draw_prism_geometry(ctx, &self.cb_inst, None)?;

        // Pass 1b: Extruded water prism height & refractive tint into half-res MRT
        unsafe {
            let rtvs = [
                Some(self.targets.result_rtv.clone()),
                Some(self.targets.pos_rtv.clone()),
            ];
            ctx.RSSetState(&self.rs_cw_cull_front);
            ctx.OMSetDepthStencilState(&self.ds_stencil_test, 0);
            ctx.OMSetRenderTargets(Some(&rtvs), Some(&self.targets.depth_dsv));
            ctx.VSSetShader(&self.vs_prism, None);
            ctx.GSSetShader(&self.gs_height, None);
            ctx.PSSetShader(&self.ps_height, None);
            ctx.GSSetConstantBuffers(
                0,
                Some(&[Some(cb_camera.clone()), Some(self.cb_inst.clone())]),
            );
            ctx.PSSetConstantBuffers(
                0,
                Some(&[Some(cb_water.clone()), Some(self.cb_mat.clone())]),
            );
        }
        let pass1b_res = draw_prism_geometry(ctx, &self.cb_inst, Some(&self.cb_mat));
        unsafe {
            ctx.GSSetShader(None, None);
        }
        total_draws += pass1b_res?;

        // Pass 2: Project 3D caustics texture within stenciled prism pixels
        unsafe {
            ctx.RSSetState(rs_cull_back);
            ctx.OMSetDepthStencilState(&self.ds_stencil_test, 0);
            ctx.OMSetRenderTargets(
                Some(&[Some(self.targets.work_rtv.clone())]),
                Some(&self.targets.depth_dsv),
            );
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(comp_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(comp_vb.clone())),
                Some(&comp_stride),
                Some(&comp_off),
            );
            ctx.VSSetShader(&self.vs_render, None);
            ctx.PSSetShader(&self.ps_render, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(cb_camera.clone()), Some(cb_water.clone())]));
            let srvs = [
                Some(caustics_3d_srv.clone()),
                Some(view_pos_srv.clone()),
                Some(gbuf0_srv.clone()),
                Some(self.targets.result_srv.clone()),
                Some(self.targets.pos_srv.clone()),
            ];
            let samps = [
                Some(linear_wrap.clone()),
                Some(point_clamp.clone()),
                Some(point_clamp.clone()),
                Some(point_clamp.clone()),
                Some(point_clamp.clone()),
            ];
            ctx.PSSetShaderResources(0, Some(&srvs));
            ctx.PSSetSamplers(0, Some(&samps));
            ctx.Draw(3, 0);
        }
        total_draws += 1;

        // Pass 3: 5-tap half-res caustics blur
        unbind_ps_srvs(ctx);
        unsafe {
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(self.targets.blur_rtv.clone())]), None);
            ctx.VSSetShader(&self.vs_render, None);
            ctx.PSSetShader(&self.ps_blur, None);
            ctx.PSSetConstantBuffers(
                1,
                Some(&[Some(cb_water.clone()), Some(self.cb_refl_param.clone())]),
            );
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.work_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);
        }
        total_draws += 1;

        // Pass 4: Upsample & RGB-additive blend onto full-res hdr_rtv (preserving hdr_rtv.a bloom mask)
        unbind_ps_srvs(ctx);
        unsafe {
            ctx.RSSetViewports(Some(&[full_vp]));
            ctx.OMSetBlendState(&self.bs_add_rgb, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            ctx.OMSetRenderTargets(Some(&[Some(hdr_rtv.clone())]), None);
            ctx.VSSetShader(&self.vs_add, None);
            ctx.PSSetShader(&self.ps_add, None);
            ctx.VSSetConstantBuffers(1, Some(&[Some(self.cb_refl_param.clone())]));
            ctx.PSSetConstantBuffers(1, Some(&[Some(cb_water.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(self.targets.blur_srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
            ctx.Draw(3, 0);

            unbind_ps_srvs(ctx);
            ctx.OMSetBlendState(bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            ctx.OMSetRenderTargets(None, None);
        }
        total_draws += 1;
        Ok(total_draws)
    }
}

fn create_vs(device: &ID3D11Device, bc: &[u8], label: &str) -> Result<ID3D11VertexShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateVertexShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreateVertexShader {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreateVertexShader null: {label}"))
}

fn create_gs(device: &ID3D11Device, bc: &[u8], label: &str) -> Result<ID3D11GeometryShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreateGeometryShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreateGeometryShader {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreateGeometryShader null: {label}"))
}

fn create_ps(device: &ID3D11Device, bc: &[u8], label: &str) -> Result<ID3D11PixelShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
    unsafe {
        device
            .CreatePixelShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreatePixelShader {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreatePixelShader null: {label}"))
}

fn create_prism_stencil_state(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    create_ds(
        device,
        D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
            StencilEnable: true.into(),
            StencilReadMask: 0xFF,
            StencilWriteMask: 0xFF,
            FrontFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_DECR,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
            BackFace: D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_INCR,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            },
        },
    )
}

fn create_ds(
    device: &ID3D11Device,
    desc: D3D11_DEPTH_STENCIL_DESC,
) -> Result<ID3D11DepthStencilState> {
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (caustics) null"))
}

fn load_shcd_vs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11VertexShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading VS ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_vs(device, &prog.bytecode, path)
}

fn load_shcd_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading PS ShCd {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_ps(device, &prog.bytecode, path)
}
