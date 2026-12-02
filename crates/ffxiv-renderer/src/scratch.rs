use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::S_OK;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_FEATURE_D3D11_OPTIONS, D3D11_FEATURE_DATA_D3D11_OPTIONS,
    D3D11_QUERY_DESC, D3D11_QUERY_OCCLUSION_PREDICATE, ID3D11DeviceContext1, ID3D11Query,
};
use windows::core::Interface;

use super::*;
use crate::renderer::culling::Frustum;
use crate::renderer::scene_gpu::BatchBuckets;

#[cfg(any(test, feature = "test-hooks"))]
#[path = "water_probe.rs"]
mod water_probe;

pub(super) const INSTANCE_RING_MAX_CONSTANTS: u32 = 16_384; // 256 KiB (multiple of 16 float4s)

#[derive(Clone, Copy)]
pub(super) struct PackedInstanceChunk {
    pub(super) first_const: u32,
    pub(super) num_consts: u32,
    pub(super) inst_start: usize,
    pub(super) inst_count: u32,
}

#[derive(Clone, Copy, Default)]
struct WaterOccSlot {
    pending: bool,
    generation: u64,
    anim_epoch: u64,
}

#[derive(Clone, Copy)]
struct WaterOccResult {
    generation: u64,
    visible: bool,
    anim_epoch: u64,
}

/// Non-blocking 2-slot `D3D11_QUERY_OCCLUSION_PREDICATE` ring for culling occluded water passes.
pub(super) struct WaterOcclusionTracker {
    queries: Option<[ID3D11Query; 2]>,
    slots: [WaterOccSlot; 2],
    write_idx: usize,
    generation: u64,
    hiz_generation: u64,
    active_view: Option<(Vec3, Frustum, bool)>,
    cached: Option<WaterOccResult>,
}

impl WaterOcclusionTracker {
    fn new(device: &ID3D11Device) -> Self {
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
        anim_occluder_in_frustum: bool,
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
            && anim_occluder_in_frustum
        {
            self.cached = None;
        }
    }

