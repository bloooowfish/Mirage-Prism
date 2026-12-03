use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_UNORDERED_ACCESS, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_READ, D3D11_CULL_BACK,
    D3D11_CULL_NONE, D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_SOLID,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SUBRESOURCE_DATA,
    D3D11_UAV_DIMENSION_BUFFER, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11UnorderedAccessView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN,
};
use windows::core::s;

use crate::renderer::character::{CharaVisibilityPassParams, CharacterGpuRuntime};
use crate::renderer::d3d_helpers::{
    RasterizerDescSpec, create_dynamic_cb, create_rasterizer_state, update_dynamic_buffer,
};
use crate::renderer::dynamic_scene::handles::OwnerGpuHandle;
use crate::renderer::shaders::compile_hlsl;
use crate::renderer::types::PreparedBatch;
use crate::scene::OwnerTag;
use crate::scene::character::CharacterActorHandle;

const INST_CHUNK: usize = 64;
const MIN_VIS_CAP: u32 = 256;

/// Maps screen-space marquee drag endpoints in `[0, viewport_size]` onto a half-open pixel
/// sub-rectangle `[x0, y0, x1, y1]` inside `[0, full_size]`.
pub fn marquee_pixel_bounds(
    rect_min_px: [f32; 2],
    rect_max_px: [f32; 2],
    viewport_size: [f32; 2],
    full_size: [u32; 2],
) -> Option<[u32; 4]> {
    let [vw, vh] = viewport_size;
    let [full_w, full_h] = full_size;
    if !is_finite_pair(rect_min_px)
        || !is_finite_pair(rect_max_px)
        || !is_finite_pair(viewport_size)
        || vw <= 0.0
        || vh <= 0.0
        || full_w == 0
        || full_h == 0
    {
        return None;
    }

    let min_x = rect_min_px[0].min(rect_max_px[0]);
    let max_x = rect_min_px[0].max(rect_max_px[0]);
    let min_y = rect_min_px[1].min(rect_max_px[1]);
    let max_y = rect_min_px[1].max(rect_max_px[1]);
    if max_x < 0.0 || min_x > vw || max_y < 0.0 || min_y > vh {
        return None;
    }

    let u0 = (min_x / vw).clamp(0.0, 1.0);
    let u1 = (max_x / vw).clamp(0.0, 1.0);
    let v0 = (min_y / vh).clamp(0.0, 1.0);
    let v1 = (max_y / vh).clamp(0.0, 1.0);
    let fw = full_w as f32;
    let fh = full_h as f32;

    let x0 = (u0 * fw).floor().clamp(0.0, (full_w - 1) as f32) as u32;
    let x1 = (u1 * fw).ceil().clamp((x0 + 1) as f32, fw) as u32;
    let y0 = (v0 * fh).floor().clamp(0.0, (full_h - 1) as f32) as u32;
    let y1 = (v1 * fh).ceil().clamp((y0 + 1) as f32, fh) as u32;
    Some([x0, y0, x1, y1])
}

fn is_finite_pair(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

pub(crate) struct MarqueeGpuContext<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) depth_dsv: &'a ID3D11DepthStencilView,
    pub(crate) depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub(crate) bs_opaque: &'a ID3D11BlendState,
    pub(crate) linear_wrap: &'a ID3D11SamplerState,
    pub(crate) full_size: [u32; 2],
    pub(crate) bounds: [u32; 4],
    pub(crate) view: Mat4,
    pub(crate) proj: Mat4,
}

struct VisBufferSet {
    cap: u32,
    buf: ID3D11Buffer,
    uav: ID3D11UnorderedAccessView,
    staging: ID3D11Buffer,
}

pub(crate) struct MarqueeGpuPicker {
    vs_solid: ID3D11VertexShader,
    ps_solid: ID3D11PixelShader,
    vs_cutout: ID3D11VertexShader,
    ps_cutout: ID3D11PixelShader,
    ps_chara: ID3D11PixelShader,
    ds_no_depth: ID3D11DepthStencilState,
    rs_scissor_back: ID3D11RasterizerState,
    rs_scissor_none: ID3D11RasterizerState,
    cb_proj: ID3D11Buffer,
    cb_instances: ID3D11Buffer,
    cb_cand: ID3D11Buffer,
    cube_vb: ID3D11Buffer,
    cube_ib: ID3D11Buffer,
    cube_layout: ID3D11InputLayout,
    vis: VisBufferSet,
    inst_scratch: Vec<f32>,
}

