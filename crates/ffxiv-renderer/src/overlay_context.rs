use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11RasterizerState, ID3D11RenderTargetView,
};

use crate::assets::light_clip::LightClipTable;
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::renderer::d3d_helpers::unbind_ps_srvs;
use crate::renderer::dynamic_scene::DynamicSceneRuntime;
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::PreparedBatch;
use crate::scene::{MdlQuickMeta, OwnerTag, SceneLight};

/// Read-only GPU batch geometry + per-instance world matrices for overlay silhouette passes.
pub struct OverlayBatchDraw {
    pub vb: ID3D11Buffer,
    pub ib: ID3D11Buffer,
    pub shadow_layout: ID3D11InputLayout,
    pub vb_strides: [u32; 3],
    pub vb_offsets: [u32; 3],
    pub mesh_start_index: u32,
    pub mesh_index_count: u32,
    pub two_sided: bool,
    pub worlds: Vec<Mat4>,
}

/// Scoped read/write D3D11 context lent by `Renderer::with_overlay_context` to external overlay
/// layers without exposing `Renderer`'s 5 internal sub-structs.
pub struct OverlayRenderContext<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub present_rtv: &'a ID3D11RenderTargetView,
    pub depth_dsv: &'a ID3D11DepthStencilView,
    pub ds_depth_read_only: &'a ID3D11DepthStencilState,
    pub ds_disabled: &'a ID3D11DepthStencilState,
    pub bs_opaque: &'a ID3D11BlendState,
    pub bs_alpha: &'a ID3D11BlendState,
    pub rs_cull_none: &'a ID3D11RasterizerState,
    pub shaders: &'a mut ShaderCache,
    pub cb_shadow_proj: &'a ID3D11Buffer,
    pub cb_instancing: &'a ID3D11Buffer,
    pub instance_scratch: &'a mut [f32],
    pub scene_lights: &'a [SceneLight],
    pub light_alive: &'a [bool],
    pub width: u32,
    pub height: u32,
    pub view: Mat4,
    pub proj_unjittered: Mat4,
    pub proj_jittered: Mat4,
    pub vp_unjittered: Mat4,
    pub light_dir: Vec3,
    pub viewport: D3D11_VIEWPORT,
    pub anim_motion_epoch: u64,
    batches: &'a [PreparedBatch],
    dynamic_scene: &'a mut DynamicSceneRuntime,
}

impl<'a> OverlayRenderContext<'a> {
    pub fn owner_world_aabb(&self, owner: OwnerTag) -> Option<(Vec3, Vec3)> {
        self.dynamic_scene
            .index
            .handles
            .get(&owner)
            .filter(|h| h.has_valid_bounds())
            .map(|h| h.world_aabb)
    }

    pub fn owner_obb(&self, owner: OwnerTag) -> Option<(Mat4, Vec3, Vec3)> {
        let handle = self.dynamic_scene.index.handles.get(&owner)?;
        if handle.has_valid_local_bounds() {
            Some((handle.owner_world, handle.local_aabb.0, handle.local_aabb.1))
        } else if handle.has_valid_bounds() {
            Some((Mat4::IDENTITY, handle.world_aabb.0, handle.world_aabb.1))
        } else {
            None
        }
    }

    pub fn owner_is_hidden(&self, owner: OwnerTag) -> bool {
        self.dynamic_scene
            .index
            .handles
            .get(&owner)
            .is_some_and(|h| h.editor_hidden)
    }

    pub fn for_each_placeholder_owner(&self, mut emit: impl FnMut(OwnerTag, Mat4, (Vec3, Vec3))) {
        for (&owner, handle) in &self.dynamic_scene.index.handles {
            if !handle.is_placeholder() || handle.editor_hidden {
                continue;
            }
            emit(owner, handle.owner_world, handle.world_aabb);
        }
    }

