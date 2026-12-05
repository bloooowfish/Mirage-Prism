//! Apricot constant blocks: deduplicated writes, packed into a [`CbRing`] when the device can
//! bind constant-buffer offsets, and their binding.
//!
//! Submission runs in chunks. `begin_chunk` opens a ring session; every block written while it
//! is open lands in ring staging, and each planned draw snapshots its windows ([`CbBindings`]).
//! `finish_chunk` uploads the staging with one `WRITE_DISCARD` map, after which the planned draws
//! are issued with their own windows bound. Without the ring a chunk holds one draw and every
//! block is mapped into its dedicated buffer as before.

use anyhow::{Result, bail};
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11Device, ID3D11DeviceContext};
use windows::core::Interface;

use crate::renderer::batches::{CbSlotState, CbStageBindings, apply_cb_stage_bindings};
use crate::renderer::cb_ring::{CbRing, CbRingStaging, CbWindow, LazyCbRing};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::vfx::native_apricot::{ApricotCbSlot, NativeApricotShaders};

/// Ring size in 256-byte windows (256 KiB); a chunk ends early once it is nearly full.
const RING_WINDOWS: usize = 1024;
/// Most blocks one draw writes (seven for decals and models) plus headroom.
const MAX_WINDOWS_PER_DRAW: usize = 8;
/// Largest cached block (`g_PS_UvTransform`, 8 constants).
const MAX_BLOCK_BYTES: usize = 128;
/// Constant-buffer slots per shader stage.
pub(super) const STAGE_CB_SLOTS: usize = 14;
const CACHED_SLOTS: usize = 13;

/// Cache cell of a written Apricot slot; `None` for immutable buffers.
fn cell_index(slot: ApricotCbSlot) -> Option<usize> {
    Some(match slot {
        ApricotCbSlot::VsViewProj => 0,
        ApricotCbSlot::VsProjInv => 1,
        ApricotCbSlot::VsPerInstance => 2,
        ApricotCbSlot::PsViewProjInv => 3,
        ApricotCbSlot::PsInstanceExtra => 4,
        ApricotCbSlot::PsDocument => 5,
        ApricotCbSlot::PsModelSpecific => 6,
        ApricotCbSlot::PsModelLight => 7,
        ApricotCbSlot::PsToneMap => 8,
        ApricotCbSlot::PsDofCoc => 9,
        ApricotCbSlot::PsParameters => 10,
        ApricotCbSlot::PsUvTransform => 11,
        ApricotCbSlot::PsShading => 12,
        ApricotCbSlot::PsDecalSpecific | ApricotCbSlot::ZeroFallback => return None,
    })
}

/// Last bytes written to one slot and where they live: a ring window, or the dedicated buffer.
struct CachedCb {
    bytes: [u8; MAX_BLOCK_BYTES],
    len: usize,
    valid: bool,
    window: Option<CbWindow>,
}

impl Default for CachedCb {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_BLOCK_BYTES],
            len: 0,
            valid: false,
            window: None,
        }
    }
}

impl CachedCb {
    /// Writes `src` unless it equals the cached bytes; returns the number of blocks written.
    fn write(
        &mut self,
        ctx: &ID3D11DeviceContext,
        staging: Option<&mut CbRingStaging>,
        cb: &ID3D11Buffer,
        src: &[u8],
    ) -> Result<usize> {
        if self.valid && self.bytes[..self.len] == *src {
            return Ok(0);
        }
        if src.len() > MAX_BLOCK_BYTES {
            bail!(
                "Apricot constant block of {} bytes exceeds the cache",
                src.len()
            );
        }
        self.bytes[..src.len()].copy_from_slice(src);
        self.len = src.len();
        self.valid = true;
        self.window = None;
        if let Some(staging) = staging {
            // Chunks stop planning before the ring can run out (`chunk_has_room`).
            let Some(window) = staging.push(src) else {
                self.valid = false;
                bail!("VFX constant ring overflow");
            };
            self.window = Some(window);
        } else {
            update_dynamic_buffer(ctx, cb, src)?;
        }
        Ok(1)
    }
}

/// Ring windows each cached slot used when a draw was planned (`None`: dedicated buffer).
#[derive(Clone, Copy)]
pub(in crate::renderer::vfx) struct CbBindings([Option<CbWindow>; CACHED_SLOTS]);

#[derive(Default)]
pub(in crate::renderer::vfx) struct VfxCbCache {
    last_vp_key: Option<[f32; 16]>,
    cached_inv_vp: Mat4,
    last_proj_key: Option<[f32; 16]>,
    cached_inv_proj: Mat4,
    cells: [CachedCb; CACHED_SLOTS],
    ring: LazyCbRing,
    session: bool,
}

