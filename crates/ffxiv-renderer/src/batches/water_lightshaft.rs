use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::bind_cache::{
    InstancingBindings, PipelineBindCache, PsResourceBindings, bind_vertex_buffers_raw,
    with_raw_com_slice,
};
use super::instance_pack::{
    InstancePackCtx, collect_filtered_indices, fill_instance_chunk, pack_lightshaft_instance_rows,
};
use super::transparent_sort::MAX_INSTANCES_PER_DRAW;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::Renderer;
use crate::renderer::culling::{Frustum, dist_sq_point_to_aabb};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::gpu_cache::{CbRole, SysTexRole, VsSrvRole};
use crate::renderer::params::pack_caustics_material_param;
use crate::renderer::ssr::pack_water_instance_matrix;
use crate::renderer::types::{PreparedBatch, RenderOptions};

/// Per-frame culling result for water batches. The water surface, both Bank 1 subpasses, SSR
/// reflection geometry and caustics geometry all read it instead of re-culling every water instance
/// (up to six times per frame).
#[derive(Default)]
pub(crate) struct WaterVisibleSet {
    /// `(batch_idx, start, len)` ranges into `pool`, ascending by batch, non-empty only.
    spans: Vec<(usize, usize, usize)>,
    pool: Vec<usize>,
    /// Hi-Z generation the set was built against; `None` until built this frame.
    hiz_generation: Option<u64>,
}

impl WaterVisibleSet {
    pub(crate) fn invalidate(&mut self) {
        self.hiz_generation = None;
    }

    fn instances(&self, batch_idx: usize) -> &[usize] {
        self.spans
            .binary_search_by_key(&batch_idx, |&(b, _, _)| b)
            .map_or(&[], |i| {
                let (_, start, len) = self.spans[i];
                &self.pool[start..start + len]
            })
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &[usize])> + '_ {
        self.spans
            .iter()
            .map(|&(batch_idx, start, len)| (batch_idx, &self.pool[start..start + len]))
    }
}

pub(crate) struct WaterSsrDrawArgs<'a> {
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) cb_water_inst: &'a ID3D11Buffer,
    pub(crate) batches: &'a [PreparedBatch],
    pub(crate) visible: &'a WaterVisibleSet,
    pub(crate) rs_cull_back: &'a ID3D11RasterizerState,
    pub(crate) rs_cull_none: &'a ID3D11RasterizerState,
    pub(crate) view: Mat4,
}

fn draw_water_geom_instances(
    ctx: &ID3D11DeviceContext,
    cb_inst: &ID3D11Buffer,
    view: Mat4,
    batch: &PreparedBatch,
    active_indices: &[usize],
) -> Result<usize> {
    let mut draws = 0usize;
    for &inst_idx in active_indices {
        let bytes = pack_water_instance_matrix(view, batch.instances[inst_idx].world);
        update_dynamic_buffer(ctx, cb_inst, &bytes)?;
        // SAFETY: The per-instance water matrix has been uploaded to the instance CB and the draw
        // uses the range of the currently bound u16 mesh index buffer.
        unsafe {
            ctx.DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
        }
        draws += 1;
    }
    Ok(draws)
}

pub(crate) fn draw_water_ssr_geometry(args: &mut WaterSsrDrawArgs<'_>) -> Result<()> {
    let mut cb_bound = false;
    for (batch_idx, active_indices) in args.visible.iter() {
        let batch = &args.batches[batch_idx];
        let Some(layout) = batch.water_refl_layout.as_ref() else {
            continue;
        };
        let rs = if batch.two_sided {
            args.rs_cull_none
        } else {
            args.rs_cull_back
        };
        // SAFETY: The reflection input layout matches the mesh; the retained u16 index buffer and
        // live water instance CB cover all subsequent draws in this batch.
        unsafe {
            args.ctx.RSSetState(rs);
            args.ctx.IASetInputLayout(layout);
            args.ctx
                .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            if !cb_bound {
                let raws = [args.cb_water_inst.as_raw()];
                with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
                    args.ctx.VSSetConstantBuffers(2, Some(bufs));
                });
                cb_bound = true;
            }
        }
        bind_vertex_buffers_raw(args.ctx, &batch.vb, &batch.vb_strides, &batch.vb_offsets);
        draw_water_geom_instances(
            args.ctx,
            args.cb_water_inst,
            args.view,
            batch,
            active_indices,
        )?;
    }
    Ok(())
}

