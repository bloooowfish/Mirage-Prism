//! Directional-shadow caster submission for one cascade.
//!
//! Casters are drawn in chunks of up to 33 instances, each chunk needing its own instance
//! matrices. With a constant-buffer ring every chunk of the cascade is packed into staging first,
//! uploaded with one `WRITE_DISCARD` map, and drawn with its window bound to VS b1; without one,
//! each chunk maps the shared `cb_instancing` right before its draw.

use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::ID3D11Buffer;
use windows::core::Interface;

use crate::renderer::Renderer;
use crate::renderer::batches::with_raw_com_slice;
use crate::renderer::cb_ring::CbWindow;
use crate::renderer::culling::Frustum;
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::omni_shadow::ShadowBindCache;

/// Instances per caster draw (the shadow VS instance array).
pub(crate) const CHUNK_INSTANCES: usize = 33;
/// Floats per instance slot in the shadow instance array (three rows used).
pub(crate) const INSTANCE_FLOATS: usize = 24;
/// Ring size for caster matrices (1 MiB); shared with the local (omni) shadow bake.
pub(crate) const CASTER_RING_WINDOWS: usize = 4096;
/// Windows one full chunk takes.
pub(crate) const CHUNK_MAX_WINDOWS: usize = (CHUNK_INSTANCES * INSTANCE_FLOATS * 4).div_ceil(256);

/// One packed caster draw waiting for its ring upload.
#[derive(Clone, Copy)]
pub(crate) struct ShadowCasterDraw {
    pub(crate) batch_idx: usize,
    pub(crate) count: u32,
    pub(crate) window: CbWindow,
}

/// Which casters a cascade pass draws. A cascade's depth is the per-texel minimum over every
/// caster, so drawing the static layer and the animated layer separately gives the same map.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CasterLayer {
    /// Every caster.
    All,
    /// Casters outside the animated list (cached across animation-only changes).
    Static,
    /// Animated-list casters (chains or object behaviors), redrawn as they move.
    Dynamic,
}

impl CasterLayer {
    /// Whether this layer draws an instance that is (`animated`) or is not on the animated list.
    pub(crate) fn includes(self, animated: bool) -> bool {
        match self {
            Self::All => true,
            Self::Static => !animated,
            Self::Dynamic => animated,
        }
    }
}

pub(super) struct CascadeView<'a> {
    pub(super) shadow_view: Mat4,
    pub(super) frustum: &'a Frustum,
    pub(super) show_furniture: bool,
    pub(super) layer: CasterLayer,
}

impl Renderer {
    /// Draws every directional-shadow caster visible in one cascade.
    pub(super) fn submit_dir_shadow_casters(&mut self, view: &CascadeView<'_>) -> Result<()> {
        let mut cache = ShadowBindCache::default();
        let has_ring = self.scratch.shadow_caster_ring.probe(
            &self.gpu.device,
            &self.gpu.ctx,
            CASTER_RING_WINDOWS,
        );
        let caster_count = self
            .scratch
            .buckets(&self.scene_gpu.batches)
            .dir_shadow_casters
            .len();
        self.scratch.shadow_caster_draws.clear();
        self.scratch.shadow_caster_ring.staging_mut().clear();
        if view.layer == CasterLayer::Dynamic {
            self.rebuild_animated_batch_mask();
        }
        for ci in 0..caster_count {
            let batch_idx = self
                .scratch
                .buckets(&self.scene_gpu.batches)
                .dir_shadow_casters[ci];
            if view.layer == CasterLayer::Dynamic && !self.scratch.animated_batch_mask[batch_idx] {
                continue;
            }
            let active_len = self.cull_dir_shadow_batch(batch_idx, view);
            let mut off = 0usize;
            while off < active_len {
                let count = (active_len - off).min(CHUNK_INSTANCES);
                let used = self.pack_dir_shadow_chunk(batch_idx, view.shadow_view, off, count);
                if has_ring {
                    self.stage_caster_chunk(batch_idx, count, used, &mut cache)?;
                } else {
                    self.draw_caster_chunk_immediate(batch_idx, count, used, &mut cache)?;
                }
                off += count;
            }
        }
        if has_ring {
            self.flush_shadow_caster_draws(&mut cache)?;
            // Later users of VS b1 expect the whole shared instancing buffer.
            // SAFETY: `cb_instancing` is a live constant buffer owned by `self.scratch`.
            unsafe {
                self.gpu
                    .ctx
                    .VSSetConstantBuffers(1, Some(&[Some(self.scratch.cb_instancing.clone())]));
            }
        }
        cache.finish(&self.gpu.ctx, &self.shaders);
        Ok(())
    }

    fn rebuild_animated_batch_mask(&mut self) {
        let mask = &mut self.scratch.animated_batch_mask;
        mask.clear();
        mask.resize(self.scene_gpu.batches.len(), false);
        for &bi in &self.scene_gpu.animated_batches {
            if let Some(slot) = mask.get_mut(bi) {
                *slot = true;
            }
        }
    }

