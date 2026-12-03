use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CULL_BACK, D3D11_CULL_MODE,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_RASTERIZER_DESC, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16_UINT, DXGI_SAMPLE_DESC,
};
use windows::core::Interface;

use crate::editor_overlay::primitives::PrimitiveBatcher;
use crate::renderer::d3d_helpers::{
    RasterizerDescSpec, create_dynamic_cb, create_rasterizer_state, create_rt_target,
    update_dynamic_buffer,
};
use crate::renderer::shaders::{ShaderCache, compile_hlsl};

const HOVER_BRACKET_COLOR: [u8; 4] = [175, 232, 255, 225];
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
    pub(crate) rs_cull_none: &'a ID3D11RasterizerState,
    pub(crate) cb_shadow_proj: &'a ID3D11Buffer,
    pub(crate) cb_instancing: &'a ID3D11Buffer,
    pub(crate) instance_scratch: &'a mut [f32],
    pub(crate) view: Mat4,
    pub(crate) proj_unjittered: Mat4,
    pub(crate) proj_jittered: Mat4,
    pub(crate) viewport: D3D11_VIEWPORT,
    pub(crate) anim_motion_epoch: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct OutlineCacheKey {
    width: u32,
    height: u32,
    view_bits: [u32; 16],
    proj_unjit_bits: [u32; 16],
    proj_jit_bits: [u32; 16],
    anim_motion_epoch: u64,
    draw_sig: (u64, u64),
}

fn hash_outline_draws(draws: &[OutlineBatchDraw<'_>]) -> (u64, u64) {
    let mut h1 = 0xCBF2_9CE4_8422_2325u64 ^ (draws.len() as u64);
    let mut h2 = 0x9E37_79B9_7F4A_7C15u64 ^ (draws.len() as u64).rotate_left(17);
    let mut mix = |v: u64| {
        h1 ^= v;
        h1 = h1.wrapping_mul(0x1000_0000_01B3);
        h2 = h2.wrapping_add(v ^ 0xBF58_476D_1CE4_E5B9);
        h2 = h2.rotate_left(13).wrapping_mul(0x94D0_49BB_1331_11EB);
    };
    for d in draws {
        mix(d.vb.as_raw() as usize as u64);
        mix(d.ib.as_raw() as usize as u64);
        mix((u64::from(d.mesh_start_index) << 32) | u64::from(d.mesh_index_count));
        mix(u64::from(d.two_sided));
        mix(d.worlds.len() as u64);
        for w in d.worlds {
            let cols = w.to_cols_array();
            for pair in cols.chunks_exact(2) {
                mix((u64::from(pair[0].to_bits()) << 32) | u64::from(pair[1].to_bits()));
            }
        }
    }
    (h1, h2)
}

struct CoverageTargets {
    msaa_count: u32,
    resolve_pair: Option<(ID3D11Texture2D, ID3D11Texture2D)>,
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
}

pub(crate) struct OutlinePass {
    width: u32,
    height: u32,
    coverage: CoverageTargets,
    vis_rtv: ID3D11RenderTargetView,
    vis_srv: ID3D11ShaderResourceView,
    edge_rtv: ID3D11RenderTargetView,
    edge_srv: ID3D11ShaderResourceView,
    silhouette_ps: ID3D11PixelShader,
    composite_vs: ID3D11VertexShader,
    composite_ps: ID3D11PixelShader,
    blit_ps: ID3D11PixelShader,
    cb_mask: ID3D11Buffer,
    cb_composite: ID3D11Buffer,
    rs_msaa_back: ID3D11RasterizerState,
    rs_msaa_none: ID3D11RasterizerState,
    rs_bias_back: ID3D11RasterizerState,
    rs_bias_none: ID3D11RasterizerState,
    cached_key: Option<OutlineCacheKey>,
}

fn query_msaa_sample_count(device: &ID3D11Device) -> u32 {
    // SAFETY: Querying supported MSAA quality levels for a standard DXGI format has no pointer preconditions.
    let levels = unsafe { device.CheckMultisampleQualityLevels(DXGI_FORMAT_R8_UNORM, 4) };
    if levels.unwrap_or(0) > 0 { 4 } else { 1 }
}

fn create_coverage_targets(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    msaa_count: u32,
) -> Result<CoverageTargets> {
    if msaa_count <= 1 {
        let (_, rtv, srv) = create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        return Ok(CoverageTargets {
            msaa_count: 1,
            resolve_pair: None,
            rtv,
            srv,
        });
    }

    let msaa_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: msaa_count,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let resolved_desc = D3D11_TEXTURE2D_DESC {
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..msaa_desc
    };

    let mut msaa_tex = None;
    let mut resolved_tex = None;
    let mut rtv = None;
    let mut srv = None;
    // SAFETY: Local texture descriptors and COM output slots remain live throughout device creation.
    unsafe {
        device.CreateTexture2D(&msaa_desc, None, Some(&mut msaa_tex))?;
        device.CreateTexture2D(&resolved_desc, None, Some(&mut resolved_tex))?;
        let msaa = msaa_tex
            .ok_or_else(|| anyhow!("CreateTexture2D (outline MSAA coverage) returned null"))?;
        let resolved = resolved_tex
            .ok_or_else(|| anyhow!("CreateTexture2D (outline resolved coverage) returned null"))?;
        device.CreateRenderTargetView(&msaa, None, Some(&mut rtv))?;
        device.CreateShaderResourceView(&resolved, None, Some(&mut srv))?;
        Ok(CoverageTargets {
            msaa_count,
            resolve_pair: Some((msaa, resolved)),
            rtv: rtv
                .ok_or_else(|| anyhow!("CreateRenderTargetView (outline MSAA) returned null"))?,
            srv: srv.ok_or_else(|| {
                anyhow!("CreateShaderResourceView (outline resolved) returned null")
            })?,
        })
    }
}

fn create_msaa_rasterizer_state(
    device: &ID3D11Device,
    cull: D3D11_CULL_MODE,
) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: cull,
        FrontCounterClockwise: true.into(),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: true.into(),
        ScissorEnable: false.into(),
        MultisampleEnable: true.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut rs = None;
    // SAFETY: The initialized rasterizer descriptor and output COM slot remain live for the call.
    unsafe {
        device.CreateRasterizerState(&desc, Some(&mut rs))?;
    }
    rs.ok_or_else(|| anyhow!("CreateRasterizerState (outline MSAA) returned null"))
}