pub(crate) struct WaterCausticsDrawArgs<'a> {
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) cb_inst: &'a ID3D11Buffer,
    pub(crate) cb_mat: Option<&'a ID3D11Buffer>,
    pub(crate) batches: &'a [PreparedBatch],
    pub(crate) visible: &'a WaterVisibleSet,
    pub(crate) view: Mat4,
}

pub(crate) fn draw_water_caustics_geometry(args: &mut WaterCausticsDrawArgs<'_>) -> Result<usize> {
    let mut draws = 0usize;
    for (batch_idx, active_indices) in args.visible.iter() {
        let batch = &args.batches[batch_idx];
        let Some(layout) = batch.water_caustics_layout.as_ref() else {
            continue;
        };
        if let Some(mat_cb) = args.cb_mat {
            let mat_bytes =
                pack_caustics_material_param(batch.caustics_refract_rgb, 0.0085, 0.0045);
            update_dynamic_buffer(args.ctx, mat_cb, &mat_bytes)?;
        }
        // SAFETY: The caustics layout and retained u16 index buffer match this water mesh.
        unsafe {
            args.ctx.IASetInputLayout(layout);
            args.ctx
                .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
        }
        bind_vertex_buffers_raw(args.ctx, &batch.vb, &batch.vb_strides, &batch.vb_offsets);
        draws +=
            draw_water_geom_instances(args.ctx, args.cb_inst, args.view, batch, active_indices)?;
    }
    Ok(draws)
}

struct PassStageView<'a> {
    layout: &'a ID3D11InputLayout,
    vs: &'a ID3D11VertexShader,
    ps: &'a ID3D11PixelShader,
    vs_cbs: &'a [(u32, CbRole)],
    ps_cbs: &'a [(u32, CbRole)],
    vs_sys_srvs: &'a [(u32, VsSrvRole)],
    ps_srvs: &'a [Option<ID3D11ShaderResourceView>; 16],
    ps_samplers: &'a [Option<ID3D11SamplerState>; 16],
    max_srv_slot: u32,
    max_sampler_slot: u32,
    sys_tex_slots: &'a [(u32, SysTexRole)],
    sys_sampler_slots: &'a [(u32, SysTexRole)],
}

macro_rules! pass_stage_view {
    ($s:expr) => {
        PassStageView {
            layout: &$s.layout,
            vs: &$s.vs,
            ps: &$s.ps,
            vs_cbs: &$s.vs_cbs,
            ps_cbs: &$s.ps_cbs,
            vs_sys_srvs: &$s.vs_sys_srvs,
            ps_srvs: &$s.ps_srvs,
            ps_samplers: &$s.ps_samplers,
            max_srv_slot: $s.max_srv_slot,
            max_sampler_slot: $s.max_sampler_slot,
            sys_tex_slots: &$s.sys_tex_slots,
            sys_sampler_slots: &$s.sys_sampler_slots,
        }
    };
}

fn frame_pack_ctx(frame: &FrameInputs<'_>) -> InstancePackCtx {
    InstancePackCtx {
        view: frame.view,
        cam_pos: frame.camera.pos,
        level_scale: frame.level_scale,
        sky_vis: frame.sky_vis,
        enable_housing_ssao: frame.options.postfx.enable_housing_ssao,
        elapsed_sec: frame.elapsed_sec,
    }
}