impl MarqueeGpuPicker {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let jobs = [
            ("VSSolid", "vs_5_0"),
            ("PSSolid", "ps_5_0"),
            ("VSCutout", "vs_5_0"),
            ("PSCutout", "ps_5_0"),
            ("PSChara", "ps_5_0"),
        ];
        let tasks: Vec<_> = jobs
            .into_iter()
            .map(|(entry, target)| {
                move |_: &mut crate::assets::SqPackReaderPool| {
                    compile_hlsl(MARQUEE_VIS_HLSL, entry, target)
                }
            })
            .collect();
        let mut compiled = crate::assets::global_worker_pool()
            .run_all(tasks)
            .into_iter();
        let vs_solid_bc = compiled.next().expect("slot 0")?;
        let ps_solid_bc = compiled.next().expect("slot 1")?;
        let vs_cutout_bc = compiled.next().expect("slot 2")?;
        let ps_cutout_bc = compiled.next().expect("slot 3")?;
        let ps_chara_bc = compiled.next().expect("slot 4")?;

        let (mut vs_solid, mut ps_solid, mut vs_cutout, mut ps_cutout, mut ps_chara) =
            (None, None, None, None, None);
        // SAFETY: All compiled shader bytecodes and output slots stay live for device creation.
        unsafe {
            device.CreateVertexShader(&vs_solid_bc, None, Some(&mut vs_solid))?;
            device.CreatePixelShader(&ps_solid_bc, None, Some(&mut ps_solid))?;
            device.CreateVertexShader(&vs_cutout_bc, None, Some(&mut vs_cutout))?;
            device.CreatePixelShader(&ps_cutout_bc, None, Some(&mut ps_cutout))?;
            device.CreatePixelShader(&ps_chara_bc, None, Some(&mut ps_chara))?;
        }