pub(crate) fn emit_colored_brackets(
    batcher: &mut PrimitiveBatcher,
    world: Mat4,
    lmin: Vec3,
    lmax: Vec3,
    color: [u8; 4],
) {
    batcher.push_wire_obb_brackets(world, lmin, lmax, color);
}

pub(crate) fn emit_hover_brackets(
    batcher: &mut PrimitiveBatcher,
    world: Mat4,
    lmin: Vec3,
    lmax: Vec3,
) {
    emit_colored_brackets(batcher, world, lmin, lmax, HOVER_BRACKET_COLOR);
}

impl OutlinePass {
    pub(crate) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let msaa_count = query_msaa_sample_count(device);
        let coverage = create_coverage_targets(device, width, height, msaa_count)?;
        let (_, vis_rtv, vis_srv) = create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        let (_, edge_rtv, edge_srv) =
            create_rt_target(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;

        let sil_ps_bc = compile_hlsl(SILHOUETTE_PS_HLSL, "PSMain", "ps_5_0")?;
        let comp_vs_bc = compile_hlsl(OUTLINE_COMPOSITE_HLSL, "VSMain", "vs_5_0")?;
        let comp_ps_bc = compile_hlsl(OUTLINE_COMPOSITE_HLSL, "PSMain", "ps_5_0")?;
        let blit_ps_bc = compile_hlsl(OUTLINE_BLIT_HLSL, "PSMain", "ps_5_0")?;

        let mut silhouette_ps = None;
        let mut composite_vs = None;
        let mut composite_ps = None;
        let mut blit_ps = None;
        // SAFETY: Compiled DXBC bytecodes and output COM slots remain live during shader creation.
        unsafe {
            device.CreatePixelShader(&sil_ps_bc, None, Some(&mut silhouette_ps))?;
            device.CreateVertexShader(&comp_vs_bc, None, Some(&mut composite_vs))?;
            device.CreatePixelShader(&comp_ps_bc, None, Some(&mut composite_ps))?;
            device.CreatePixelShader(&blit_ps_bc, None, Some(&mut blit_ps))?;
        }

        let cb_mask = create_dynamic_cb(device, 16)?;
        let cb_composite =
            create_dynamic_cb(device, std::mem::size_of::<CompositeCbData>() as u32)?;
        let rs_msaa_back = create_msaa_rasterizer_state(device, D3D11_CULL_BACK)?;
        let rs_msaa_none = create_msaa_rasterizer_state(device, D3D11_CULL_NONE)?;
        let rs_bias_back = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_BACK,
                front_ccw: true,
                scissor: false,
                depth_bias: 24,
                depth_bias_clamp: 0.002,
                slope_bias: 1.0,
            },
        )?;
        let rs_bias_none = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_NONE,
                front_ccw: true,
                scissor: false,
                depth_bias: 24,
                depth_bias_clamp: 0.002,
                slope_bias: 1.0,
            },
        )?;

        Ok(Self {
            width,
            height,
            coverage,
            vis_rtv,
            vis_srv,
            edge_rtv,
            edge_srv,
            silhouette_ps: silhouette_ps
                .ok_or_else(|| anyhow!("CreatePixelShader (outline silhouette) returned null"))?,
            composite_vs: composite_vs
                .ok_or_else(|| anyhow!("CreateVertexShader (outline composite) returned null"))?,
            composite_ps: composite_ps
                .ok_or_else(|| anyhow!("CreatePixelShader (outline composite) returned null"))?,
            blit_ps: blit_ps
                .ok_or_else(|| anyhow!("CreatePixelShader (outline blit) returned null"))?,
            cb_mask,
            cb_composite,
            rs_msaa_back,
            rs_msaa_none,
            rs_bias_back,
            rs_bias_none,
            cached_key: None,
        })
    }

    pub(crate) fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        let coverage = create_coverage_targets(device, width, height, self.coverage.msaa_count)?;
        let (_, vis_rtv, vis_srv) = create_rt_target(device, width, height, DXGI_FORMAT_R8_UNORM)?;
        let (_, edge_rtv, edge_srv) =
            create_rt_target(device, width, height, DXGI_FORMAT_R8G8B8A8_UNORM)?;
        self.width = width;
        self.height = height;
        self.coverage = coverage;
        self.vis_rtv = vis_rtv;
        self.vis_srv = vis_srv;
        self.edge_rtv = edge_rtv;
        self.edge_srv = edge_srv;
        self.cached_key = None;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[cfg(test)]
    pub(crate) fn msaa_sample_count(&self) -> u32 {
        self.coverage.msaa_count
    }

    pub(crate) fn render_draws(
        &mut self,
        draw_ctx: &mut OutlineDrawCtx<'_>,
        draws: &[OutlineBatchDraw<'_>],
    ) -> Result<()> {
        if draws.is_empty() {
            self.cached_key = None;
            return Ok(());
        }
        let key = OutlineCacheKey {
            width: self.width,
            height: self.height,
            view_bits: draw_ctx.view.to_cols_array().map(f32::to_bits),
            proj_unjit_bits: draw_ctx.proj_unjittered.to_cols_array().map(f32::to_bits),
            proj_jit_bits: draw_ctx.proj_jittered.to_cols_array().map(f32::to_bits),
            anim_motion_epoch: draw_ctx.anim_motion_epoch,
            draw_sig: hash_outline_draws(draws),
        };
        if self.cached_key.as_ref() != Some(&key) {
            self.rebuild_cached_edge(draw_ctx, draws)?;
            self.cached_key = Some(key);
        }
        self.blit_edge_to_present(draw_ctx);
        Ok(())
    }

    fn rebuild_cached_edge(
        &self,
        draw_ctx: &mut OutlineDrawCtx<'_>,
        draws: &[OutlineBatchDraw<'_>],
    ) -> Result<()> {
        update_dynamic_buffer(draw_ctx.ctx, &self.cb_mask, cast_slice(&MASK_VALUE_VISIBLE))?;

        // SAFETY: Silhouette shaders, constant buffers, viewport, and blend state belong to this device.
        unsafe {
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

        let proj_unjit_t = draw_ctx.proj_unjittered.transpose();
        update_dynamic_buffer(
            draw_ctx.ctx,
            draw_ctx.cb_shadow_proj,
            cast_slice(&proj_unjit_t.to_cols_array()),
        )?;
        let zero = [0.0f32; 4];
        // SAFETY: Coverage RTV and disabled depth state share this device and stay live for Pass 1.
        unsafe {
            draw_ctx
                .ctx
                .ClearRenderTargetView(&self.coverage.rtv, &zero);
            draw_ctx
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.coverage.rtv.clone())]), None);
            draw_ctx.ctx.OMSetDepthStencilState(draw_ctx.ds_disabled, 0);
        }
        self.submit_silhouette_draws(draw_ctx, draws, (&self.rs_msaa_back, &self.rs_msaa_none))?;

        let proj_jit_t = draw_ctx.proj_jittered.transpose();
        update_dynamic_buffer(
            draw_ctx.ctx,
            draw_ctx.cb_shadow_proj,
            cast_slice(&proj_jit_t.to_cols_array()),
        )?;
        // SAFETY: Binding vis_rtv with depth_dsv unbinds coverage.rtv before ResolveSubresource.
        unsafe {
            draw_ctx.ctx.ClearRenderTargetView(&self.vis_rtv, &zero);
            draw_ctx.ctx.OMSetRenderTargets(
                Some(&[Some(self.vis_rtv.clone())]),
                Some(draw_ctx.depth_dsv),
            );
            draw_ctx
                .ctx
                .OMSetDepthStencilState(draw_ctx.ds_depth_read_only, 0);
        }
        self.submit_silhouette_draws(draw_ctx, draws, (&self.rs_bias_back, &self.rs_bias_none))?;

        if let Some((msaa_tex, resolved_tex)) = &self.coverage.resolve_pair {
            // SAFETY: msaa_tex and resolved_tex have identical dimensions and DXGI_FORMAT_R8_UNORM;
            // neither is bound to OM or SRV slots here.
            unsafe {
                draw_ctx
                    .ctx
                    .ResolveSubresource(resolved_tex, 0, msaa_tex, 0, DXGI_FORMAT_R8_UNORM);
            }
        }

        self.composite_outline_to_edge(draw_ctx)
    }

    fn submit_silhouette_draws(
        &self,
        draw_ctx: &mut OutlineDrawCtx<'_>,
        draws: &[OutlineBatchDraw<'_>],
        rasters: (&ID3D11RasterizerState, &ID3D11RasterizerState),
    ) -> Result<()> {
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

    fn composite_outline_to_edge(&self, draw_ctx: &OutlineDrawCtx<'_>) -> Result<()> {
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

        let zero = [0.0f32; 4];
        // SAFETY: Switching OM target to edge_rtv releases vis_rtv before binding coverage/vis SRVs;
        // both SRV slots are unbound immediately after drawing the fullscreen triangle.
        unsafe {
            draw_ctx.ctx.ClearRenderTargetView(&self.edge_rtv, &zero);
            draw_ctx
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.edge_rtv.clone())]), None);
            draw_ctx.ctx.OMSetDepthStencilState(draw_ctx.ds_disabled, 0);
            draw_ctx
                .ctx
                .OMSetBlendState(draw_ctx.bs_opaque, None, 0xFFFF_FFFF);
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
            draw_ctx.ctx.PSSetShaderResources(
                0,
                Some(&[Some(self.coverage.srv.clone()), Some(self.vis_srv.clone())]),
            );
            draw_ctx.ctx.Draw(3, 0);
            draw_ctx.ctx.PSSetShaderResources(0, Some(&[None, None]));
        }
        Ok(())
    }

    fn blit_edge_to_present(&self, draw_ctx: &OutlineDrawCtx<'_>) {
        // SAFETY: edge_rtv was unbound above (or never bound on cache hit); present_rtv and edge_srv
        // share this device and the SRV slot is cleared immediately after the draw.
        unsafe {
            draw_ctx.ctx.RSSetViewports(Some(&[draw_ctx.viewport]));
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
            draw_ctx.ctx.PSSetShader(&self.blit_ps, None);
            draw_ctx
                .ctx
                .PSSetShaderResources(0, Some(&[Some(self.edge_srv.clone())]));
            draw_ctx.ctx.Draw(3, 0);
            draw_ctx.ctx.PSSetShaderResources(0, Some(&[None]));
        }
    }
}

