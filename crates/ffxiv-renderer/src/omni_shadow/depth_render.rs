use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};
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
use crate::renderer::batches::{bind_vertex_buffers_raw, with_raw_com_slice};
use crate::renderer::cb_ring::LazyCbRing;
use crate::renderer::culling::Frustum;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::dynamic_scene::DynamicSceneRuntime;
use crate::renderer::lighting_passes::{
    CHUNK_INSTANCES, CHUNK_MAX_WINDOWS, INSTANCE_FLOATS, ShadowCasterDraw,
};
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
                bind_vertex_buffers_raw(ctx, &batch.vb, &batch.vb_strides, &batch.vb_offsets);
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

/// Batches that can hold a [`CasterFilter::DynamicOnly`] caster: animated batches (animation
/// chain or object behavior) plus batches with instances being dragged (`shadow_dynamic`).
/// Sorted ascending without duplicates, matching the order of a full scan.
pub(super) fn dynamic_caster_batches(
    animated_batches: &[usize],
    dynamic_scene: Option<&DynamicSceneRuntime>,
) -> Vec<usize> {
    let mut out = animated_batches.to_vec();
    if let Some(rt) = dynamic_scene {
        for handle in rt.index.handles.values().filter(|h| h.dragging) {
            out.extend(handle.instances.iter().map(|iref| iref.batch_idx));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Collects the batches with at least one caster for `entry`. `candidates` restricts the scan to
/// a sorted subset (the dynamic caster batches); `None` scans every batch.
pub(super) fn collect_light_candidate_batches(
    batches: &[PreparedBatch],
    candidates: Option<&[usize]>,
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
    let mut scan = |bi: usize| {
        let Some(batch) = batches.get(bi) else {
            return;
        };
        if batch.mesh_index_count == 0 || batch.is_transparent {
            return;
        }
        if !batch.any_always_visible
            && !entry.face_frustums[..face_count]
                .iter()
                .any(|f| f.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max))
        {
            return;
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
    };
    match candidates {
        Some(list) => list.iter().for_each(|&bi| scan(bi)),
        None => (0..batches.len()).for_each(&mut scan),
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

/// Casters of one bake that pass every per-instance test except a face frustum: instance indices
/// in `insts`, grouped per candidate batch in candidate order as `(batch, start, end)`.
#[derive(Default)]
pub(crate) struct CasterPrefilter {
    insts: Vec<usize>,
    spans: Vec<(usize, usize, usize)>,
}

impl CasterPrefilter {
    pub(super) fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

fn aabb_overlaps(a: (Vec3, Vec3), min: Vec3, max: Vec3) -> bool {
    a.0.cmple(max).all() && min.cmple(a.1).all()
}

/// Fills `out` with the casters of `candidates` for `entry`, once per bake instead of once per
/// face. Instances whose bounds miss the entry's reach box cannot touch any face, so dropping
/// them leaves the depth map unchanged.
pub(super) fn prefilter_casters(
    batches: &[PreparedBatch],
    candidates: &[usize],
    entry: &BakedLocalShadow,
    show_furniture: bool,
    filter: CasterFilter,
    out: &mut CasterPrefilter,
) {
    out.insts.clear();
    out.spans.clear();
    let furniture_ok = show_furniture && entry.include_furniture_casters;
    for &batch_idx in candidates {
        let batch = &batches[batch_idx];
        let start = out.insts.len();
        for (i, inst) in batch.instances.iter().enumerate() {
            if inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && filter.matches_instance(inst)
                && !should_exclude_self_shadow(entry.owner_furniture_id, inst.owner_furniture_id)
                && (furniture_ok || !inst.is_furniture)
                && (inst.always_visible
                    || entry
                        .reach
                        .is_none_or(|r| aabb_overlaps(r, inst.aabb_min, inst.aabb_max)))
            {
                out.insts.push(i);
            }
        }
        if out.insts.len() > start {
            out.spans.push((batch_idx, start, out.insts.len()));
        }
    }
}

pub(super) struct ShadowFaceState<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub shaders: &'a ShaderCache,
    pub rs_shadow_back: &'a ID3D11RasterizerState,
    pub rs_shadow_none: &'a ID3D11RasterizerState,
    pub cb_instancing: &'a ID3D11Buffer,
    pub instance_scratch: &'a mut [f32],
    pub batches: &'a [PreparedBatch],
    pub casters: &'a CasterPrefilter,
    /// Caster-matrix ring (when the device binds constant-buffer offsets) and the chunks
    /// waiting for its upload; `None` maps `cb_instancing` per chunk.
    pub ring: Option<&'a mut LazyCbRing>,
    pub ring_draws: &'a mut Vec<ShadowCasterDraw>,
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
    if let Some(ring) = state.ring.as_deref_mut() {
        ring.staging_mut().clear();
        state.ring_draws.clear();
    }

    let casters = state.casters;
    for &(batch_idx, start, end) in &casters.spans {
        let batch = &state.batches[batch_idx];
        if !batch.any_always_visible
            && !light_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            continue;
        }
        indices.clear();
        for &i in &casters.insts[start..end] {
            let inst = &batch.instances[i];
            if inst.always_visible || light_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                indices.push(i);
            }
        }
        if indices.is_empty() {
            continue;
        }
        if state.ring.is_none() {
            bind_shadow_batch(state, cache, batch_idx);
        }

        let active = &indices[..];
        for chunk in active.chunks(CHUNK_INSTANCES) {
            for (slot, &inst_idx) in chunk.iter().enumerate() {
                let inst = &batch.instances[inst_idx];
                let mv_t = (light_view * inst.world).transpose();
                let off = slot * INSTANCE_FLOATS;
                state.instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                state.instance_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
                state.instance_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
            }
            let used_floats = chunk.len() * INSTANCE_FLOATS - 12;
            if state.ring.is_some() {
                stage_shadow_chunk(state, cache, batch_idx, chunk.len(), used_floats)?;
                continue;
            }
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
    if state.ring.is_some() {
        flush_shadow_draws(state, cache)?;
        // Later users of VS b1 expect the whole shared instancing buffer.
        // SAFETY: `cb_instancing` is a live constant buffer of this context's device.
        unsafe {
            state
                .ctx
                .VSSetConstantBuffers(1, Some(&[Some(state.cb_instancing.clone())]));
        }
    }
    indices.clear();
    Ok(())
}

fn bind_shadow_batch(state: &ShadowFaceState<'_>, cache: &mut ShadowBindCache, batch_idx: usize) {
    let batch = &state.batches[batch_idx];
    cache.bind_batch(
        state.ctx,
        state.shaders,
        state.rs_shadow_back,
        state.rs_shadow_none,
        batch,
        batch.local_shadow_two_sided,
    );
}

/// Stages one chunk's matrices in the ring, first flushing the pending draws when it is full.
fn stage_shadow_chunk(
    state: &mut ShadowFaceState<'_>,
    cache: &mut ShadowBindCache,
    batch_idx: usize,
    count: usize,
    used_floats: usize,
) -> Result<()> {
    if state
        .ring
        .as_deref()
        .is_some_and(|ring| ring.remaining_windows() < CHUNK_MAX_WINDOWS)
    {
        flush_shadow_draws(state, cache)?;
    }
    let Some(ring) = state.ring.as_deref_mut() else {
        return Ok(());
    };
    let window = ring
        .staging_mut()
        .push(cast_slice(&state.instance_scratch[..used_floats]))
        .ok_or_else(|| anyhow!("local shadow caster ring overflow"))?;
    state.ring_draws.push(ShadowCasterDraw {
        batch_idx,
        count: count as u32,
        window,
    });
    Ok(())
}

/// Uploads the staged chunks with one map and issues their draws in staging order.
fn flush_shadow_draws(state: &mut ShadowFaceState<'_>, cache: &mut ShadowBindCache) -> Result<()> {
    if state.ring_draws.is_empty() {
        return Ok(());
    }
    let Some(lazy) = state.ring.as_deref_mut() else {
        return Ok(());
    };
    lazy.upload(state.ctx)?;
    if let Some(ring) = lazy.ring() {
        let raws = [ring.buffer().as_raw()];
        for draw in state.ring_draws.iter() {
            let batch = &state.batches[draw.batch_idx];
            cache.bind_batch(
                state.ctx,
                state.shaders,
                state.rs_shadow_back,
                state.rs_shadow_none,
                batch,
                batch.local_shadow_two_sided,
            );
            // SAFETY: The ring buffer outlives the calls; the window is 16-constant aligned inside
            // the uploaded allocation and holds this draw's instance matrices.
            unsafe {
                with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
                    ring.ctx1().VSSetConstantBuffers1(
                        1,
                        1,
                        Some(bufs.as_ptr()),
                        Some(&draw.window.first),
                        Some(&draw.window.count),
                    );
                });
                state.ctx.DrawIndexedInstanced(
                    batch.mesh_index_count,
                    draw.count,
                    batch.mesh_start_index,
                    0,
                    0,
                );
            }
        }
    }
    lazy.staging_mut().clear();
    state.ring_draws.clear();
    Ok(())
}