        let ds_no_depth = create_no_depth_ds(device)?;
        let rs_scissor_back = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_BACK,
                front_ccw: true,
                scissor: true,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_bias: 0.0,
            },
        )?;
        let rs_scissor_none = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_NONE,
                front_ccw: true,
                scissor: true,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_bias: 0.0,
            },
        )?;

        let cb_proj = create_dynamic_cb(device, 64)?;
        let cb_instances = create_dynamic_cb(device, (INST_CHUNK * 4 * 16) as u32)?;
        let cb_cand = create_dynamic_cb(device, 16)?;
        let (cube_vb, cube_ib, cube_layout) = create_unit_cube(device, &vs_solid_bc)?;
        let vis = create_vis_buffer_set(device, MIN_VIS_CAP)?;

        Ok(Self {
            vs_solid: vs_solid.ok_or_else(|| anyhow!("VSSolid returned null"))?,
            ps_solid: ps_solid.ok_or_else(|| anyhow!("PSSolid returned null"))?,
            vs_cutout: vs_cutout.ok_or_else(|| anyhow!("VSCutout returned null"))?,
            ps_cutout: ps_cutout.ok_or_else(|| anyhow!("PSCutout returned null"))?,
            ps_chara: ps_chara.ok_or_else(|| anyhow!("PSChara returned null"))?,
            ds_no_depth,
            rs_scissor_back,
            rs_scissor_none,
            cb_proj,
            cb_instances,
            cb_cand,
            cube_vb,
            cube_ib,
            cube_layout,
            vis,
            inst_scratch: vec![0.0; INST_CHUNK * 16],
        })
    }

    pub(crate) fn filter_visible_candidates(
        &mut self,
        gpu: &MarqueeGpuContext<'_>,
        candidates: &[OwnerTag],
        handles: &HashMap<OwnerTag, OwnerGpuHandle>,
        batches: &[PreparedBatch],
        characters: Option<&mut CharacterGpuRuntime>,
    ) -> Result<Vec<bool>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let draws = collect_candidate_draws(candidates, handles, batches);
        if draws.is_empty() {
            return Ok(vec![false; candidates.len()]);
        }

        let needed = (candidates.len() as u32)
            .max(MIN_VIS_CAP)
            .next_power_of_two();
        if self.vis.cap < needed {
            self.vis = create_vis_buffer_set(gpu.device, needed)?;
        }

        let proj_t = gpu.proj.transpose();
        update_dynamic_buffer(gpu.ctx, &self.cb_proj, cast_slice(&proj_t.to_cols_array()))?;
        self.bind_pass_state(gpu);

        self.submit_mesh_batches(gpu, &draws.mesh_draws, batches)?;
        self.submit_cube_draws(gpu, &draws.cube_draws)?;
        if let Some(chars) = characters
            && !draws.chara_draws.is_empty()
        {
            let chara_params = CharaVisibilityPassParams {
                device: gpu.device,
                ctx: gpu.ctx,
                view: gpu.view,
                cb_proj: &self.cb_proj,
                cb_cand: &self.cb_cand,
                ps_chara: &self.ps_chara,
                rs_back: &self.rs_scissor_back,
                rs_none: &self.rs_scissor_none,
            };
            chars.draw_visibility_pass(&chara_params, &draws.chara_draws)?;
        }

        unbind_pass_state(gpu.ctx);
        self.readback_flags(gpu.ctx, candidates.len())
    }

    fn bind_pass_state(&self, gpu: &MarqueeGpuContext<'_>) {
        let [x0, y0, x1, y1] = gpu.bounds;
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: gpu.full_size[0] as f32,
            Height: gpu.full_size[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let scissor = RECT {
            left: x0 as i32,
            top: y0 as i32,
            right: x1 as i32,
            bottom: y1 as i32,
        };
        let uavs = [Some(self.vis.uav.clone())];
        // SAFETY: `vis.uav`, `depth_dsv`, `ds_no_depth`, `bs_opaque`, `depth_copy_srv`, and constant
        // buffers are retained valid COM objects on `gpu.device`.
        unsafe {
            gpu.ctx
                .ClearUnorderedAccessViewUint(&self.vis.uav, &[0u32; 4]);
            gpu.ctx.OMSetRenderTargetsAndUnorderedAccessViews(
                None,
                gpu.depth_dsv,
                0,
                1,
                Some(uavs.as_ptr()),
                None,
            );
            gpu.ctx.OMSetDepthStencilState(&self.ds_no_depth, 0);
            gpu.ctx.OMSetBlendState(gpu.bs_opaque, None, 0xFFFF_FFFF);
            gpu.ctx.RSSetViewports(Some(&[vp]));
            gpu.ctx.RSSetScissorRects(Some(&[scissor]));
            gpu.ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            gpu.ctx.VSSetConstantBuffers(
                0,
                Some(&[Some(self.cb_proj.clone()), Some(self.cb_instances.clone())]),
            );
            gpu.ctx
                .PSSetShaderResources(0, Some(&[Some(gpu.depth_copy_srv.clone())]));
        }
    }

    fn submit_mesh_batches(
        &mut self,
        gpu: &MarqueeGpuContext<'_>,
        mesh_draws: &BTreeMap<usize, Vec<(Mat4, u32)>>,
        batches: &[PreparedBatch],
    ) -> Result<()> {
        for (&bi, instances) in mesh_draws {
            let Some(batch) = batches.get(bi) else {
                continue;
            };
            if batch.mesh_index_count == 0 || instances.is_empty() {
                continue;
            }
            let rs = if batch.two_sided {
                &self.rs_scissor_none
            } else {
                &self.rs_scissor_back
            };
            let cutout = batch
                .shadow_cutout_layout
                .as_ref()
                .zip(batch.cutout_srv.as_ref());
            let vbs = [
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
            ];
            // SAFETY: Batch vertex/index buffers, layouts, shaders, and cutout resources belong to this device.
            unsafe {
                gpu.ctx.RSSetState(rs);
                if let Some((layout, srv)) = cutout {
                    let sampler = batch.cutout_sampler.as_ref().unwrap_or(gpu.linear_wrap);
                    gpu.ctx.IASetInputLayout(layout);
                    gpu.ctx.VSSetShader(&self.vs_cutout, None);
                    gpu.ctx.PSSetShader(&self.ps_cutout, None);
                    gpu.ctx.PSSetShaderResources(1, Some(&[Some(srv.clone())]));
                    gpu.ctx.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                } else {
                    gpu.ctx.IASetInputLayout(&batch.shadow_layout);
                    gpu.ctx.VSSetShader(&self.vs_solid, None);
                    gpu.ctx.PSSetShader(&self.ps_solid, None);
                    gpu.ctx.PSSetShaderResources(1, Some(&[None]));
                }
                gpu.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                gpu.ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            }

            self.draw_chunked_instances(
                gpu,
                instances,
                batch.mesh_index_count,
                batch.mesh_start_index,
            )?;
        }
        Ok(())
    }

    fn submit_cube_draws(
        &mut self,
        gpu: &MarqueeGpuContext<'_>,
        cube_draws: &[(Mat4, u32)],
    ) -> Result<()> {
        if cube_draws.is_empty() {
            return Ok(());
        }
        let stride = 12u32;
        let offset = 0u32;
        // SAFETY: `cube_layout`, `cube_vb`, `cube_ib`, and solid marquee shaders belong to this device.
        unsafe {
            gpu.ctx.RSSetState(&self.rs_scissor_none);
            gpu.ctx.IASetInputLayout(&self.cube_layout);
            gpu.ctx.VSSetShader(&self.vs_solid, None);
            gpu.ctx.PSSetShader(&self.ps_solid, None);
            gpu.ctx.PSSetShaderResources(1, Some(&[None]));
            gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.cube_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            gpu.ctx
                .IASetIndexBuffer(&self.cube_ib, DXGI_FORMAT_R16_UINT, 0);
        }
        self.draw_chunked_instances(gpu, cube_draws, 36, 0)
    }

    fn draw_chunked_instances(
        &mut self,
        gpu: &MarqueeGpuContext<'_>,
        instances: &[(Mat4, u32)],
        index_count: u32,
        start_index: u32,
    ) -> Result<()> {
        for chunk in instances.chunks(INST_CHUNK) {
            for (slot, &(world, cand_idx)) in chunk.iter().enumerate() {
                let mv_t = (gpu.view * world).transpose();
                let off = slot * 16;
                self.inst_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                self.inst_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
                self.inst_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
                self.inst_scratch[off + 12] = f32::from_bits(cand_idx);
                self.inst_scratch[off + 13] = 0.0;
                self.inst_scratch[off + 14] = 0.0;
                self.inst_scratch[off + 15] = 0.0;
            }
            let used_floats = chunk.len() * 16;
            update_dynamic_buffer(
                gpu.ctx,
                &self.cb_instances,
                cast_slice(&self.inst_scratch[..used_floats]),
            )?;
            // SAFETY: Bound VB/IB range and instance chunk fit the uploaded `cb_instances` slice.
            unsafe {
                gpu.ctx
                    .DrawIndexedInstanced(index_count, chunk.len() as u32, start_index, 0, 0);
            }
        }
        Ok(())
    }

    fn readback_flags(&self, ctx: &ID3D11DeviceContext, count: usize) -> Result<Vec<bool>> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `vis.buf` and `vis.staging` have identical `ByteWidth`; `vis.uav` was already
        // unbound from OM before `CopyResource`.
        unsafe {
            ctx.CopyResource(&self.vis.staging, &self.vis.buf);
            ctx.Map(&self.vis.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        if mapped.pData.is_null() {
            // SAFETY: `vis.staging` was mapped cleanly above and must be unmapped before erroring.
            unsafe {
                ctx.Unmap(&self.vis.staging, 0);
            }
            return Err(anyhow!(
                "Map returned null pointer for marquee visibility staging"
            ));
        }
        let mut out = Vec::with_capacity(count);
        // SAFETY: `mapped.pData` exposes at least `vis.cap >= count` readable `u32` flags until `Unmap`.
        unsafe {
            let slice = std::slice::from_raw_parts(mapped.pData.cast::<u32>(), count);
            out.extend(slice.iter().map(|&v| v != 0));
            ctx.Unmap(&self.vis.staging, 0);
        }
        Ok(out)
    }
}

struct CandidateDraws {
    mesh_draws: BTreeMap<usize, Vec<(Mat4, u32)>>,
    cube_draws: Vec<(Mat4, u32)>,
    chara_draws: Vec<(CharacterActorHandle, u32)>,
}

impl CandidateDraws {
    fn is_empty(&self) -> bool {
        self.mesh_draws.is_empty() && self.cube_draws.is_empty() && self.chara_draws.is_empty()
    }
}

fn collect_candidate_draws(
    candidates: &[OwnerTag],
    handles: &HashMap<OwnerTag, OwnerGpuHandle>,
    batches: &[PreparedBatch],
) -> CandidateDraws {
    let mut mesh_draws: BTreeMap<usize, Vec<(Mat4, u32)>> = BTreeMap::new();
    let mut cube_draws = Vec::new();
    let mut chara_draws = Vec::new();

    for (idx, &owner) in candidates.iter().enumerate() {
        let cand_idx = idx as u32;
        let Some(handle) = handles.get(&owner) else {
            continue;
        };
        let mut has_draw = false;
        for iref in &handle.instances {
            let Some(batch) = batches.get(iref.batch_idx) else {
                continue;
            };
            if batch.is_lightshaft || batch.mesh_index_count == 0 {
                continue;
            }
            let Some(inst) = batch.instances.get(iref.inst_idx) else {
                continue;
            };
            if !inst.visible {
                continue;
            }
            mesh_draws
                .entry(iref.batch_idx)
                .or_default()
                .push((inst.world, cand_idx));
            has_draw = true;
        }
        if let Some((pmin, pmax)) = handle.placeholder_local_bounds {
            let local_box = aabb_box_mat(pmin, pmax);
            cube_draws.push((handle.owner_world * local_box, cand_idx));
            has_draw = true;
        }
        if let Some(ch) = handle.character_handle {
            chara_draws.push((ch, cand_idx));
            has_draw = true;
        }
        if !has_draw && handle.has_valid_bounds() {
            cube_draws.push((
                aabb_box_mat(handle.world_aabb.0, handle.world_aabb.1),
                cand_idx,
            ));
        }
    }

    CandidateDraws {
        mesh_draws,
        cube_draws,
        chara_draws,
    }
}

fn aabb_box_mat(bmin: Vec3, bmax: Vec3) -> Mat4 {
    let size = (bmax - bmin).max(Vec3::splat(1e-3));
    Mat4::from_translation(bmin) * Mat4::from_scale(size)
}

fn unbind_pass_state(ctx: &ID3D11DeviceContext) {
    let empty_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
    // SAFETY: Detaches marquee UAV, SRVs, CBs, and scissor rect before readback copy.
    unsafe {
        ctx.OMSetRenderTargetsAndUnorderedAccessViews(
            None,
            None,
            0,
            1,
            Some(empty_uav.as_ptr()),
            None,
        );
        ctx.PSSetShaderResources(0, Some(&[None, None]));
        ctx.PSSetConstantBuffers(0, Some(&[None]));
        ctx.VSSetConstantBuffers(0, Some(&[None, None]));
        ctx.RSSetScissorRects(None);
    }
}

fn create_no_depth_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: false.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_ALWAYS,
        StencilEnable: false.into(),
        ..Default::default()
    };
    let mut ds = None;
    // SAFETY: Stack-local descriptor and output COM slot remain valid for device creation.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (marquee) returned null"))
}

