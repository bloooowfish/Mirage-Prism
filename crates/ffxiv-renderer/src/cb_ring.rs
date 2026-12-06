//! Constant-buffer ring: small per-draw constant blocks packed into one dynamic buffer.
//!
//! Mapping a small dedicated constant buffer with `WRITE_DISCARD` for every draw costs driver
//! time on each call while the GPU work stays tiny. A ring session instead packs the blocks of a
//! run of draws into CPU staging (256-byte windows), uploads all of them with one
//! `WRITE_DISCARD` map, and binds each draw's window through `*SetConstantBuffers1` offsets.
//!
//! `NO_OVERWRITE` maps are deliberately not used: on constant buffers they need the optional
//! `MapNoOverwriteOnDynamicConstantBuffer` cap. Every upload discards the whole buffer, so a
//! session must finish planning its draws before it uploads, and windows from an earlier session
//! are only valid for draws issued before the next upload (the map renames the buffer).

use std::ffi::c_void;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_FEATURE_D3D11_OPTIONS, D3D11_FEATURE_DATA_D3D11_OPTIONS, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11DeviceContext1,
};
use windows::core::Interface;

use crate::renderer::d3d_helpers::{create_dynamic_cb, update_dynamic_buffer};

/// Alignment and minimum size of one ring window (`*SetConstantBuffers1` offsets are in
/// multiples of 16 constants).
pub(crate) const CB_WINDOW_BYTES: usize = 256;
const CONSTANT_BYTES: usize = 16;

/// One packed block: `first` and `count` are in 16-byte constants, ready for
/// `*SetConstantBuffers1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CbWindow {
    pub(crate) first: u32,
    pub(crate) count: u32,
}

/// CPU side of a ring: blocks padded with zeros to whole 256-byte windows, so a shader reading
/// past the written bytes sees zeros exactly as it would past the end of a dedicated buffer.
#[derive(Debug, Default)]
pub(crate) struct CbRingStaging {
    bytes: Vec<u8>,
    capacity_bytes: usize,
}

impl CbRingStaging {
    pub(crate) fn new(capacity_windows: usize) -> Self {
        let capacity_bytes = capacity_windows * CB_WINDOW_BYTES;
        Self {
            bytes: Vec::with_capacity(capacity_bytes),
            capacity_bytes,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whole windows still free.
    pub(crate) fn remaining_windows(&self) -> usize {
        (self.capacity_bytes - self.bytes.len()) / CB_WINDOW_BYTES
    }

    /// Appends `data` as a new block, or returns `None` when the ring is full (or `data` is empty).
    pub(crate) fn push(&mut self, data: &[u8]) -> Option<CbWindow> {
        if data.is_empty() {
            return None;
        }
        let padded = data.len().next_multiple_of(CB_WINDOW_BYTES);
        if self.bytes.len() + padded > self.capacity_bytes {
            return None;
        }
        let first = u32::try_from(self.bytes.len() / CONSTANT_BYTES).ok()?;
        let count = u32::try_from(padded / CONSTANT_BYTES).ok()?;
        self.bytes.extend_from_slice(data);
        self.bytes.resize(self.bytes.len() + padded - data.len(), 0);
        Some(CbWindow { first, count })
    }
}

/// Whether the device can bind constant-buffer ranges (`*SetConstantBuffers1` offsets).
pub(crate) fn supports_cb_offsetting(device: &ID3D11Device) -> bool {
    let mut opts = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
    // SAFETY: `opts` matches `D3D11_FEATURE_D3D11_OPTIONS` and remains live for `CheckFeatureSupport`.
    let ok = unsafe {
        device
            .CheckFeatureSupport(
                D3D11_FEATURE_D3D11_OPTIONS,
                (&mut opts as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast::<c_void>(),
                std::mem::size_of::<D3D11_FEATURE_DATA_D3D11_OPTIONS>() as u32,
            )
            .is_ok()
    };
    ok && opts.ConstantBufferOffsetting.as_bool()
}

/// GPU ring: one dynamic constant buffer plus the D3D11.1 context used for offset binding.
pub(crate) struct CbRing {
    buffer: ID3D11Buffer,
    ctx1: ID3D11DeviceContext1,
}

impl CbRing {
    /// `None` when the device cannot bind constant-buffer offsets; callers keep their per-draw
    /// dedicated-buffer path then.
    pub(crate) fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        capacity_windows: usize,
    ) -> Option<Self> {
        if !supports_cb_offsetting(device) {
            return None;
        }
        let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok()?;
        let bytes = u32::try_from(capacity_windows * CB_WINDOW_BYTES).ok()?;
        let buffer = create_dynamic_cb(device, bytes).ok()?;
        Some(Self { buffer, ctx1 })
    }

    pub(crate) fn buffer(&self) -> &ID3D11Buffer {
        &self.buffer
    }

    pub(crate) fn ctx1(&self) -> &ID3D11DeviceContext1 {
        &self.ctx1
    }

    /// Uploads the staged blocks with a single `WRITE_DISCARD` map (no-op when empty).
    pub(crate) fn upload(&self, ctx: &ID3D11DeviceContext, staging: &CbRingStaging) -> Result<()> {
        if staging.is_empty() {
            return Ok(());
        }
        update_dynamic_buffer(ctx, &self.buffer, staging.bytes())
    }
}

/// A [`CbRing`] created on first use (it needs the immediate context) together with its staging.
#[derive(Default)]
pub(crate) struct LazyCbRing {
    probed: bool,
    ring: Option<CbRing>,
    staging: CbRingStaging,
}

impl LazyCbRing {
    /// Creates the ring on the first call; returns whether one is available.
    pub(crate) fn probe(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        capacity_windows: usize,
    ) -> bool {
        if !self.probed {
            self.probed = true;
            self.ring = CbRing::new(device, ctx, capacity_windows);
            if self.ring.is_some() {
                self.staging = CbRingStaging::new(capacity_windows);
            }
        }
        self.ring.is_some()
    }

    pub(crate) fn ring(&self) -> Option<&CbRing> {
        self.ring.as_ref()
    }

    pub(crate) fn staging_mut(&mut self) -> &mut CbRingStaging {
        &mut self.staging
    }

    pub(crate) fn remaining_windows(&self) -> usize {
        self.staging.remaining_windows()
    }

    /// Uploads the staged blocks (no-op without a ring or with empty staging).
    pub(crate) fn upload(&self, ctx: &ID3D11DeviceContext) -> Result<()> {
        match &self.ring {
            Some(ring) => ring.upload(ctx, &self.staging),
            None => Ok(()),
        }
    }
}
