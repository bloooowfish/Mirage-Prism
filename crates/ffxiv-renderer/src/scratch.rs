use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext1;
use windows::core::Interface;

use super::*;
use crate::renderer::cb_ring::{CbWindow, LazyCbRing, supports_cb_offsetting};
use crate::renderer::scene_gpu::BatchBuckets;
use crate::renderer::water_occlusion::WaterOcclusionTracker;

#[cfg(any(test, feature = "test-hooks"))]
#[path = "water_probe.rs"]
mod water_probe;

pub(super) const INSTANCE_RING_MAX_CONSTANTS: u32 = 65_536; // 1 MiB (multiple of 16 float4s)
pub(super) const PREV_INSTANCE_RING_MAX_CONSTANTS: u32 = 32_768; // 512 KiB (multiple of 16 float4s)

#[derive(Clone, Copy)]
pub(super) struct PackedInstanceChunk {
    pub(super) first_const: u32,
    pub(super) num_consts: u32,
    pub(super) prev_first_const: u32,
    pub(super) prev_num_consts: u32,
    pub(super) inst_start: usize,
    pub(super) inst_count: u32,
}

pub(super) struct PassFrameScratch {
    pub(super) cb_common: ID3D11Buffer,
    pub(super) cb_camera: ID3D11Buffer,
    pub(super) cb_instancing: ID3D11Buffer,
    pub(super) cb_instancing_ring: Option<ID3D11Buffer>,
    pub(super) cb_prev_instancing: ID3D11Buffer,
    pub(super) cb_prev_instancing_ring: Option<ID3D11Buffer>,
    pub(super) cb_pbr_common: ID3D11Buffer,
    pub(super) cb_wetness: ID3D11Buffer,
    pub(super) cb_waving: ID3D11Buffer,
    pub(super) cb_prev_waving: ID3D11Buffer,
    pub(super) cb_decal: ID3D11Buffer,
    pub(super) cb_dir_light: ID3D11Buffer,
    pub(super) cb_fake_specular: ID3D11Buffer,
    pub(super) cb_dir_shadow: ID3D11Buffer,
    pub(super) cb_csm_resolve: ID3D11Buffer,
    pub(super) cb_shadow_proj: ID3D11Buffer,
    pub(super) cb_omni_shadow: ID3D11Buffer,
    pub(super) cb_ambient_array: ID3D11Buffer,
    pub(super) cb_ambient_single: ID3D11Buffer,
    pub(super) cb_ambient_extra_water: ID3D11Buffer,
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
    /// Per-range outputs of the parallel opaque cull, kept for their allocations.
    pub(super) opaque_cull_chunks: Vec<batches::OpaqueCullChunk>,
    pub(super) visible_prepass_spans: Vec<VisibleBatchSpan>,
    pub(super) visible_discard_spans: Vec<VisibleBatchSpan>,
    pub(super) packed_prepass_chunks: Vec<PackedInstanceChunk>,
    pub(super) packed_discard_chunks: Vec<PackedInstanceChunk>,
    pub(super) packed_cpu_fallback: Vec<f32>,
    pub(super) opaque_ring_packed: bool,
    pub(super) opaque_ring_valid: bool,
    pub(super) prev_ring_packed: bool,
    pub(super) prev_ring_valid: bool,
    pub(super) hdr_copy_dirty: bool,
    pub(super) depth_copy_dirty: bool,
    /// Set at frame end with TAA on: the next depth sync swaps `depth_copy` into `depth_prev`.
    pub(super) depth_prev_swap_pending: bool,
    pub(super) local_lights_scratch: Vec<lighting_passes::PreparedLocalLight>,
    /// Ring for per-light parameter blocks, and the windows of the chunk being drawn.
    pub(super) local_light_ring: LazyCbRing,
    pub(super) local_light_windows: Vec<(CbWindow, Option<CbWindow>)>,
    /// Ring for directional-shadow caster matrices, and the chunks waiting for its upload.
    pub(super) shadow_caster_ring: LazyCbRing,
    pub(super) shadow_caster_draws: Vec<lighting_passes::ShadowCasterDraw>,
    /// Static-caster depth of each CSM cascade, created when the scene has animated casters.
    pub(super) dir_shadow_static: Option<lighting_passes::DirShadowStaticDepth>,
    /// Per-batch "has animated instances" mask for the dynamic CSM layer.
    pub(super) animated_batch_mask: Vec<bool>,
    /// Per-bake local-shadow caster list, kept for its allocations.
    pub(super) omni_casters: omni_shadow::CasterPrefilter,
    /// Per-frame evaluation of the animated instances, kept for its allocation.
    pub(super) anim_evals: Vec<crate::renderer::animation::InstanceAnimEval>,
    pub(super) visible_decal_batches: Vec<usize>,
    pub(super) visible_transparent_batches: Vec<usize>,
    pub(super) visible_lightshaft_batches: Vec<usize>,
    pub(super) visible_decal_cached: bool,
    pub(super) visible_transparent_cached: bool,
    pub(super) visible_lightshaft_cached: bool,
    pub(super) visible_material_scratch: batches::TransparentScratch,
    pub(super) water_order_scratch: Vec<(usize, f32)>,
    pub(super) water_visible: batches::WaterVisibleSet,
    pub(super) last_draw_calls: usize,
    pub(super) transparent_draws: usize,
    /// Bytes last uploaded to `cb_wetness`; the buffer is only remapped when they change.
    pub(super) last_wetness: Option<[u8; 32]>,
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
        let gtao_enabled =
            options.postfx.enable_gtao && options.postfx.gtao_quality != types::GtaoQuality::Off;
        let mut pbr_floats = [0.0f32; 20];
        pbr_floats[0] = elapsed_sec;
        pbr_floats[1] = previous_sec;
        // Retail `0x1402794CE`: `m_SubSurfaceSSAOMaskMaxRate` = 1.0 under GTAO, 0.0 otherwise.
        pbr_floats[2] = if gtao_enabled { 1.0 } else { 0.0 };
        update_dynamic_buffer(ctx, &self.cb_pbr_common, cast_slice(&pbr_floats))
    }

    pub(super) fn update_environment_buffers(
        &mut self,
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
            options.atmosphere.is_indoor,
            view,
            elapsed_sec,
        );
        update_dynamic_buffer(ctx, &self.cb_waving, &waving_bytes)?;
        let prev_waving = previous.unwrap_or(waving_bytes);
        update_dynamic_buffer(ctx, &self.cb_prev_waving, &prev_waving)?;
        let (wet_0, wet_1) = if options.atmosphere.enable_wet_surfaces {
            (eval_env.wetness_0, eval_env.wetness_1)
        } else {
            (0.0, 0.0)
        };
        let wetness_bytes = params::pack_wetness_param(wet_0, wet_1);
        // Wetness only changes with the environment (constant indoors), unlike the waving blocks.
        if self.last_wetness != Some(wetness_bytes) {
            update_dynamic_buffer(ctx, &self.cb_wetness, &wetness_bytes)?;
            self.last_wetness = Some(wetness_bytes);
        }
        Ok(waving_bytes)
    }

    pub(super) fn new(device: &ID3D11Device, draw_calls: usize) -> Result<Self> {
        let cb_offsetting = supports_cb_offsetting(device);
        let cb_instancing_ring = cb_offsetting
            .then(|| create_dynamic_cb(device, INSTANCE_RING_MAX_CONSTANTS * 16).ok())
            .flatten();
        let cb_prev_instancing_ring = cb_offsetting
            .then(|| create_dynamic_cb(device, PREV_INSTANCE_RING_MAX_CONSTANTS * 16).ok())
            .flatten();
        Ok(Self {
            cb_common: create_dynamic_cb(device, 64)?,
            cb_camera: create_dynamic_cb(device, 944)?,
            cb_instancing: create_dynamic_cb(device, 3168)?,
            cb_instancing_ring,
            cb_prev_instancing: create_dynamic_cb(device, 2112)?,
            cb_prev_instancing_ring,
            cb_pbr_common: create_dynamic_cb(device, 80)?,
            cb_wetness: create_dynamic_cb(device, 32)?,
            cb_waving: create_dynamic_cb(device, 48)?,
            cb_prev_waving: create_dynamic_cb(device, 48)?,
            cb_decal: create_dynamic_cb(device, 272)?,
            cb_dir_light: create_dynamic_cb(device, 400)?,
            cb_fake_specular: create_dynamic_cb(device, 96)?,
            cb_dir_shadow: create_dynamic_cb(device, 128)?,
            cb_csm_resolve: create_dynamic_cb(device, 224)?,
            cb_shadow_proj: create_dynamic_cb(device, 64)?,
            cb_omni_shadow: create_dynamic_cb(device, 672)?,
            cb_ambient_array: create_dynamic_cb(device, 12352)?,
            cb_ambient_single: create_dynamic_cb(device, 160)?,
            cb_ambient_extra_water: create_dynamic_cb(device, 64)?,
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
            opaque_cull_chunks: Vec::new(),
            visible_prepass_spans: Vec::with_capacity(256),
            visible_discard_spans: Vec::with_capacity(128),
            packed_prepass_chunks: Vec::with_capacity(256),
            packed_discard_chunks: Vec::with_capacity(128),
            packed_cpu_fallback: Vec::new(),
            opaque_ring_packed: false,
            opaque_ring_valid: false,
            prev_ring_packed: false,
            prev_ring_valid: false,
            hdr_copy_dirty: true,
            depth_copy_dirty: true,
            depth_prev_swap_pending: false,
            local_lights_scratch: Vec::with_capacity(64),
            local_light_ring: LazyCbRing::default(),
            local_light_windows: Vec::with_capacity(64),
            shadow_caster_ring: LazyCbRing::default(),
            shadow_caster_draws: Vec::with_capacity(256),
            dir_shadow_static: None,
            animated_batch_mask: Vec::new(),
            omni_casters: omni_shadow::CasterPrefilter::default(),
            anim_evals: Vec::new(),
            visible_decal_batches: Vec::with_capacity(32),
            visible_transparent_batches: Vec::with_capacity(64),
            visible_lightshaft_batches: Vec::with_capacity(16),
            visible_decal_cached: false,
            visible_transparent_cached: false,
            visible_lightshaft_cached: false,
            visible_material_scratch: batches::TransparentScratch::with_capacity(256),
            water_visible: batches::WaterVisibleSet::default(),
            water_order_scratch: Vec::with_capacity(16),
            last_draw_calls: draw_calls,
            transparent_draws: 0,
            last_wetness: None,
        })
    }
}
