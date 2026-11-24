use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_LESS, D3D11_CULL_BACK, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ZERO,
    D3D11_FILL_SOLID, D3D11_STENCIL_OP_KEEP, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R16_UINT};

use crate::renderer::d3d_helpers::{
    create_dynamic_cb, create_rasterizer_state, create_rt_target, update_dynamic_buffer,
};
use crate::renderer::editor_overlay::primitives::PrimitiveBatcher;
use crate::renderer::shaders::{ShaderCache, compile_hlsl};

const HOVER_BRACKET_COLOR: [u8; 4] = [175, 232, 255, 225];
const MASK_VALUE_OCCLUDED: [f32; 4] = [0.4, 0.0, 0.0, 1.0];
const MASK_VALUE_VISIBLE: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CompositeCbData {
    tex_size: [f32; 4],
}

pub(crate) struct OutlineBatchDraw<'a> {
    pub(crate) vb: &'a ID3D11Buffer,
    pub(crate) ib: &'a ID3D11Buffer,
    pub(crate) shadow_layout: &'a ID3D11InputLayout,
    pub(crate) vb_strides: [u32; 3],
    pub(crate) vb_offsets: [u32; 3],
    pub(crate) mesh_start_index: u32,
    pub(crate) mesh_index_count: u32,
    pub(crate) two_sided: bool,
    pub(crate) worlds: &'a [Mat4],
}

pub(crate) struct OutlineDrawCtx<'a> {
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) shaders: &'a ShaderCache,
    pub(crate) present_rtv: &'a ID3D11RenderTargetView,
    pub(crate) depth_dsv: &'a ID3D11DepthStencilView,
    pub(crate) ds_depth_read_only: &'a ID3D11DepthStencilState,
    pub(crate) ds_disabled: &'a ID3D11DepthStencilState,
    pub(crate) bs_opaque: &'a ID3D11BlendState,
    pub(crate) bs_alpha: &'a ID3D11BlendState,
    pub(crate) rs_cull_back: &'a ID3D11RasterizerState,
    pub(crate) rs_cull_none: &'a ID3D11RasterizerState,
    pub(crate) cb_shadow_proj: &'a ID3D11Buffer,
    pub(crate) cb_instancing: &'a ID3D11Buffer,
    pub(crate) instance_scratch: &'a mut [f32],
    pub(crate) view: Mat4,
    pub(crate) proj_jittered: Mat4,
    pub(crate) viewport: D3D11_VIEWPORT,
}

pub(crate) struct OutlinePass {
    width: u32,
    height: u32,
    mask_rtv: ID3D11RenderTargetView,
    mask_srv: ID3D11ShaderResourceView,
    silhouette_ps: ID3D11PixelShader,
    composite_vs: ID3D11VertexShader,
    composite_ps: ID3D11PixelShader,
    cb_mask: ID3D11Buffer,
    cb_composite: ID3D11Buffer,
    ds_depth_less_ro: ID3D11DepthStencilState,
    rs_bias_back: ID3D11RasterizerState,
    rs_bias_none: ID3D11RasterizerState,
}

fn create_depth_less_ro_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_LESS,
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: The initialized depth-stencil descriptor and output slot remain live for the call.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (outline less) returned null"))
}

pub(crate) fn emit_hover_brackets(batcher: &mut PrimitiveBatcher, bmin: Vec3, bmax: Vec3) {
    batcher.push_wire_aabb_brackets(bmin, bmax, HOVER_BRACKET_COLOR);
}

impl OutlinePass {
    pub(crate) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let (_, mask_rtv, mask_srv) =
            create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;

        let sil_ps_bc = compile_hlsl(SILHOUETTE_PS_HLSL, "PSMain", "ps_5_0")?;
        let comp_vs_bc = compile_hlsl(OUTLINE_COMPOSITE_HLSL, "VSMain", "vs_5_0")?;
        let comp_ps_bc = compile_hlsl(OUTLINE_COMPOSITE_HLSL, "PSMain", "ps_5_0")?;