impl Renderer {
    /// Culls every water batch once per frame (rebuilt if the Hi-Z pyramid changes mid-frame).
    pub(crate) fn ensure_water_visible(&mut self, frame: &FrameInputs<'_>) {
        let generation = self.scene_gpu.hiz.generation();
        if self.scratch.water_visible.hiz_generation == Some(generation) {
            return;
        }
        let buckets = self.scratch.batch_buckets.get_or_init(|| {
            crate::renderer::scene_gpu::BatchBuckets::from_batches(&self.scene_gpu.batches)
        });
        let set = &mut self.scratch.water_visible;
        set.spans.clear();
        set.pool.clear();
        for &batch_idx in &buckets.water {
            collect_filtered_indices(
                &self.scene_gpu.batches[batch_idx],
                frame.frustum,
                &self.scene_gpu.hiz,
                frame.camera.pos,
                frame.use_hiz,
                frame.options.scene.show_furniture,
                &mut self.scratch.active_indices_scratch,
            );
            if self.scratch.active_indices_scratch.is_empty() {
                continue;
            }
            let start = set.pool.len();
            set.pool
                .extend_from_slice(&self.scratch.active_indices_scratch);
            set.spans
                .push((batch_idx, start, self.scratch.active_indices_scratch.len()));
        }
        set.hiz_generation = Some(generation);
    }

    /// Loads a water batch's visible instances into `active_indices_scratch`.
    fn load_water_active_indices(&mut self, batch_idx: usize, frame: &FrameInputs<'_>) -> usize {
        self.ensure_water_visible(frame);
        let scratch = &mut self.scratch;
        scratch.active_indices_scratch.clear();
        scratch
            .active_indices_scratch
            .extend_from_slice(scratch.water_visible.instances(batch_idx));
        scratch.active_indices_scratch.len()
    }

    fn collect_batch_active_indices(
        &mut self,
        batch_idx: usize,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
    ) -> usize {
        let batch = &self.scene_gpu.batches[batch_idx];
        collect_filtered_indices(
            batch,
            frustum,
            &self.scene_gpu.hiz,
            cam_pos,
            use_hiz,
            show_furniture,
            &mut self.scratch.active_indices_scratch,
        );
        self.scratch.active_indices_scratch.len()
    }
    fn bind_pass_stage_cached(
        &self,
        batch: &PreparedBatch,
        stage: PassStageView<'_>,
        rs: &ID3D11RasterizerState,
        include_sys_ps: bool,
        cache: &mut PipelineBindCache,
    ) {
        self.bind_pipeline_geometry_and_shaders(
            batch,
            rs,
            stage.layout,
            stage.vs,
            Some(stage.ps),
            cache,
        );
        self.bind_cb_list_cached(
            batch,
            stage.vs_cbs,
            Some(stage.ps_cbs),
            InstancingBindings::default(),
            cache,
        );
        self.bind_vs_sys_srvs_cached(stage.vs_sys_srvs, cache);
        self.bind_ps_resources_cached(
            &PsResourceBindings {
                base_srvs: stage.ps_srvs,
                base_samps: stage.ps_samplers,
                max_srv: stage.max_srv_slot,
                max_samp: stage.max_sampler_slot,
                sys_tex_slots: if include_sys_ps {
                    stage.sys_tex_slots
                } else {
                    &[]
                },
                sys_sampler_slots: if include_sys_ps {
                    stage.sys_sampler_slots
                } else {
                    &[]
                },
            },
            cache,
        );
    }

    fn bind_water_pass_state(
        &self,
        batch: &PreparedBatch,
        options: RenderOptions,
        use_water_rlr: bool,
        cache: &mut PipelineBindCache,
    ) -> bool {
        let rs = if options.scene.debug_mode == 7 {
            &self.states.raster.wireframe
        } else if batch.two_sided {
            &self.states.raster.cull_none
        } else {
            &self.states.raster.cull_back
        };
        let stage = if use_water_rlr && let Some(sub) = batch.water_rlr.as_ref() {
            pass_stage_view!(sub)
        } else {
            pass_stage_view!(batch)
        };
        let uses_single_inst = stage
            .vs_cbs
            .iter()
            .any(|&(_, role)| role == CbRole::LightShaftInst);
        self.bind_pass_stage_cached(batch, stage, rs, true, cache);
        uses_single_inst
    }

