mod passes;
mod targets;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_ONE, D3D11_BLEND_ZERO, D3D11_COLOR_WRITE_ENABLE_BLUE,
    D3D11_COLOR_WRITE_ENABLE_GREEN, D3D11_COLOR_WRITE_ENABLE_RED, D3D11_COMPARISON_ALWAYS,
    D3D11_COMPARISON_GREATER_EQUAL, D3D11_COMPARISON_NOT_EQUAL, D3D11_CULL_FRONT,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ALL,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID, D3D11_STENCIL_OP_KEEP, ID3D11BlendState,
    ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11GeometryShader, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::GameAssets;
use crate::assets::shpk::ShpkPackage;
use crate::renderer::d3d_helpers::{
    BlendSeparateSpec, RasterizerDescSpec, create_blend_separate, create_disabled_ds,
    create_dynamic_cb, create_gs_from_bc, create_ps_from_bc, create_rasterizer_state,
    create_vs_from_bc, load_shcd_ps, load_shcd_vs,
};

use self::targets::{CausticsTargets, create_ds, create_prism_stencil_state};

pub struct CausticsFrame<'a> {
    pub full_w: f32,
    pub full_h: f32,
    pub comp_layout: &'a ID3D11InputLayout,
    pub comp_vb: &'a ID3D11Buffer,
    pub cb_camera: &'a ID3D11Buffer,
    pub cb_water: &'a ID3D11Buffer,
    pub depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub view_pos_srv: &'a ID3D11ShaderResourceView,
    pub gbuf0_srv: &'a ID3D11ShaderResourceView,
    pub caustics_3d_srv: &'a ID3D11ShaderResourceView,
    pub hdr_rtv: &'a ID3D11RenderTargetView,
    pub point_clamp: &'a ID3D11SamplerState,
    pub linear_clamp: &'a ID3D11SamplerState,
    pub linear_wrap: &'a ID3D11SamplerState,
    pub rs_cull_back: &'a ID3D11RasterizerState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub bs_opaque: &'a ID3D11BlendState,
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

    /// Half-resolution work targets, created on the first frame that draws water caustics.
    targets: Option<CausticsTargets>,
}

impl WaterCausticsPipeline {
    pub fn new(device: &ID3D11Device, assets: &mut GameAssets) -> Result<Self> {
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
        let vs_prism = create_vs_from_bc(device, &prism_vs_bc, "watercaustics VS[0]")?;
        let gs_stencil = create_gs_from_bc(
            device,
            &pkg.geometry_shaders[0].bytecode,
            "watercaustics GS[0]",
        )?;
        let ps_stencil = create_ps_from_bc(
            device,
            &pkg.pixel_shaders[0].bytecode,
            "watercaustics PS[0]",
        )?;
        let gs_height = create_gs_from_bc(
            device,
            &pkg.geometry_shaders[1].bytecode,
            "watercaustics GS[1]",
        )?;
        let ps_height = create_ps_from_bc(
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

        let (ds_depth_write_always, ds_stencil_test) = create_depth_states(device)?;
        let ds_stencil_prism = create_prism_stencil_state(device)?;
        let ds_disabled = create_disabled_ds(device)?;
        // Retail prism geometry uses clockwise outward winding (FrontCounterClockwise = false).
        let rs_cw_cull_front = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_FRONT,
                front_ccw: false,
                scissor: false,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_bias: 0.0,
            },
        )?;
        let bs_add_rgb = create_blend_separate(
            device,
            BlendSeparateSpec {
                enable: true,
                src_blend: D3D11_BLEND_ONE,
                dest_blend: D3D11_BLEND_ONE,
                src_blend_alpha: D3D11_BLEND_ZERO,
                dest_blend_alpha: D3D11_BLEND_ONE,
                write_mask: (D3D11_COLOR_WRITE_ENABLE_RED.0
                    | D3D11_COLOR_WRITE_ENABLE_GREEN.0
                    | D3D11_COLOR_WRITE_ENABLE_BLUE.0) as u8,
            },
        )?;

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
            targets: None,
        })
    }

    pub fn prism_vs_bytecode(&self) -> &[u8] {
        &self.prism_vs_bc
    }

    /// Creates (or resizes) the half-resolution targets before a caustics frame.
    pub fn ensure_targets(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let hw = (width / 2).max(1);
        let hh = (height / 2).max(1);
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.half_w == hw && t.half_h == hh)
        {
            return Ok(());
        }
        self.targets = None;
        self.targets = Some(CausticsTargets::new(device, width, height)?);
        Ok(())
    }

    /// Drops stale targets; the next caustics frame recreates them at the new size.
    pub fn resize(&mut self, width: u32, height: u32) {
        let hw = (width / 2).max(1);
        let hh = (height / 2).max(1);
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.half_w != hw || t.half_h != hh)
        {
            self.targets = None;
        }
    }
}

fn create_depth_states(
    device: &ID3D11Device,
) -> Result<(ID3D11DepthStencilState, ID3D11DepthStencilState)> {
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
    Ok((ds_depth_write_always, ds_stencil_test))
}