        let mut silhouette_ps = None;
        let mut composite_vs = None;
        let mut composite_ps = None;
        // SAFETY: Compiled DXBC bytecodes and output COM slots remain live during shader creation.
        unsafe {
            device.CreatePixelShader(&sil_ps_bc, None, Some(&mut silhouette_ps))?;
            device.CreateVertexShader(&comp_vs_bc, None, Some(&mut composite_vs))?;
            device.CreatePixelShader(&comp_ps_bc, None, Some(&mut composite_ps))?;
        }

        let cb_mask = create_dynamic_cb(device, 16)?;
        let cb_composite =
            create_dynamic_cb(device, std::mem::size_of::<CompositeCbData>() as u32)?;
        let ds_depth_less_ro = create_depth_less_ro_ds(device)?;
        // Small positive bias in Reverse-Z nudges visible silhouette triangles slightly closer to near
        // so Pass A (GREATER_EQUAL) avoids 1-ULP Z-fighting with the main GBuffer depth pass.
        let rs_bias_back = create_rasterizer_state(
            device,
            D3D11_FILL_SOLID,
            D3D11_CULL_BACK,
            true,
            false,
            4,
            0.0005,
            0.25,
        )?;
        let rs_bias_none = create_rasterizer_state(
            device,
            D3D11_FILL_SOLID,
            D3D11_CULL_NONE,
            true,
            false,
            4,
            0.0005,
            0.25,
        )?;