    fn draw_water_single_inst_active(
        &mut self,
        batch_idx: usize,
        active_len: usize,
        view: Mat4,
    ) -> Result<usize> {
        let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
        let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
        let mut draws = 0usize;
        for si in 0..active_len {
            let inst_idx = self.scratch.active_indices_scratch[si];
            let inst_world = self.scene_gpu.batches[batch_idx].instances[inst_idx].world;
            let mv_t = (view * inst_world).transpose();
            let mut rows = [[0.0f32; 4]; 10];
            rows[0] = mv_t.x_axis.to_array();
            rows[1] = mv_t.y_axis.to_array();
            rows[2] = mv_t.z_axis.to_array();
            rows[3] = [1.0, 1.0, 1.0, 1.0];
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_lightshaft_inst,
                cast_slice(&rows),
            )?;
            // SAFETY: The single-instance water shader has the current mesh transform
            // uploaded and uses the range of its bound index buffer.
            unsafe {
                self.gpu
                    .ctx
                    .DrawIndexed(mesh_index_count, mesh_start_index, 0);
            }
            draws += 1;
        }
        Ok(draws)
    }

    fn draw_water_chunked_instances(
        &mut self,
        batch_idx: usize,
        active_len: usize,
        pack_ctx: &InstancePackCtx,
    ) -> Result<usize> {
        let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
        let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
        let mut draws = 0usize;
        let mut off = 0usize;
        while off < active_len {
            let count = (active_len - off).min(MAX_INSTANCES_PER_DRAW);
            let floats = fill_instance_chunk(
                &self.scratch.active_indices_scratch[off..off + count],
                &self.scene_gpu.batches[batch_idx].instances,
                &mut self.scratch.instance_scratch,
                pack_ctx,
            );
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_instancing,
                cast_slice(&self.scratch.instance_scratch[..floats]),
            )?;
            // SAFETY: This water draw uses at most 33 visible transforms written into
            // the current instancing buffer.
            unsafe {
                self.gpu.ctx.DrawIndexedInstanced(
                    mesh_index_count,
                    count as u32,
                    mesh_start_index,
                    0,
                    0,
                );
            }
            draws += 1;
            off += count;
        }
        Ok(draws)
    }

    pub(crate) fn draw_water_batches(
        &mut self,
        frame: &FrameInputs<'_>,
        use_water_rlr: bool,
    ) -> Result<usize> {
        let FrameInputs {
            camera,
            view,
            options,
            ..
        } = *frame;
        let cam_pos = camera.pos;
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        self.scratch.water_order_scratch.clear();
        {
            let buckets = self.scratch.batch_buckets.get_or_init(|| {
                crate::renderer::scene_gpu::BatchBuckets::from_batches(&self.scene_gpu.batches)
            });
            for &i in &buckets.water {
                let b = &self.scene_gpu.batches[i];
                let c = 0.5 * (b.batch_aabb_min + b.batch_aabb_max);
                self.scratch
                    .water_order_scratch
                    .push((i, c.distance_squared(cam_pos)));
            }
        }
        self.scratch
            .water_order_scratch
            .sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let pack_ctx = frame_pack_ctx(frame);
        let occ_slot = self.scratch.water_occ.begin_probe(&self.gpu.ctx);
        let order_len = self.scratch.water_order_scratch.len();
        let draw_result: Result<()> = (|| {
            for oi in 0..order_len {
                let batch_idx = self.scratch.water_order_scratch[oi].0;
                let active_len = self.load_water_active_indices(batch_idx, frame);
                if active_len == 0 {
                    continue;
                }
                if active_len > 1 {
                    let instances = &self.scene_gpu.batches[batch_idx].instances;
                    self.scratch.active_indices_scratch.sort_by(|&a, &b| {
                        let da = dist_sq_point_to_aabb(
                            cam_pos,
                            instances[a].aabb_min,
                            instances[a].aabb_max,
                        );
                        let db = dist_sq_point_to_aabb(
                            cam_pos,
                            instances[b].aabb_min,
                            instances[b].aabb_max,
                        );
                        db.total_cmp(&da)
                    });
                }

                let uses_single_inst = self.bind_water_pass_state(
                    &self.scene_gpu.batches[batch_idx],
                    options,
                    use_water_rlr,
                    &mut cache,
                );
                if uses_single_inst {
                    draws += self.draw_water_single_inst_active(batch_idx, active_len, view)?;
                } else {
                    draws += self.draw_water_chunked_instances(batch_idx, active_len, &pack_ctx)?;
                }
            }
            Ok(())
        })();
        if let Some(slot) = occ_slot {
            self.scratch.water_occ.end_probe(
                &self.gpu.ctx,
                slot,
                self.scene_gpu.anim_motion_epoch,
                draws > 0 && draw_result.is_ok(),
            );
        }
        draw_result?;
        Ok(draws)
    }

    pub(crate) fn draw_water_subpass_batches(
        &mut self,
        is_light_semi: bool,
        frame: &FrameInputs<'_>,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let pack_ctx = frame_pack_ctx(frame);
        let bucket_len = {
            let buckets = self.scratch.buckets(&self.scene_gpu.batches);
            if is_light_semi {
                buckets.water_light_semi.len()
            } else {
                buckets.water_g_semi.len()
            }
        };
        for bi in 0..bucket_len {
            let batch_idx = {
                let buckets = self.scratch.buckets(&self.scene_gpu.batches);
                if is_light_semi {
                    buckets.water_light_semi[bi]
                } else {
                    buckets.water_g_semi[bi]
                }
            };
            let active_len = self.load_water_active_indices(batch_idx, frame);
            if active_len == 0 {
                continue;
            }
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                let sub = if is_light_semi {
                    batch.water_light_semi.as_ref().unwrap()
                } else {
                    batch.water_g_semi.as_ref().unwrap()
                };
                let rs = if frame.options.scene.debug_mode == 7 {
                    &self.states.raster.wireframe
                } else if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                self.bind_pass_stage_cached(batch, pass_stage_view!(sub), rs, true, &mut cache);
            }

            draws += self.draw_water_chunked_instances(batch_idx, active_len, &pack_ctx)?;
        }
        Ok(draws)
    }

    pub(crate) fn draw_lightshaft_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let use_cached = self.scratch.visible_lightshaft_cached;
        let bucket_len = if use_cached {
            self.scratch.visible_lightshaft_batches.len()
        } else {
            self.scratch
                .buckets(&self.scene_gpu.batches)
                .lightshaft
                .len()
        };
        for bi in 0..bucket_len {
            let batch_idx = if use_cached {
                self.scratch.visible_lightshaft_batches[bi]
            } else {
                self.scratch.buckets(&self.scene_gpu.batches).lightshaft[bi]
            };
            let active_len = self.collect_batch_active_indices(
                batch_idx,
                frustum,
                cam_pos,
                use_hiz,
                show_furniture,
            );
            if active_len == 0 {
                continue;
            }
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                // Shaft mesh honors material `two_sided` (`0x1402AF040`).
                let rs = if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                self.bind_pass_stage_cached(batch, pass_stage_view!(batch), rs, false, &mut cache);
            }
            let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let batch = &self.scene_gpu.batches[batch_idx];
                let instance = &batch.instances[inst_idx];
                let emitter = instance
                    .shaft_light
                    .and_then(|index| self.scene_gpu.scene_lights.get(index));
                let Some((beam_dir, shaft_rgb)) = crate::renderer::lightshaft::shaft_lighting(
                    batch.directional_shaft,
                    emitter,
                    eval_env,
                ) else {
                    continue;
                };
                let inst_world = instance.world;
                let ls_param = crate::renderer::lightshaft::pack_lightshaft_param(
                    beam_dir,
                    shaft_rgb,
                    elapsed_sec,
                );
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_param,
                    cast_slice(&ls_param),
                )?;

                let rows =
                    pack_lightshaft_instance_rows(inst_world, cam_pos, instance.clip_distance);
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_inst,
                    cast_slice(&rows),
                )?;
                // SAFETY: The shaft instance constants have been uploaded and the draw uses the
                // bound shaft mesh's start index and count.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