const OUTLINE_BLIT_HLSL: &str = r#"
Texture2D<float4> tEdge : register(t0);

struct VSOut {
    float4 pos : SV_Position;
};

float4 PSMain(VSOut input) : SV_Target {
    int2 px = int2(input.pos.xy);
    float4 col = tEdge.Load(int3(px, 0));
    if (col.a <= 0.004) {
        discard;
    }
    return col;
}
"#;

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

Texture2D<float> tCoverage : register(t0);
Texture2D<float> tVisMask  : register(t1);

struct VSOut {
    float4 pos : SV_Position;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    return o;
}

float loadTex(Texture2D<float> tex, int2 coord, int2 maxCoord) {
    int2 c = clamp(coord, int2(0, 0), maxCoord);
    return tex.Load(int3(c, 0));
}

float4 PSMain(VSOut input) : SV_Target {
    int2 px = int2(input.pos.xy);
    int2 maxCoord = int2(g_TexSize.xy) - int2(1, 1);
    float center = loadTex(tCoverage, px, maxCoord);
    float innerCut = saturate(1.0 - center);
    if (innerCut <= 0.004) {
        discard;
    }

    float edgePeak = 0.0;
    [unroll]
    for (int dy = -2; dy <= 2; ++dy) {
        [unroll]
        for (int dx = -2; dx <= 2; ++dx) {
            if (dx == 0 && dy == 0) {
                continue;
            }
            float d = length(float2(dx, dy));
            if (d > 2.25) {
                continue;
            }
            float w = saturate((2.25 - d) / 1.15);
            float cov = loadTex(tCoverage, px + int2(dx, dy), maxCoord);
            edgePeak = max(edgePeak, cov * w);
        }
    }

    float outlineCov = saturate(edgePeak) * innerCut;
    if (outlineCov <= 0.004) {
        discard;
    }

    float visSum = 0.0;
    float covSum = 0.0;
    [unroll]
    for (int dy = -3; dy <= 3; ++dy) {
        [unroll]
        for (int dx = -3; dx <= 3; ++dx) {
            float d = length(float2(dx, dy));
            float vw = saturate((5.5 - d) / 5.5);
            int2 coord = px + int2(dx, dy);
            visSum += loadTex(tVisMask, coord, maxCoord) * vw;
            covSum += loadTex(tCoverage, coord, maxCoord) * vw;
        }
    }

    float vis = saturate((visSum / max(covSum, 1e-4)) * 3.0);
    float3 col = lerp(float3(0.24, 0.76, 0.92), float3(1.0, 0.68, 0.14), vis);
    float maxAlpha = lerp(0.50, 0.94, vis);
    float alpha = outlineCov * maxAlpha;
    if (alpha <= 0.004) {
        discard;
    }
    return float4(col, alpha);
}
"#;