impl VfxCbCache {
    pub(super) fn cached_vp_inv(&mut self, vp_mat: Mat4) -> Mat4 {
        let key = vp_mat.to_cols_array();
        if self
            .last_vp_key
            .is_some_and(|prev| bytemuck::bytes_of(&prev) == bytemuck::bytes_of(&key))
        {
            return self.cached_inv_vp;
        }
        let inv = vp_mat.inverse();
        self.last_vp_key = Some(key);
        self.cached_inv_vp = inv;
        inv
    }

    pub(super) fn cached_proj_inv(&mut self, proj: Mat4) -> Mat4 {
        let key = proj.to_cols_array();
        if self
            .last_proj_key
            .is_some_and(|prev| bytemuck::bytes_of(&prev) == bytemuck::bytes_of(&key))
        {
            return self.cached_inv_proj;
        }
        let inv = proj.inverse();
        self.last_proj_key = Some(key);
        self.cached_inv_proj = inv;
        inv
    }

    /// Writes `val` to `slot` (ring staging during a chunk, else its dedicated buffer) unless it
    /// is unchanged. Returns the number of blocks written.
    pub(super) fn write<T: bytemuck::Pod>(
        &mut self,
        ctx: &ID3D11DeviceContext,
        native: &NativeApricotShaders,
        slot: ApricotCbSlot,
        val: &T,
    ) -> Result<usize> {
        let Some(idx) = cell_index(slot) else {
            bail!("Apricot constant slot {slot:?} is immutable");
        };
        let staging = self.session.then(|| self.ring.staging_mut());
        let written = self.cells[idx].write(
            ctx,
            staging,
            native.cb_for_slot(slot),
            bytemuck::bytes_of(val),
        )?;
        #[cfg(any(test, feature = "test-hooks"))]
        if written > 0 {
            super::super::decal_trace::mapped();
        }
        Ok(written)
    }

    /// Opens a chunk. With a ring, blocks still living in the previous upload are re-staged so
    /// draws of this chunk keep reading them after the next discard.
    pub(super) fn begin_chunk(&mut self, device: &ID3D11Device, ctx: &ID3D11DeviceContext) {
        if !self.ring.probe(device, ctx, RING_WINDOWS) {
            return;
        }
        let staging = self.ring.staging_mut();
        staging.clear();
        self.session = true;
        for cell in &mut self.cells {
            if cell.window.is_some() {
                cell.window = staging.push(&cell.bytes[..cell.len]);
                cell.valid = cell.window.is_some();
            }
        }
    }

    /// Whether another draw may be planned into the open chunk (`planned` draws so far).
    pub(super) fn chunk_has_room(&self, planned: usize) -> bool {
        if self.session {
            self.ring.remaining_windows() >= MAX_WINDOWS_PER_DRAW
        } else {
            planned == 0
        }
    }

    /// Uploads the chunk's blocks (one `WRITE_DISCARD` map) and closes the session.
    pub(super) fn finish_chunk(&mut self, ctx: &ID3D11DeviceContext) -> Result<()> {
        if !std::mem::take(&mut self.session) {
            return Ok(());
        }
        self.ring.upload(ctx)
    }

    /// Windows of every cached slot, to bind when the planned draw is issued.
    pub(super) fn bindings(&self) -> CbBindings {
        CbBindings(self.cells.each_ref().map(|cell| cell.window))
    }

    /// Binds one stage's constant buffers for a draw planned with `bindings`.
    pub(super) fn bind_stage(
        &self,
        ctx: &ID3D11DeviceContext,
        native: &NativeApricotShaders,
        stage: (&[(u32, ApricotCbSlot)], bool),
        bindings: &CbBindings,
        cached: &mut [CbSlotState; STAGE_CB_SLOTS],
    ) {
        let (slots, is_vs) = stage;
        let mut desired = CbStageBindings::<STAGE_CB_SLOTS>::EMPTY;
        for &(slot, cb_slot) in slots {
            let idx = slot as usize;
            // D3D11 exposes 14 slots per stage; higher reflection slots cannot be bound.
            if idx >= STAGE_CB_SLOTS {
                continue;
            }
            let window = cell_index(cb_slot).and_then(|cell| bindings.0[cell]);
            match (window, self.ring.ring()) {
                (Some(window), Some(ring)) => {
                    desired.raws[idx] = ring.buffer().as_raw();
                    desired.firsts[idx] = window.first;
                    desired.nums[idx] = window.count;
                }
                _ => desired.raws[idx] = native.cb_for_slot(cb_slot).as_raw(),
            }
            desired.max_slot = desired.max_slot.max(idx + 1);
        }
        if desired.max_slot > 0 {
            // Ranges only occur with a ring, which always carries its D3D11.1 context.
            let ctx1 = self.ring.ring().map(CbRing::ctx1);
            apply_cb_stage_bindings(ctx, ctx1, is_vs, &desired, cached);
        }
    }
}