    pub fn collect_owner_outline_draws(&self, owners: &[OwnerTag]) -> Vec<OverlayBatchDraw> {
        if owners.is_empty() {
            return Vec::new();
        }
        let mut grouped: BTreeMap<usize, Vec<Mat4>> = BTreeMap::new();
        for &owner in owners {
            let Some(handle) = self.dynamic_scene.index.handles.get(&owner) else {
                continue;
            };
            if handle.editor_hidden {
                continue;
            }
            for iref in &handle.instances {
                let Some(batch) = self.batches.get(iref.batch_idx) else {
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
                grouped.entry(iref.batch_idx).or_default().push(inst.world);
            }
        }
        grouped
            .into_iter()
            .map(|(bi, worlds)| {
                let batch = &self.batches[bi];
                OverlayBatchDraw {
                    vb: batch.vb.clone(),
                    ib: batch.ib.clone(),
                    shadow_layout: batch.shadow_layout.clone(),
                    vb_strides: batch.vb_strides,
                    vb_offsets: batch.vb_offsets,
                    mesh_start_index: batch.mesh_start_index,
                    mesh_index_count: batch.mesh_index_count,
                    two_sided: batch.two_sided,
                    worlds,
                }
            })
            .collect()
    }

    pub fn gpu_and_scene_caches_mut(
        &mut self,
    ) -> (
        &ID3D11Device,
        &ID3D11DeviceContext,
        &mut GpuCache,
        &mut ShaderCache,
        &LightClipTable,
        &mut HashMap<String, MdlQuickMeta>,
    ) {
        (
            self.device,
            self.ctx,
            &mut self.dynamic_scene.gpu,
            self.shaders,
            &self.dynamic_scene.light_clips,
            &mut self.dynamic_scene.mdl_meta_cache,
        )
    }
}

impl Renderer {
    /// Runs an external overlay pass against the live present target and Reverse-Z depth buffer,
    /// restoring PS SRVs, render target, blend, and depth-stencil state on exit.
    pub fn with_overlay_context<R>(
        &mut self,
        camera: &Camera,
        f: impl FnOnce(&mut OverlayRenderContext<'_>) -> Result<R>,
    ) -> Result<Option<R>> {
        if self.scene_gpu.dynamic_scene.is_none() {
            return Ok(None);
        }
        let width = self.gpu.targets.width;
        let height = self.gpu.targets.height;
        let aspect = (width as f32) / (height as f32).max(1.0);
        let view = camera.view_matrix();
        let proj_unjittered = camera.projection_matrix(aspect);
        let proj_jittered = camera.projection_matrix_jittered(aspect, self.history.last_jitter());
        let viewport = self.gpu.bind_full_viewport();
        let light_dir = (-camera.forward() + Vec3::new(0.35, 0.80, 0.25)).normalize_or(Vec3::Y);

        let result = {
            let dynamic_scene = self
                .scene_gpu
                .dynamic_scene
                .as_mut()
                .expect("dynamic_scene checked above");
            let mut overlay_ctx = OverlayRenderContext {
                device: &self.gpu.device,
                ctx: &self.gpu.ctx,
                present_rtv: &self.gpu.targets.present_rtv,
                depth_dsv: &self.gpu.targets.depth_dsv,
                ds_depth_read_only: &self.states.ds_depth_read_only,
                ds_disabled: &self.states.ds_disabled,
                bs_opaque: &self.states.bs_opaque,
                bs_alpha: &self.states.bs_alpha,
                rs_cull_none: &self.states.raster.cull_none,
                shaders: &mut self.shaders,
                cb_shadow_proj: &self.scratch.cb_shadow_proj,
                cb_instancing: &self.scratch.cb_instancing,
                instance_scratch: &mut self.scratch.instance_scratch,
                scene_lights: &self.scene_gpu.scene_lights,
                light_alive: &self.scene_gpu.light_alive,
                width,
                height,
                view,
                proj_unjittered,
                proj_jittered,
                vp_unjittered: proj_unjittered * view,
                light_dir,
                viewport,
                anim_motion_epoch: self.scene_gpu.anim_motion_epoch,
                batches: &self.scene_gpu.batches,
                dynamic_scene,
            };
            f(&mut overlay_ctx)
        };

        unbind_ps_srvs(&self.gpu.ctx);
        // SAFETY: Restoring present_rtv without DSV and clearing blend/DS leaves a clean state for egui.
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.gpu.targets.present_rtv.clone())]), None);
            self.gpu.ctx.OMSetBlendState(None, None, 0xFFFF_FFFF);
            self.gpu.ctx.OMSetDepthStencilState(None, 0);
        }
        result.map(Some)
    }
}