        Ok(Self {
            width,
            height,
            mask_rtv,
            mask_srv,
            silhouette_ps: silhouette_ps
                .ok_or_else(|| anyhow!("CreatePixelShader (outline silhouette) returned null"))?,
            composite_vs: composite_vs
                .ok_or_else(|| anyhow!("CreateVertexShader (outline composite) returned null"))?,
            composite_ps: composite_ps
                .ok_or_else(|| anyhow!("CreatePixelShader (outline composite) returned null"))?,
            cb_mask,
            cb_composite,
            ds_depth_less_ro,
            rs_bias_back,
            rs_bias_none,
        })
    }

    pub(crate) fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        let (_, mask_rtv, mask_srv) =
            create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        self.width = width;
        self.height = height;
        self.mask_rtv = mask_rtv;
        self.mask_srv = mask_srv;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn render_draws(
        &self,
        draw_ctx: &mut OutlineDrawCtx<'_>,
        draws: &[OutlineBatchDraw<'_>],
    ) -> Result<()> {
        if draws.is_empty() {
            return Ok(());
        }

        let proj_t = draw_ctx.proj_jittered.transpose();
        update_dynamic_buffer(
            draw_ctx.ctx,
            draw_ctx.cb_shadow_proj,
            cast_slice(&proj_t.to_cols_array()),
        )?;

        let zero = [0.0f32; 4];
        // SAFETY: mask_rtv and depth_dsv share this device; binding silhouette shaders and CBs matches shadow_layout.
        unsafe {
            draw_ctx.ctx.ClearRenderTargetView(&self.mask_rtv, &zero);
            draw_ctx.ctx.OMSetRenderTargets(
                Some(&[Some(self.mask_rtv.clone())]),
                Some(draw_ctx.depth_dsv),
            );
            draw_ctx.ctx.RSSetViewports(Some(&[draw_ctx.viewport]));
            draw_ctx
                .ctx
                .OMSetBlendState(draw_ctx.bs_opaque, None, 0xFFFF_FFFF);
            draw_ctx
                .ctx
                .VSSetShader(&draw_ctx.shaders.shadow_depth_vs, None);
            draw_ctx.ctx.PSSetShader(&self.silhouette_ps, None);
            draw_ctx.ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(draw_ctx.cb_shadow_proj.clone()),
                    Some(draw_ctx.cb_instancing.clone()),
                ]),
            );
            draw_ctx
                .ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.cb_mask.clone())]));
            draw_ctx
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }

        // Pass B (occluded behind scene geometry -> 0.4) runs first so Pass A overwrites visible pixels with 1.0.
        self.submit_silhouette_pass(
            draw_ctx,
            draws,
            MASK_VALUE_OCCLUDED,
            &self.ds_depth_less_ro,
            (draw_ctx.rs_cull_back, draw_ctx.rs_cull_none),
        )?;
        // Pass A (visible foreground -> 1.0) uses slight Reverse-Z bias to prevent self-Z-fighting.
        self.submit_silhouette_pass(
            draw_ctx,
            draws,
            MASK_VALUE_VISIBLE,
            draw_ctx.ds_depth_read_only,
            (&self.rs_bias_back, &self.rs_bias_none),
        )?;

        self.composite_outline(draw_ctx)
    }

    fn submit_silhouette_pass(
        &self,
        draw_ctx: &mut OutlineDrawCtx<'_>,
        draws: &[OutlineBatchDraw<'_>],
        mask_value: [f32; 4],
        depth_state: &ID3D11DepthStencilState,
        rasters: (&ID3D11RasterizerState, &ID3D11RasterizerState),
    ) -> Result<()> {
        update_dynamic_buffer(draw_ctx.ctx, &self.cb_mask, cast_slice(&mask_value))?;
        // SAFETY: Depth-stencil state belongs to this device and stays alive throughout the pass.
        unsafe {
            draw_ctx.ctx.OMSetDepthStencilState(depth_state, 0);
        }

        for draw in draws {
            if draw.mesh_index_count == 0 || draw.worlds.is_empty() {
                continue;
            }
            let rs = if draw.two_sided { rasters.1 } else { rasters.0 };
            let vbs = [
                Some(draw.vb.clone()),
                Some(draw.vb.clone()),
                Some(draw.vb.clone()),
            ];
            // SAFETY: Buffers, strides, offsets, and shadow_layout come from a validated batch/model.
            unsafe {
                draw_ctx.ctx.RSSetState(rs);
                draw_ctx.ctx.IASetInputLayout(draw.shadow_layout);
                draw_ctx.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(draw.vb_strides.as_ptr()),
                    Some(draw.vb_offsets.as_ptr()),
                );
                draw_ctx
                    .ctx
                    .IASetIndexBuffer(draw.ib, DXGI_FORMAT_R16_UINT, 0);
            }

            for chunk in draw.worlds.chunks(33) {
                for (slot, &world) in chunk.iter().enumerate() {
                    let mv_t = (draw_ctx.view * world).transpose();
                    let off = slot * 24;
                    draw_ctx.instance_scratch[off..off + 4]
                        .copy_from_slice(&mv_t.x_axis.to_array());
                    draw_ctx.instance_scratch[off + 4..off + 8]
                        .copy_from_slice(&mv_t.y_axis.to_array());
                    draw_ctx.instance_scratch[off + 8..off + 12]
                        .copy_from_slice(&mv_t.z_axis.to_array());
                }
                let used_floats = chunk.len() * 24 - 12;
                update_dynamic_buffer(
                    draw_ctx.ctx,
                    draw_ctx.cb_instancing,
                    cast_slice(&draw_ctx.instance_scratch[..used_floats]),
                )?;
                // SAFETY: Index range and instance count match the bound mesh buffers and uploaded CB slice.
                unsafe {
                    draw_ctx.ctx.DrawIndexedInstanced(
                        draw.mesh_index_count,
                        chunk.len() as u32,
                        draw.mesh_start_index,
                        0,
                        0,
                    );
                }
            }
        }
        Ok(())
    }

    fn composite_outline(&self, draw_ctx: &OutlineDrawCtx<'_>) -> Result<()> {
        let comp_cb = CompositeCbData {
            tex_size: [
                self.width as f32,
                self.height as f32,
                1.0 / self.width as f32,
                1.0 / self.height as f32,
            ],
        };
        update_dynamic_buffer(
            draw_ctx.ctx,
            &self.cb_composite,
            cast_slice(std::slice::from_ref(&comp_cb)),
        )?;

        // SAFETY: Switching OM target to present_rtv releases mask_rtv before binding mask_srv,
        // and mask_srv is unbound immediately after the fullscreen triangle draw.
        unsafe {
            draw_ctx
                .ctx
                .OMSetRenderTargets(Some(&[Some(draw_ctx.present_rtv.clone())]), None);
            draw_ctx.ctx.OMSetDepthStencilState(draw_ctx.ds_disabled, 0);
            draw_ctx
                .ctx
                .OMSetBlendState(draw_ctx.bs_alpha, None, 0xFFFF_FFFF);
            draw_ctx.ctx.RSSetState(draw_ctx.rs_cull_none);
            draw_ctx.ctx.IASetInputLayout(None);
            draw_ctx
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            draw_ctx.ctx.VSSetShader(&self.composite_vs, None);
            draw_ctx.ctx.PSSetShader(&self.composite_ps, None);
            draw_ctx
                .ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.cb_composite.clone())]));
            draw_ctx
                .ctx
                .PSSetShaderResources(0, Some(&[Some(self.mask_srv.clone())]));
            draw_ctx.ctx.Draw(3, 0);
            draw_ctx.ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}