fn create_vis_buffer_set(device: &ID3D11Device, cap: u32) -> Result<VisBufferSet> {
    let byte_width = cap
        .checked_mul(4)
        .ok_or_else(|| anyhow!("marquee capacity overflow"))?;
    let buf_desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: 4,
    };
    let staging_desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        ..Default::default()
    };
    uav_desc.Anonymous.Buffer.FirstElement = 0;
    uav_desc.Anonymous.Buffer.NumElements = cap;
    uav_desc.Anonymous.Buffer.Flags = 0;

    let (mut buf, mut uav, mut staging) = (None, None, None);
    // SAFETY: Buffer/UAV descriptors remain live while initializing device resources.
    unsafe {
        device.CreateBuffer(&buf_desc, None, Some(&mut buf))?;
        let buf = buf.ok_or_else(|| anyhow!("CreateBuffer (marquee vis) returned null"))?;
        device.CreateUnorderedAccessView(&buf, Some(&uav_desc), Some(&mut uav))?;
        device.CreateBuffer(&staging_desc, None, Some(&mut staging))?;
        Ok(VisBufferSet {
            cap,
            buf,
            uav: uav.ok_or_else(|| anyhow!("CreateUnorderedAccessView (marquee) returned null"))?,
            staging: staging
                .ok_or_else(|| anyhow!("CreateBuffer (marquee staging) returned null"))?,
        })
    }
}

