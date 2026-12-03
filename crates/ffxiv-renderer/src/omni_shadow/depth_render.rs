use anyhow::Result;
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_SHADER_RESOURCE, D3D11_DEPTH_STENCIL_VIEW_DESC,
    D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11RasterizerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R16_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::core::Interface;

use super::math::{BakedLocalShadow, BakedShadowKind, should_exclude_self_shadow};
use crate::renderer::PreparedBatch;
use crate::renderer::culling::Frustum;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::BatchInstance;

pub(super) fn create_depth_target(
    device: &ID3D11Device,
    size: u32,
) -> Result<(ID3D11DepthStencilView, ID3D11ShaderResourceView)> {
    // Retail `sub_1402D9D30` / `sub_140218340:110-118` (`0x5140`): local shadow depth targets
    // use `R16_TYPELESS` with `D16_UNORM` DSV and `R16_UNORM` SRV.
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D16_UNORM,
        ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    dsv_desc.Anonymous.Texture2D.MipSlice = 0;
    let mut dsv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateDepthStencilView(&tex, Some(&dsv_desc), Some(&mut dsv))?;
    }

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16_UNORM,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = 1;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }

    Ok((dsv.unwrap(), srv.unwrap()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasterFilter {
    All,
    StaticOnly,
    DynamicOnly,
}

impl CasterFilter {
    pub fn matches_instance(self, inst: &BatchInstance) -> bool {
        match self {
            Self::All => true,
            Self::StaticOnly => {
                !inst.is_animated && inst.object_behavior.is_none() && !inst.shadow_dynamic
            }
            Self::DynamicOnly => {
                inst.is_animated || inst.object_behavior.is_some() || inst.shadow_dynamic
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ShadowBindCache {
    rs_two_sided: Option<bool>,
    cutout: bool,
    layout: usize,
    vb: usize,
    vb_strides: [u32; 3],
    vb_offsets: [u32; 3],
    ib: usize,
    srv: usize,
    samp: usize,
}

impl ShadowBindCache {
    pub(crate) fn bind_batch(
        &mut self,
        ctx: &ID3D11DeviceContext,
        shaders: &ShaderCache,
        rs_shadow_back: &ID3D11RasterizerState,
        rs_shadow_none: &ID3D11RasterizerState,
        batch: &PreparedBatch,
        two_sided: bool,
    ) {
        if self.rs_two_sided != Some(two_sided) {
            let rs = if two_sided {
                rs_shadow_none
            } else {
                rs_shadow_back
            };
            // SAFETY: Both rasterizer states belong to this context's device.
            unsafe {
                ctx.RSSetState(rs);
            }
            self.rs_two_sided = Some(two_sided);
        }

        let cutout_setup = if batch.uses_discard {
            batch
                .shadow_cutout_layout
                .as_ref()
                .zip(batch.cutout_srv.as_ref())
                .zip(batch.cutout_sampler.as_ref())
        } else {
            None
        };

        // SAFETY: All bound layouts, shaders, SRVs, samplers, and buffers belong to this device
        // and match the prepared batch's vertex streams and u16 index buffer.
        unsafe {
            if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                if !self.cutout {
                    ctx.VSSetShader(&shaders.shadow_cutout_vs, None);
                    ctx.PSSetShader(&shaders.shadow_cutout_ps, None);
                    self.cutout = true;
                }
                let layout_ptr = cutout_layout.as_raw() as usize;
                if self.layout != layout_ptr {
                    ctx.IASetInputLayout(cutout_layout);
                    self.layout = layout_ptr;
                }
                let srv_ptr = srv.as_raw() as usize;
                if self.srv != srv_ptr {
                    ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    self.srv = srv_ptr;
                }
                let samp_ptr = samp.as_raw() as usize;
                if self.samp != samp_ptr {
                    ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
                    self.samp = samp_ptr;
                }
            } else {
                if self.cutout {
                    ctx.VSSetShader(&shaders.shadow_depth_vs, None);
                    ctx.PSSetShader(None, None);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    self.cutout = false;
                    self.srv = 0;
                }
                let layout_ptr = batch.shadow_layout.as_raw() as usize;
                if self.layout != layout_ptr {
                    ctx.IASetInputLayout(&batch.shadow_layout);
                    self.layout = layout_ptr;
                }
            }

            let vb_ptr = batch.vb.as_raw() as usize;
            if self.vb != vb_ptr
                || self.vb_strides != batch.vb_strides
                || self.vb_offsets != batch.vb_offsets
            {
                let vbs = [
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                ];
                ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                self.vb = vb_ptr;
                self.vb_strides = batch.vb_strides;
                self.vb_offsets = batch.vb_offsets;
            }

            let ib_ptr = batch.ib.as_raw() as usize;
            if self.ib != ib_ptr {
                ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                self.ib = ib_ptr;
            }
        }
    }

    pub(crate) fn finish(&mut self, ctx: &ID3D11DeviceContext, shaders: &ShaderCache) {
        if self.cutout {
            // SAFETY: Restoring depth-only VS and unbinding PS/SRV[0] leaves the context clean.
            unsafe {
                ctx.PSSetShader(None, None);
                ctx.PSSetShaderResources(0, Some(&[None]));
                ctx.VSSetShader(&shaders.shadow_depth_vs, None);
            }
            self.cutout = false;
            self.srv = 0;
        }
    }
}

pub(super) fn collect_light_candidate_batches(
    batches: &[PreparedBatch],
    entry: &BakedLocalShadow,
    show_furniture: bool,
    filter: CasterFilter,
    out: &mut Vec<usize>,
) {
    out.clear();
    let face_count = if entry.kind == BakedShadowKind::Omni {
        4
    } else {
        1
    };
    for (bi, batch) in batches.iter().enumerate() {
        if batch.mesh_index_count == 0 || batch.is_transparent {
            continue;
        }
        if !batch.any_always_visible
            && !entry.face_frustums[..face_count]
                .iter()
                .any(|f| f.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max))
        {
            continue;
        }
        let has_caster = batch.instances.iter().any(|inst| {
            inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && filter.matches_instance(inst)
                && !should_exclude_self_shadow(entry.owner_furniture_id, inst.owner_furniture_id)
                && ((show_furniture && entry.include_furniture_casters) || !inst.is_furniture)
        });
        if has_caster {
            out.push(bi);
        }
    }
    out.sort_unstable_by_key(|&bi| {
        let b = &batches[bi];
        (
            b.uses_discard,
            b.local_shadow_two_sided,
            b.vb.as_raw() as usize,
            b.ib.as_raw() as usize,
        )
    });
}

pub(super) struct ShadowFaceState<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub shaders: &'a ShaderCache,
    pub rs_shadow_back: &'a ID3D11RasterizerState,
    pub rs_shadow_none: &'a ID3D11RasterizerState,
    pub cb_instancing: &'a ID3D11Buffer,
    pub instance_scratch: &'a mut [f32],
    pub batches: &'a [PreparedBatch],
    pub show_furniture: bool,
    pub entry: &'a BakedLocalShadow,
    pub filter: CasterFilter,
    pub cand_len: usize,
}

pub(super) fn render_depth_face(
    state: &mut ShadowFaceState<'_>,
    cache: &mut ShadowBindCache,
    vp: D3D11_VIEWPORT,
    light_view: Mat4,
    light_frustum: &Frustum,
    indices: &mut Vec<usize>,
) -> Result<()> {
    // SAFETY: The viewport slice lives through the RSSetViewports call.
    unsafe {
        state.ctx.RSSetViewports(Some(&[vp]));
    }
    let entry = state.entry;
    let filter = state.filter;
    let cand_len = state.cand_len;

    for ci in 0..cand_len {
        let batch_idx = indices[ci];
        let batch = &state.batches[batch_idx];
        if !batch.any_always_visible
            && !light_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            continue;
        }
        indices.truncate(cand_len);
        for (i, inst) in batch.instances.iter().enumerate() {
            if inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && filter.matches_instance(inst)
                && !should_exclude_self_shadow(entry.owner_furniture_id, inst.owner_furniture_id)
                && ((state.show_furniture && entry.include_furniture_casters) || !inst.is_furniture)
                && (inst.always_visible
                    || light_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
            {
                indices.push(i);
            }
        }
        if indices.len() == cand_len {
            continue;
        }
        cache.bind_batch(
            state.ctx,
            state.shaders,
            state.rs_shadow_back,
            state.rs_shadow_none,
            batch,
            batch.local_shadow_two_sided,
        );

        let active = &indices[cand_len..];
        for chunk in active.chunks(33) {
            for (slot, &inst_idx) in chunk.iter().enumerate() {
                let inst = &batch.instances[inst_idx];
                let mv_t = (light_view * inst.world).transpose();
                let off = slot * 24;
                state.instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                state.instance_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
                state.instance_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
            }
            let used_floats = chunk.len() * 24 - 12;
            update_dynamic_buffer(
                state.ctx,
                state.cb_instancing,
                cast_slice(&state.instance_scratch[..used_floats]),
            )?;
            // SAFETY: Mesh index ranges come from the prepared batch; each draw uses at most the 33 uploaded transforms.
            unsafe {
                state.ctx.DrawIndexedInstanced(
                    batch.mesh_index_count,
                    chunk.len() as u32,
                    batch.mesh_start_index,
                    0,
                    0,
                );
            }
        }
    }
    indices.truncate(cand_len);
    Ok(())
}
