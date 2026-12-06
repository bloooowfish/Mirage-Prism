use std::ffi::c_void;

use glam::Vec3;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC, D3D11_QUERY_OCCLUSION_PREDICATE,
    ID3D11Device, ID3D11DeviceContext, ID3D11Query,
};
use windows::core::Interface;

use crate::renderer::culling::Frustum;

#[derive(Clone, Copy, Default)]
pub(super) struct WaterOccSlot {
    pub(super) pending: bool,
    generation: u64,
    anim_epoch: u64,
}

#[derive(Clone, Copy)]
pub(super) struct WaterOccResult {
    generation: u64,
    pub(super) visible: bool,
    anim_epoch: u64,
}

/// Non-blocking 2-slot `D3D11_QUERY_OCCLUSION_PREDICATE` ring for culling occluded water passes.
pub(super) struct WaterOcclusionTracker {
    queries: Option<[ID3D11Query; 2]>,
    pub(super) slots: [WaterOccSlot; 2],
    write_idx: usize,
    generation: u64,
    hiz_generation: u64,
    pub(super) active_view: Option<(Vec3, Frustum, bool)>,
    pub(super) cached: Option<WaterOccResult>,
}

impl WaterOcclusionTracker {
    pub(super) fn new(device: &ID3D11Device) -> Self {
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_OCCLUSION_PREDICATE,
            MiscFlags: 0,
        };
        let mut q0: Option<ID3D11Query> = None;
        let mut q1: Option<ID3D11Query> = None;
        // SAFETY: `desc` is initialized and both query out-slots are live local COM pointers.
        let queries = unsafe {
            let ok0 = device.CreateQuery(&desc, Some(&mut q0)).is_ok();
            let ok1 = device.CreateQuery(&desc, Some(&mut q1)).is_ok();
            if ok0 && ok1 {
                q0.zip(q1).map(|(a, b)| [a, b])
            } else {
                None
            }
        };
        Self {
            queries,
            slots: [WaterOccSlot::default(); 2],
            write_idx: 0,
            generation: 1,
            hiz_generation: 0,
            active_view: None,
            cached: None,
        }
    }

    fn views_match(
        a_pos: Vec3,
        a_frustum: &Frustum,
        a_furn: bool,
        b_pos: Vec3,
        b_frustum: &Frustum,
        b_furn: bool,
    ) -> bool {
        if a_furn != b_furn || a_pos.distance_squared(b_pos) > 0.02 * 0.02 {
            return false;
        }
        // Compare plane normals (ignoring world-origin-amplified `w` shift from Halton TAA jitter).
        // `use_hiz` already guards unjittered camera rotation (`dot > 0.9995`, ~1.8 deg).
        const MAX_NORMAL_DIFF_SQ: f32 = 0.01 * 0.01;
        for i in 0..6 {
            let dn = a_frustum.planes[i].truncate() - b_frustum.planes[i].truncate();
            if dn.length_squared() > MAX_NORMAL_DIFF_SQ {
                return false;
            }
        }
        true
    }

    pub(super) fn begin_frame(
        &mut self,
        ctx: &ID3D11DeviceContext,
        cam_pos: Vec3,
        frustum: &Frustum,
        show_furniture: bool,
        anim_epoch: u64,
        anim_occluder_in_frustum: impl FnOnce() -> bool,
    ) {
        let same_view = self.active_view.is_some_and(|(p, f, sf)| {
            Self::views_match(p, &f, sf, cam_pos, frustum, show_furniture)
        });
        if !same_view {
            self.invalidate();
            self.active_view = Some((cam_pos, *frustum, show_furniture));
        }

        let oldest = self.write_idx;
        self.poll_slot(ctx, oldest);
        self.poll_slot(ctx, 1 - oldest);

        if let Some(res) = self.cached
            && !res.visible
            && res.anim_epoch != anim_epoch
            && anim_occluder_in_frustum()
        {
            self.cached = None;
        }
    }

    pub(super) fn poll_slot(&mut self, ctx: &ID3D11DeviceContext, index: usize) {
        let slot = &mut self.slots[index];
        if !slot.pending {
            return;
        }
        let Some(queries) = &self.queries else {
            return;
        };
        let mut predicate: u32 = 1;
        // SAFETY: The device context and query are live COM objects. The initialized
        // four-byte output matches the BOOL returned for an occlusion predicate.
        let status = unsafe {
            (ctx.vtable().GetData)(
                ctx.as_raw(),
                queries[index].as_raw(),
                (&mut predicate as *mut u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        };
        if status == S_OK {
            slot.pending = false;
            if slot.generation == self.generation {
                self.cached = Some(WaterOccResult {
                    generation: slot.generation,
                    visible: predicate != 0,
                    anim_epoch: slot.anim_epoch,
                });
            }
        } else if status.is_err() {
            slot.pending = false;
            self.invalidate();
        }
    }

    pub(super) fn is_occluded_for(
        &self,
        cam_pos: Vec3,
        frustum: &Frustum,
        show_furniture: bool,
    ) -> bool {
        let Some(res) = self.cached else {
            return false;
        };
        if res.visible
            || res.generation != self.generation
            || self
                .slots
                .iter()
                .any(|slot| slot.pending && slot.generation == self.generation)
        {
            return false;
        }
        self.active_view.is_some_and(|(p, f, sf)| {
            Self::views_match(p, &f, sf, cam_pos, frustum, show_furniture)
        })
    }

    pub(super) fn begin_probe(&mut self, ctx: &ID3D11DeviceContext) -> Option<usize> {
        if self.cached.is_some() {
            return None;
        }
        let queries = self.queries.as_ref()?;
        let slot_idx = if !self.slots[self.write_idx].pending {
            self.write_idx
        } else if !self.slots[1 - self.write_idx].pending {
            1 - self.write_idx
        } else {
            return None;
        };
        // SAFETY: `queries[slot_idx]` is a live occlusion predicate query owned by `self` on `ctx`'s device.
        unsafe {
            ctx.Begin(&queries[slot_idx]);
        }
        Some(slot_idx)
    }

    pub(super) fn invalidate(&mut self) {
        self.cached = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn observe_hiz_generation(&mut self, generation: u64) {
        if self.hiz_generation != generation {
            self.hiz_generation = generation;
            // Pending D3D queries retain their slots until GetData completes.
            // Advancing the generation discards their results even for a stationary camera.
            self.invalidate();
        }
    }

    pub(super) fn end_probe(
        &mut self,
        ctx: &ID3D11DeviceContext,
        slot_idx: usize,
        anim_epoch: u64,
        had_draws: bool,
    ) {
        if let Some(queries) = &self.queries {
            // SAFETY: `slot_idx` was returned by `begin_probe` for this frame on the same context.
            unsafe {
                ctx.End(&queries[slot_idx]);
            }
            if had_draws {
                self.slots[slot_idx] = WaterOccSlot {
                    pending: true,
                    generation: self.generation,
                    anim_epoch,
                };
                self.write_idx = 1 - slot_idx;
            } else {
                self.slots[slot_idx].pending = false;
                self.cached = Some(WaterOccResult {
                    generation: self.generation,
                    visible: false,
                    anim_epoch,
                });
            }
        }
    }
}