fn create_unit_cube(
    device: &ID3D11Device,
    vs_solid_bc: &[u8],
) -> Result<(ID3D11Buffer, ID3D11Buffer, ID3D11InputLayout)> {
    const VERTS: [[f32; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
    ];
    const INDICES: [u16; 36] = [
        0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2,
        1, 3, 7, 1, 7, 5,
    ];
    let vb_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(&VERTS) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let vb_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: VERTS.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let ib_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(&INDICES) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let ib_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: INDICES.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let layout_desc = D3D11_INPUT_ELEMENT_DESC {
        SemanticName: s!("POSITION"),
        SemanticIndex: 0,
        Format: DXGI_FORMAT_R32G32B32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: 0,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    };

    let (mut vb, mut ib, mut layout) = (None, None, None);
    // SAFETY: Static vertex/index slices and compiled VS bytecode remain live throughout creation.
    unsafe {
        device.CreateBuffer(&vb_desc, Some(&vb_init), Some(&mut vb))?;
        device.CreateBuffer(&ib_desc, Some(&ib_init), Some(&mut ib))?;
        device.CreateInputLayout(&[layout_desc], vs_solid_bc, Some(&mut layout))?;
    }
    Ok((
        vb.ok_or_else(|| anyhow!("CreateBuffer (cube VB) returned null"))?,
        ib.ok_or_else(|| anyhow!("CreateBuffer (cube IB) returned null"))?,
        layout.ok_or_else(|| anyhow!("CreateInputLayout (cube) returned null"))?,
    ))
}

const MARQUEE_VIS_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_Proj;
};