    /// Fills `active_indices_scratch` with the batch's instances casting into this cascade.
    fn cull_dir_shadow_batch(&mut self, batch_idx: usize, view: &CascadeView<'_>) -> usize {
        self.scratch.active_indices_scratch.clear();
        let batch = &self.scene_gpu.batches[batch_idx];
        if batch.mesh_index_count == 0 || batch.is_transparent {
            return 0;
        }
        if !batch.any_always_visible
            && !view
                .frustum
                .intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            return 0;
        }
        for (i, inst) in batch.instances.iter().enumerate() {
            if view.layer.includes(inst.anim_list_slot.is_some())
                && inst.visible
                && inst.cast_dir_shadow
                && (view.show_furniture || !inst.is_furniture)
                && (inst.always_visible
                    || view.frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
            {
                self.scratch.active_indices_scratch.push(i);
            }
        }
        self.scratch.active_indices_scratch.len()
    }

    /// Writes the shadow-view matrices of `count` active instances from `off` into
    /// `instance_scratch`; returns the floats used.
    fn pack_dir_shadow_chunk(
        &mut self,
        batch_idx: usize,
        shadow_view: Mat4,
        off: usize,
        count: usize,
    ) -> usize {
        let batch = &self.scene_gpu.batches[batch_idx];
        for (ci, &inst_idx) in self.scratch.active_indices_scratch[off..off + count]
            .iter()
            .enumerate()
        {
            let inst = &batch.instances[inst_idx];
            let mv_t = (shadow_view * inst.world).transpose();
            let s_off = ci * INSTANCE_FLOATS;
            self.scratch.instance_scratch[s_off..s_off + 4]
                .copy_from_slice(&mv_t.x_axis.to_array());
            self.scratch.instance_scratch[s_off + 4..s_off + 8]
                .copy_from_slice(&mv_t.y_axis.to_array());
            self.scratch.instance_scratch[s_off + 8..s_off + 12]
                .copy_from_slice(&mv_t.z_axis.to_array());
        }
        count * INSTANCE_FLOATS - 12
    }

    fn bind_caster_batch(&self, batch_idx: usize, cache: &mut ShadowBindCache) -> (u32, u32) {
        let batch = &self.scene_gpu.batches[batch_idx];
        cache.bind_batch(
            &self.gpu.ctx,
            &self.shaders,
            &self.states.raster.shadow_back,
            &self.states.raster.shadow_none,
            batch,
            batch.two_sided,
        );
        (batch.mesh_index_count, batch.mesh_start_index)
    }

    fn draw_caster_chunk_immediate(
        &mut self,
        batch_idx: usize,
        count: usize,
        used_floats: usize,
        cache: &mut ShadowBindCache,
    ) -> Result<()> {
        let (index_count, start_index) = self.bind_caster_batch(batch_idx, cache);
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_instancing,
            cast_slice(&self.scratch.instance_scratch[..used_floats]),
        )?;
        // SAFETY: The shadow matrix buffer contains this chunk of up to 33 caster transforms
        // and the draw references the selected mesh's bound indices.
        unsafe {
            self.gpu
                .ctx
                .DrawIndexedInstanced(index_count, count as u32, start_index, 0, 0);
        }
        Ok(())
    }

    /// Stages one chunk's matrices, first flushing the pending draws when the ring is full.
    fn stage_caster_chunk(
        &mut self,
        batch_idx: usize,
        count: usize,
        used_floats: usize,
        cache: &mut ShadowBindCache,
    ) -> Result<()> {
        if self.scratch.shadow_caster_ring.remaining_windows() < CHUNK_MAX_WINDOWS {
            self.flush_shadow_caster_draws(cache)?;
        }
        let window = self
            .scratch
            .shadow_caster_ring
            .staging_mut()
            .push(cast_slice(&self.scratch.instance_scratch[..used_floats]))
            .ok_or_else(|| anyhow!("shadow caster ring overflow"))?;
        self.scratch.shadow_caster_draws.push(ShadowCasterDraw {
            batch_idx,
            count: count as u32,
            window,
        });
        Ok(())
    }

    /// Uploads the staged chunks with one map and issues their draws.
    fn flush_shadow_caster_draws(&mut self, cache: &mut ShadowBindCache) -> Result<()> {
        if self.scratch.shadow_caster_draws.is_empty() {
            return Ok(());
        }
        self.scratch.shadow_caster_ring.upload(&self.gpu.ctx)?;
        if let Some(ring) = self.scratch.shadow_caster_ring.ring() {
            let raws = [ring.buffer().as_raw()];
            for draw in &self.scratch.shadow_caster_draws {
                let (index_count, start_index) = self.bind_caster_batch(draw.batch_idx, cache);
                // SAFETY: The ring buffer is owned by `self.scratch` and outlives the calls; the
                // window is 16-constant aligned inside the uploaded allocation and holds this
                // draw's instance matrices.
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
                    self.gpu
                        .ctx
                        .DrawIndexedInstanced(index_count, draw.count, start_index, 0, 0);
                }
            }
        }
        self.scratch.shadow_caster_draws.clear();
        self.scratch.shadow_caster_ring.staging_mut().clear();
        Ok(())
    }
}