    fn poll_slot(&mut self, ctx: &ID3D11DeviceContext, index: usize) {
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

fn supports_cb_offsetting(device: &ID3D11Device) -> bool {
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

pub(super) struct PassFrameScratch {
    pub(super) cb_common: ID3D11Buffer,
    pub(super) cb_camera: ID3D11Buffer,
    pub(super) cb_instancing: ID3D11Buffer,
    pub(super) cb_instancing_ring: Option<ID3D11Buffer>,
    pub(super) cb_prev_instancing: ID3D11Buffer,
    pub(super) cb_pbr_common: ID3D11Buffer,
    pub(super) cb_pbr_zero: ID3D11Buffer,
    pub(super) cb_wetness: ID3D11Buffer,
    pub(super) cb_waving: ID3D11Buffer,
    pub(super) cb_prev_waving: ID3D11Buffer,
    pub(super) cb_decal: ID3D11Buffer,
    pub(super) cb_dir_light: ID3D11Buffer,
    pub(super) cb_dir_draw_zero: ID3D11Buffer,
    pub(super) cb_light_draw_semi: ID3D11Buffer,
    pub(super) cb_fake_specular: ID3D11Buffer,
    pub(super) cb_dir_shadow: ID3D11Buffer,
    pub(super) cb_csm_resolve: ID3D11Buffer,
    pub(super) cb_cloud_zero: ID3D11Buffer,
    pub(super) cb_shadow_proj: ID3D11Buffer,
    pub(super) cb_shadow_bias: ID3D11Buffer,
    pub(super) cb_omni_shadow: ID3D11Buffer,
    pub(super) cb_ambient_array: ID3D11Buffer,
    pub(super) cb_ambient_single: ID3D11Buffer,
    pub(super) cb_ambient_extra_water: ID3D11Buffer,
    pub(super) cb_bg_ambient: ID3D11Buffer,
    pub(super) cb_water: ID3D11Buffer,
    pub(super) cb_lightshaft_param: ID3D11Buffer,
    pub(super) cb_lightshaft_inst: ID3D11Buffer,
    pub(super) cb_present: ID3D11Buffer,
    pub(super) ctx1: OnceLock<Option<ID3D11DeviceContext1>>,
    pub(super) batch_buckets: OnceLock<BatchBuckets>,
    pub(super) water_occ: WaterOcclusionTracker,
    pub(super) instance_scratch: Vec<f32>,
    pub(super) prev_instance_scratch: Vec<f32>,
    pub(super) active_indices_scratch: Vec<usize>,
    pub(super) visible_inst_pool: Vec<usize>,
    pub(super) visible_prepass_spans: Vec<VisibleBatchSpan>,
    pub(super) visible_discard_spans: Vec<VisibleBatchSpan>,
    pub(super) packed_prepass_chunks: Vec<PackedInstanceChunk>,
    pub(super) packed_discard_chunks: Vec<PackedInstanceChunk>,
    pub(super) packed_cpu_fallback: Vec<f32>,
    pub(super) opaque_ring_packed: bool,
    pub(super) opaque_ring_valid: bool,
    pub(super) visible_material_scratch: batches::TransparentScratch,
    pub(super) water_order_scratch: Vec<(usize, f32)>,
    pub(super) last_draw_calls: usize,
    pub(super) transparent_draws: usize,
}

impl PassFrameScratch {
    pub(super) fn buckets(&self, batches: &[PreparedBatch]) -> &BatchBuckets {
        self.batch_buckets
            .get_or_init(|| BatchBuckets::from_batches(batches))
    }

    pub(super) fn invalidate_buckets(&mut self) {
        self.batch_buckets.take();
        self.water_occ.invalidate();
    }

    pub(super) fn device_context1(
        &self,
        ctx: &ID3D11DeviceContext,
    ) -> Option<&ID3D11DeviceContext1> {
        self.ctx1
            .get_or_init(|| ctx.cast::<ID3D11DeviceContext1>().ok())
            .as_ref()
    }

    pub(super) fn update_pbr_time(
        &self,
        ctx: &ID3D11DeviceContext,
        elapsed_sec: f32,
        previous_sec: f32,
        options: types::RenderOptions,
    ) -> Result<()> {
        let gtao_enabled = options.enable_gtao && options.gtao_quality != types::GtaoQuality::Off;
        let mut pbr_floats = [0.0f32; 20];
        pbr_floats[0] = elapsed_sec;
        pbr_floats[1] = previous_sec;
        // Retail `0x1402794CE`: `m_SubSurfaceSSAOMaskMaxRate` = 1.0 under GTAO, 0.0 otherwise.
        pbr_floats[2] = if gtao_enabled { 1.0 } else { 0.0 };
        update_dynamic_buffer(ctx, &self.cb_pbr_common, cast_slice(&pbr_floats))
    }

    pub(super) fn update_environment_buffers(
        &self,
        ctx: &ID3D11DeviceContext,
        eval_env: &crate::assets::env::EvaluatedEnv,
        options: types::RenderOptions,
        view: Mat4,
        elapsed_sec: f32,
        previous: Option<[u8; 48]>,
    ) -> Result<[u8; 48]> {
        let waving_bytes = params::pack_waving_param(
            eval_env.wind_dir_world,
            eval_env.wind_strength,
            options.is_indoor,
            view,
            elapsed_sec,
        );
        update_dynamic_buffer(ctx, &self.cb_waving, &waving_bytes)?;
        let prev_waving = previous.unwrap_or(waving_bytes);
        update_dynamic_buffer(ctx, &self.cb_prev_waving, &prev_waving)?;
        let (wet_0, wet_1) = if options.enable_wet_surfaces {
            (eval_env.wetness_0, eval_env.wetness_1)
        } else {
            (0.0, 0.0)
        };
        let wetness_bytes = params::pack_wetness_param(wet_0, wet_1);
        update_dynamic_buffer(ctx, &self.cb_wetness, &wetness_bytes)?;
        Ok(waving_bytes)
    }

    pub(super) fn new(device: &ID3D11Device, draw_calls: usize) -> Result<Self> {
        let cb_instancing_ring = if supports_cb_offsetting(device) {
            create_dynamic_cb(device, INSTANCE_RING_MAX_CONSTANTS * 16).ok()
        } else {
            None
        };
        let cb_bind = D3D11_BIND_CONSTANT_BUFFER.0 as u32;
        Ok(Self {
            cb_common: create_dynamic_cb(device, 64)?,
            cb_camera: create_dynamic_cb(device, 944)?,
            cb_instancing: create_dynamic_cb(device, 3168)?,
            cb_instancing_ring,
            cb_prev_instancing: create_dynamic_cb(device, 2112)?,
            cb_pbr_common: create_dynamic_cb(device, 80)?,
            cb_pbr_zero: create_immutable_buffer(device, &vec![0u8; 12352], cb_bind, 0, 0)?,
            cb_wetness: create_dynamic_cb(device, 32)?,
            cb_waving: create_dynamic_cb(device, 48)?,
            cb_prev_waving: create_dynamic_cb(device, 48)?,
            cb_decal: create_dynamic_cb(device, 272)?,
            cb_dir_light: create_dynamic_cb(device, 400)?,
            cb_dir_draw_zero: create_immutable_buffer(device, &[0u8; 16], cb_bind, 0, 0)?,
            cb_light_draw_semi: create_immutable_buffer(
                device,
                cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
                cb_bind,
                0,
                0,
            )?,
            cb_fake_specular: create_dynamic_cb(device, 96)?,
            cb_dir_shadow: create_dynamic_cb(device, 128)?,
            cb_csm_resolve: create_dynamic_cb(device, 224)?,
            cb_cloud_zero: create_immutable_buffer(device, &[0u8; 64], cb_bind, 0, 0)?,
            cb_shadow_proj: create_dynamic_cb(device, 64)?,
            cb_shadow_bias: create_immutable_buffer(
                device,
                cast_slice(&types::RETAIL_SHADOW_BIAS_PARAM),
                cb_bind,
                0,
                0,
            )?,
            cb_omni_shadow: create_dynamic_cb(device, 672)?,
            cb_ambient_array: create_dynamic_cb(device, 12352)?,
            cb_ambient_single: create_dynamic_cb(device, 160)?,
            cb_ambient_extra_water: create_dynamic_cb(device, 64)?,
            cb_bg_ambient: create_immutable_buffer(
                device,
                cast_slice(&[0.005f32, 0.005, 0.005, 10.0]),
                cb_bind,
                0,
                0,
            )?,
            cb_water: create_dynamic_cb(device, 304)?,
            cb_lightshaft_param: create_dynamic_cb(device, 32)?,
            cb_lightshaft_inst: create_dynamic_cb(device, 160)?,
            cb_present: create_dynamic_cb(device, 16)?,
            ctx1: OnceLock::new(),
            batch_buckets: OnceLock::new(),
            water_occ: WaterOcclusionTracker::new(device),
            instance_scratch: vec![0.0f32; 33 * 24],
            prev_instance_scratch: vec![0.0f32; 33 * 16],
            active_indices_scratch: Vec::with_capacity(128),
            visible_inst_pool: Vec::with_capacity(2048),
            visible_prepass_spans: Vec::with_capacity(256),
            visible_discard_spans: Vec::with_capacity(128),
            packed_prepass_chunks: Vec::with_capacity(256),
            packed_discard_chunks: Vec::with_capacity(128),
            packed_cpu_fallback: Vec::new(),
            opaque_ring_packed: false,
            opaque_ring_valid: false,
            visible_material_scratch: batches::TransparentScratch::with_capacity(256),
            water_order_scratch: Vec::with_capacity(16),
            last_draw_calls: draw_calls,
            transparent_draws: 0,
        })
    }
}