cbuffer MarqueeInstances : register(b1) {
    float4 g_InstRows[64 * 4];
};

cbuffer MarqueeCandMeta : register(b0) {
    uint4 g_CandMeta;
};

Texture2D<float> tDepth : register(t0);
Texture2D<float4> tColor0 : register(t1);
SamplerState sColor0 : register(s0);
RWStructuredBuffer<uint> uVisible : register(u0);

struct SolidOut {
    float4 pos : SV_Position;
    nointerpolation uint candIdx : TEXCOORD0;
};

struct CutoutOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
    nointerpolation uint candIdx : TEXCOORD1;
};

SolidOut VSSolid(float4 pos : POSITION, uint instId : SV_InstanceID) {
    SolidOut o;
    uint baseIdx = instId * 4u;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0u], p),
        dot(g_InstRows[baseIdx + 1u], p),
        dot(g_InstRows[baseIdx + 2u], p)
    );
    o.pos = mul(m_Proj, float4(viewPos, 1.0));
    o.candIdx = asuint(g_InstRows[baseIdx + 3u].x);
    return o;
}

void PSSolid(SolidOut i) {
    float zBuf = tDepth.Load(int3(i.pos.xy, 0));
    if (i.pos.z >= zBuf * (1.0 - 2e-4) - 2e-6) {
        uVisible[i.candIdx] = 1u;
    }
}

CutoutOut VSCutout(float4 pos : POSITION, float4 uv : TEXCOORD0, uint instId : SV_InstanceID) {
    CutoutOut o;
    uint baseIdx = instId * 4u;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0u], p),
        dot(g_InstRows[baseIdx + 1u], p),
        dot(g_InstRows[baseIdx + 2u], p)
    );
    o.pos = mul(m_Proj, float4(viewPos, 1.0));
    o.uv = uv.xy;
    o.candIdx = asuint(g_InstRows[baseIdx + 3u].x);
    return o;
}

void PSCutout(CutoutOut i) {
    if (tColor0.Sample(sColor0, i.uv).a < 0.5) {
        discard;
    }
    float zBuf = tDepth.Load(int3(i.pos.xy, 0));
    if (i.pos.z >= zBuf * (1.0 - 2e-4) - 2e-6) {
        uVisible[i.candIdx] = 1u;
    }
}

void PSChara(float4 pos : SV_Position) {
    float zBuf = tDepth.Load(int3(pos.xy, 0));
    if (pos.z >= zBuf * (1.0 - 2e-4) - 2e-6) {
        uVisible[g_CandMeta.x] = 1u;
    }
}
"#;