const SILHOUETTE_PS_HLSL: &str = r#"
cbuffer SilhouetteParam : register(b0) {
    float4 g_MaskValue;
};

float4 PSMain() : SV_Target {
    return g_MaskValue;
}
"#;

const OUTLINE_COMPOSITE_HLSL: &str = r#"
cbuffer OutlineCompositeParam : register(b0) {
    float4 g_TexSize; // xy = width, height; zw = invWidth, invHeight
};

Texture2D<float> tMask : register(t0);

struct VSOut {
    float4 pos : SV_Position;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    return o;
}

float loadMask(int2 coord, int2 maxCoord) {
    int2 c = clamp(coord, int2(0, 0), maxCoord);
    return tMask.Load(int3(c, 0));
}

float4 PSMain(VSOut input) : SV_Target {
    int2 px = int2(input.pos.xy);
    int2 maxCoord = int2(g_TexSize.xy) - int2(1, 1);
    float center = loadMask(px, maxCoord);
    // Preserve interior surface color untouched so dye editing stays exact.
    if (center > 0.2) {
        discard;
    }

    float m1 = 0.0;
    [unroll]
    for (int dy = -1; dy <= 1; ++dy) {
        [unroll]
        for (int dx = -1; dx <= 1; ++dx) {
            if (dx != 0 || dy != 0) {
                m1 = max(m1, loadMask(px + int2(dx, dy), maxCoord));
            }
        }
    }

    static const int2 RING2[12] = {
        int2(-2,  0), int2( 2,  0), int2( 0, -2), int2( 0,  2),
        int2(-2, -1), int2(-2,  1), int2( 2, -1), int2( 2,  1),
        int2(-1, -2), int2( 1, -2), int2(-1,  2), int2( 1,  2),
    };
    float m2 = 0.0;
    [unroll]
    for (int k = 0; k < 12; ++k) {
        m2 = max(m2, loadMask(px + RING2[k], maxCoord));
    }

    float peak = max(m1, m2);
    if (peak <= 0.2) {
        discard;
    }

    if (peak > 0.7) {
        // Visible foreground selection: crisp 2px amber/gold border.
        float alpha = (m1 > 0.7) ? 0.96 : 0.62;
        return float4(1.0, 0.68, 0.14, alpha);
    }

    // Occluded selection behind walls/partitions: subtle dim cyan x-ray outline.
    float alpha = (m1 > 0.2) ? 0.56 : 0.30;
    return float4(0.24, 0.76, 0.92, alpha);
}
"#;
