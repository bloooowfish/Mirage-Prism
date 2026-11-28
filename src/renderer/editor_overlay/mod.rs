pub(crate) mod ghost;
pub(crate) mod grid;
pub(crate) mod light_helpers;
pub(crate) mod outline;
pub(crate) mod primitives;

use std::collections::BTreeMap;

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{D3D11_VIEWPORT, ID3D11Device};

use crate::assets::GameAssets;
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::renderer::d3d_helpers::unbind_ps_srvs;
use crate::renderer::editor_overlay::ghost::{GhostPass, GhostResolveCtx};
use crate::renderer::editor_overlay::grid::GridPass;
use crate::renderer::editor_overlay::light_helpers::emit_light_helpers;
use crate::renderer::editor_overlay::outline::{
    OutlineBatchDraw, OutlineDrawCtx, OutlinePass, emit_colored_brackets, emit_hover_brackets,
};
use crate::renderer::editor_overlay::primitives::{PrimitiveBatcher, PrimitivesPipeline};
use crate::renderer::live_edit::LiveEditRuntime;
use crate::renderer::types::PreparedBatch;
use crate::scene::ids::{SceneOwner, ZoneScope};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GhostVisualStatus {
    #[default]
    Valid,
    OverLimit,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostPreviewSpec {
    pub catalog_id: u16,
    pub scope: ZoneScope,
    pub world: Mat4,
    pub status: GhostVisualStatus,
    pub overlay_existing: bool,
}

const VALIDATION_ERROR_BRACKET_COLOR: [u8; 4] = [238, 78, 78, 235];
const PLACEHOLDER_WIRE_COLOR: [u8; 4] = [245, 166, 35, 235];
const PLACEHOLDER_WIRE_SELECTED_COLOR: [u8; 4] = [255, 224, 130, 255];
const PLACEHOLDER_FILL_COLOR: [u8; 4] = [245, 166, 35, 42];
const PLACEHOLDER_FILL_SELECTED_COLOR: [u8; 4] = [255, 210, 96, 68];

fn emit_missing_placeholders(
    renderer: &Renderer,
    frame: &EditorOverlayFrame,
    batcher: &mut PrimitiveBatcher,
) {
    if !frame.show_furniture {
        return;
    }
    let Some(rt) = renderer.scene_gpu.live_edit.as_ref() else {
        return;
    };
    let bmin = crate::scene::PLACEHOLDER_LOCAL_MIN;
    let bmax = crate::scene::PLACEHOLDER_LOCAL_MAX;
    let local_corners = [
        Vec3::new(bmin.x, bmin.y, bmin.z),
        Vec3::new(bmin.x, bmin.y, bmax.z),
        Vec3::new(bmin.x, bmax.y, bmin.z),
        Vec3::new(bmin.x, bmax.y, bmax.z),
        Vec3::new(bmax.x, bmin.y, bmin.z),
        Vec3::new(bmax.x, bmin.y, bmax.z),
        Vec3::new(bmax.x, bmax.y, bmin.z),
        Vec3::new(bmax.x, bmax.y, bmax.z),
    ];
    for (&owner, handle) in &rt.index.handles {
        if !handle.is_placeholder || handle.editor_hidden {
            continue;
        }
        let selected = frame.selected_owners.contains(&owner);
        let wire_color = if selected {
            PLACEHOLDER_WIRE_SELECTED_COLOR
        } else {
            PLACEHOLDER_WIRE_COLOR
        };
        let fill_color = if selected {
            PLACEHOLDER_FILL_SELECTED_COLOR
        } else {
            PLACEHOLDER_FILL_COLOR
        };
        let c = local_corners.map(|p| handle.owner_world.transform_point3(p));
        batcher.push_quad_unlit(c[0], c[1], c[5], c[4], fill_color);
        batcher.push_quad_unlit(c[2], c[6], c[7], c[3], fill_color);
        batcher.push_quad_unlit(c[0], c[4], c[6], c[2], fill_color);
        batcher.push_quad_unlit(c[1], c[3], c[7], c[5], fill_color);
        batcher.push_quad_unlit(c[0], c[2], c[3], c[1], fill_color);
        batcher.push_quad_unlit(c[4], c[5], c[7], c[6], fill_color);
        batcher.push_wire_box(&c, wire_color);
        batcher.push_line(c[2], c[7], wire_color);
        batcher.push_line(c[3], c[6], wire_color);
        batcher.push_line(c[1], c[7], wire_color);
        batcher.push_line(c[3], c[5], wire_color);
    }
}

#[derive(Clone, Debug)]
pub struct EditorOverlayFrame {
    pub active: bool,
    pub show_furniture: bool,
    pub selected_owners: Vec<SceneOwner>,
    pub hovered_owner: Option<SceneOwner>,
    pub error_owners: Vec<SceneOwner>,
    pub grid_y: Option<f32>,
    pub grid_step: f32,
    pub ghosts: Vec<GhostPreviewSpec>,
    pub show_light_helpers: bool,
    pub marquee_rect_px: Option<([f32; 2], [f32; 2])>,
}

impl Default for EditorOverlayFrame {
    fn default() -> Self {
        Self {
            active: false,
            show_furniture: true,
            selected_owners: Vec::new(),
            hovered_owner: None,
            error_owners: Vec::new(),
            grid_y: None,
            grid_step: 0.25,
            ghosts: Vec::new(),
            show_light_helpers: false,
            marquee_rect_px: None,
        }
    }
}

pub(crate) struct EditorOverlayRenderer {
    pub(crate) primitives: PrimitivesPipeline,
    pub(crate) grid: GridPass,
    pub(crate) outline: OutlinePass,
    pub(crate) ghost: GhostPass,
    pub(crate) depth_batcher: PrimitiveBatcher,
    pub(crate) top_batcher: PrimitiveBatcher,
    pub(crate) marquee_batcher: PrimitiveBatcher,
}

impl EditorOverlayRenderer {
    pub(crate) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            primitives: PrimitivesPipeline::new(device)?,
            grid: GridPass::new(device)?,
            outline: OutlinePass::new(device, width, height)?,
            ghost: GhostPass::new(device)?,
            depth_batcher: PrimitiveBatcher::default(),
            top_batcher: PrimitiveBatcher::default(),
            marquee_batcher: PrimitiveBatcher::default(),
        })
    }

    pub(crate) fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.outline.resize(device, width, height)
    }
}

pub(crate) fn emit_marquee_ndc(
    batcher: &mut PrimitiveBatcher,
    p0: [f32; 2],
    p1: [f32; 2],
    width: f32,
    height: f32,
) {
    if width <= 1.0 || height <= 1.0 {
        return;
    }
    let min_x = p0[0].min(p1[0]);
    let max_x = p0[0].max(p1[0]);
    let min_y = p0[1].min(p1[1]);
    let max_y = p0[1].max(p1[1]);
    if (max_x - min_x) < 1.0 || (max_y - min_y) < 1.0 {
        return;
    }
    let x0 = (min_x / width) * 2.0 - 1.0;
    let x1 = (max_x / width) * 2.0 - 1.0;
    let y0 = 1.0 - (min_y / height) * 2.0;
    let y1 = 1.0 - (max_y / height) * 2.0;

    let tl = Vec3::new(x0, y0, 0.5);
    let tr = Vec3::new(x1, y0, 0.5);
    let br = Vec3::new(x1, y1, 0.5);
    let bl = Vec3::new(x0, y1, 0.5);

    batcher.push_quad_unlit(tl, tr, br, bl, [78, 178, 255, 48]);
    let border = [120, 212, 255, 225];
    batcher.push_line(tl, tr, border);
    batcher.push_line(tr, br, border);
    batcher.push_line(br, bl, border);
    batcher.push_line(bl, tl, border);
}

fn gather_selected_batch_worlds(
    selected_owners: &[SceneOwner],
    handles: &std::collections::HashMap<
        SceneOwner,
        crate::renderer::live_edit::handles::ObjectGpuHandle,
    >,
    batches: &[PreparedBatch],
) -> Vec<(usize, Vec<Mat4>)> {
    if selected_owners.is_empty() {
        return Vec::new();
    }
    let mut grouped: BTreeMap<usize, Vec<Mat4>> = BTreeMap::new();
    for owner in selected_owners {
        let Some(handle) = handles.get(owner) else {
            continue;
        };
        if handle.editor_hidden {
            continue;
        }
        for iref in &handle.instances {
            let Some(batch) = batches.get(iref.batch_idx) else {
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
    grouped.into_iter().collect()
}

struct OverlayViewMatrices {
    width: f32,
    height: f32,
    view: Mat4,
    proj_unjittered: Mat4,
    proj_jittered: Mat4,
    vp_unjittered: Mat4,
    light_dir: Vec3,
    viewport: D3D11_VIEWPORT,
}

fn compute_view_matrices(renderer: &Renderer, camera: &Camera) -> OverlayViewMatrices {
    let width = renderer.gpu.targets.width as f32;
    let height = renderer.gpu.targets.height as f32;
    let aspect = width / height.max(1.0);
    let view = camera.view_matrix();
    let proj_unjittered = camera.projection_matrix(aspect);
    let proj_jittered = camera.projection_matrix_jittered(aspect, renderer.history.last_jitter());
    let viewport = renderer.gpu.bind_full_viewport();
    let light_dir = (-camera.forward() + Vec3::new(0.35, 0.80, 0.25)).normalize_or(Vec3::Y);
    OverlayViewMatrices {
        width,
        height,
        view,
        proj_unjittered,
        proj_jittered,
        vp_unjittered: proj_unjittered * view,
        light_dir,
        viewport,
    }
}

fn emit_validation_brackets(
    renderer: &Renderer,
    frame: &EditorOverlayFrame,
    batcher: &mut PrimitiveBatcher,
) {
    if frame.error_owners.is_empty() {
        return;
    }
    let Some(rt) = renderer.scene_gpu.live_edit.as_ref() else {
        return;
    };
    let mut push_group = |owners: &[SceneOwner], color: [u8; 4]| {
        for &owner in owners {
            if frame.selected_owners.contains(&owner) {
                continue;
            }
            if rt
                .index
                .handles
                .get(&owner)
                .is_some_and(|h| h.editor_hidden)
            {
                continue;
            }
            let Some((bmin, bmax)) = renderer.owner_world_aabb(owner) else {
                continue;
            };
            if (bmax - bmin).length_squared() <= 1e-8 {
                continue;
            }
            emit_colored_brackets(batcher, bmin, bmax, color);
        }
    };
    push_group(&frame.error_owners, VALIDATION_ERROR_BRACKET_COLOR);
}

fn render_primitive_layers(
    renderer: &Renderer,
    overlay: &mut EditorOverlayRenderer,
    vm: &OverlayViewMatrices,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    let device = &renderer.gpu.device;
    let ctx = &renderer.gpu.ctx;
    let present_rtv = &renderer.gpu.targets.present_rtv;
    let depth_dsv = &renderer.gpu.targets.depth_dsv;
    let states = &renderer.states;

    if !overlay.depth_batcher.is_empty() {
        // SAFETY: Render targets and depth-read-only states belong to this device for depth-tested lines/markers.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), Some(depth_dsv));
            ctx.OMSetDepthStencilState(&states.ds_depth_read_only, 0);
            ctx.OMSetBlendState(&states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&states.raster.cull_none);
        }
        overlay.primitives.draw(
            device,
            ctx,
            vm.vp_unjittered,
            vm.light_dir,
            &overlay.depth_batcher,
        )?;
    }

    if !overlay.top_batcher.is_empty() {
        // SAFETY: present_rtv and disabled depth state belong to this device for always-on-top gizmo draws.
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), None);
            ctx.OMSetDepthStencilState(&states.ds_disabled, 0);
            ctx.OMSetBlendState(&states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&states.raster.cull_none);
        }
        overlay.primitives.draw(
            device,
            ctx,
            vm.vp_unjittered,
            vm.light_dir,
            &overlay.top_batcher,
        )?;
    }

    if let Some((p0, p1)) = frame.marquee_rect_px {
        overlay.marquee_batcher.clear();
        emit_marquee_ndc(&mut overlay.marquee_batcher, p0, p1, vm.width, vm.height);
        if !overlay.marquee_batcher.is_empty() {
            // SAFETY: present_rtv and disabled depth state belong to this device for 2D NDC marquee draws.
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), None);
                ctx.OMSetDepthStencilState(&states.ds_disabled, 0);
                ctx.OMSetBlendState(&states.bs_alpha, None, 0xFFFF_FFFF);
                ctx.RSSetState(&states.raster.cull_none);
            }
            overlay.primitives.draw(
                device,
                ctx,
                Mat4::IDENTITY,
                Vec3::Y,
                &overlay.marquee_batcher,
            )?;
        }
    }
    Ok(())
}

fn render_selected_outline(
    renderer: &mut Renderer,
    outline: &OutlinePass,
    grouped_selected: &[(usize, Vec<Mat4>)],
    vm: &OverlayViewMatrices,
) -> Result<()> {
    if grouped_selected.is_empty() {
        return Ok(());
    }
    let outline_draws: Vec<OutlineBatchDraw<'_>> = grouped_selected
        .iter()
        .map(|(bi, worlds)| {
            let batch = &renderer.scene_gpu.batches[*bi];
            OutlineBatchDraw {
                vb: &batch.vb,
                ib: &batch.ib,
                shadow_layout: &batch.shadow_layout,
                vb_strides: batch.vb_strides,
                vb_offsets: batch.vb_offsets,
                mesh_start_index: batch.mesh_start_index,
                mesh_index_count: batch.mesh_index_count,
                two_sided: batch.two_sided,
                worlds: worlds.as_slice(),
            }
        })
        .collect();
    let mut draw_ctx = OutlineDrawCtx {
        ctx: &renderer.gpu.ctx,
        shaders: &renderer.shaders,
        present_rtv: &renderer.gpu.targets.present_rtv,
        depth_dsv: &renderer.gpu.targets.depth_dsv,
        ds_depth_read_only: &renderer.states.ds_depth_read_only,
        ds_disabled: &renderer.states.ds_disabled,
        bs_opaque: &renderer.states.bs_opaque,
        bs_alpha: &renderer.states.bs_alpha,
        rs_cull_none: &renderer.states.raster.cull_none,
        cb_shadow_proj: &renderer.scratch.cb_shadow_proj,
        cb_instancing: &renderer.scratch.cb_instancing,
        instance_scratch: &mut renderer.scratch.instance_scratch,
        view: vm.view,
        proj_unjittered: vm.proj_unjittered,
        proj_jittered: vm.proj_jittered,
        viewport: vm.viewport,
    };
    outline.render_draws(&mut draw_ctx, &outline_draws)
}

fn render_ghost_passes(
    renderer: &mut Renderer,
    overlay: &mut EditorOverlayRenderer,
    assets: &mut GameAssets,
    camera: &Camera,
    vm: &OverlayViewMatrices,
    ghosts: &[GhostPreviewSpec],
) -> Result<()> {
    if ghosts.is_empty() {
        return Ok(());
    }
    let preview_ghosts: Vec<GhostPreviewSpec> = ghosts
        .iter()
        .copied()
        .filter(|g| !g.overlay_existing)
        .collect();
    let existing_ghosts: Vec<GhostPreviewSpec> = ghosts
        .iter()
        .copied()
        .filter(|g| g.overlay_existing)
        .collect();

    let ctx = &renderer.gpu.ctx;
    let LiveEditRuntime {
        gpu,
        mdl_meta_cache,
        light_clips,
        ..
    } = renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .expect("live_edit active");
    let mut ghost_io = GhostResolveCtx {
        device: &renderer.gpu.device,
        ctx,
        assets,
        gpu,
        shaders: &mut renderer.shaders,
        light_clips,
        mdl_meta_cache,
    };

    if !preview_ghosts.is_empty() {
        // SAFETY: Targets and pipeline states belong to this device and stay live during ghost rendering.
        unsafe {
            ctx.OMSetRenderTargets(
                Some(&[Some(renderer.gpu.targets.present_rtv.clone())]),
                Some(&renderer.gpu.targets.depth_dsv),
            );
            ctx.OMSetDepthStencilState(&renderer.states.ds_depth_read_only, 0);
            ctx.OMSetBlendState(&renderer.states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&renderer.states.raster.cull_none);
        }
        overlay.ghost.render_live_batch(
            &mut ghost_io,
            vm.vp_unjittered,
            camera.pos,
            &preview_ghosts,
        )?;
    }

    if !existing_ghosts.is_empty() {
        let vp_jittered = vm.proj_jittered * vm.view;
        // SAFETY: Render targets and biased raster state prevent Z-fighting against jittered GBuffer depth.
        unsafe {
            ctx.OMSetRenderTargets(
                Some(&[Some(renderer.gpu.targets.present_rtv.clone())]),
                Some(&renderer.gpu.targets.depth_dsv),
            );
            ctx.OMSetDepthStencilState(&renderer.states.ds_depth_read_only, 0);
            ctx.OMSetBlendState(&renderer.states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&overlay.ghost.rs_bias_none);
        }
        overlay.ghost.render_live_batch_tinted(
            &mut ghost_io,
            vp_jittered,
            camera.pos,
            &existing_ghosts,
            Some([1.0, 0.22, 0.18, 0.85]),
        )?;

        // SAFETY: Disabled depth pass draws a subtle X-ray red silhouette when penetrating behind walls.
        unsafe {
            ctx.OMSetRenderTargets(
                Some(&[Some(renderer.gpu.targets.present_rtv.clone())]),
                None,
            );
            ctx.OMSetDepthStencilState(&renderer.states.ds_disabled, 0);
            ctx.OMSetBlendState(&renderer.states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&renderer.states.raster.cull_none);
        }
        overlay.ghost.render_live_batch_tinted(
            &mut ghost_io,
            vp_jittered,
            camera.pos,
            &existing_ghosts,
            Some([1.0, 0.18, 0.16, 0.28]),
        )?;
    }
    Ok(())
}

fn render_overlay_passes(
    renderer: &mut Renderer,
    overlay: &mut EditorOverlayRenderer,
    assets: &mut GameAssets,
    camera: &Camera,
    vm: &OverlayViewMatrices,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    if let Some(grid_y) = frame.grid_y {
        let ctx = &renderer.gpu.ctx;
        // SAFETY: Targets and pipeline states belong to this device and remain live for the grid draw.
        unsafe {
            ctx.OMSetRenderTargets(
                Some(&[Some(renderer.gpu.targets.present_rtv.clone())]),
                Some(&renderer.gpu.targets.depth_dsv),
            );
            ctx.OMSetDepthStencilState(&renderer.states.ds_depth_read_only, 0);
            ctx.OMSetBlendState(&renderer.states.bs_alpha, None, 0xFFFF_FFFF);
            ctx.RSSetState(&renderer.states.raster.cull_none);
        }
        overlay
            .grid
            .render(ctx, vm.vp_unjittered, camera.pos, grid_y, frame.grid_step)?;
    }

    let grouped_selected = {
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_ref()
            .expect("live_edit active");
        gather_selected_batch_worlds(
            &frame.selected_owners,
            &rt.index.handles,
            &renderer.scene_gpu.batches,
        )
    };
    render_selected_outline(renderer, &overlay.outline, &grouped_selected, vm)?;

    render_ghost_passes(renderer, overlay, assets, camera, vm, &frame.ghosts)?;

    overlay.depth_batcher.clear();
    overlay.top_batcher.clear();
    emit_validation_brackets(renderer, frame, &mut overlay.depth_batcher);
    if let Some(hovered) = frame.hovered_owner
        && !frame.selected_owners.contains(&hovered)
        && let Some(rt) = renderer.scene_gpu.live_edit.as_ref()
        && let Some(handle) = rt.index.handles.get(&hovered)
        && !handle.editor_hidden
        && handle.has_valid_bounds()
    {
        emit_hover_brackets(
            &mut overlay.depth_batcher,
            handle.world_aabb.0,
            handle.world_aabb.1,
        );
    }
    emit_missing_placeholders(renderer, frame, &mut overlay.depth_batcher);

    if frame.show_light_helpers {
        emit_light_helpers(
            &renderer.scene_gpu.scene_lights,
            &renderer.scene_gpu.light_alive,
            frame.show_furniture,
            &frame.selected_owners,
            camera.pos,
            &mut overlay.depth_batcher,
            &mut overlay.top_batcher,
        );
    }

    render_primitive_layers(renderer, overlay, vm, frame)?;

    unbind_ps_srvs(&renderer.gpu.ctx);
    // SAFETY: Restoring present_rtv without DSV and clearing blend/DS leaves a clean state for egui.
    unsafe {
        renderer.gpu.ctx.OMSetRenderTargets(
            Some(&[Some(renderer.gpu.targets.present_rtv.clone())]),
            None,
        );
        renderer.gpu.ctx.OMSetBlendState(None, None, 0xFFFF_FFFF);
        renderer.gpu.ctx.OMSetDepthStencilState(None, 0);
    }
    Ok(())
}

pub(super) fn render_editor_overlay(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    camera: &Camera,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    if !frame.active || renderer.scene_gpu.live_edit.is_none() {
        return Ok(());
    }

    let vm = compute_view_matrices(renderer, camera);
    let width = renderer.gpu.targets.width;
    let height = renderer.gpu.targets.height;

    let mut overlay = {
        let rt = renderer
            .scene_gpu
            .live_edit
            .as_mut()
            .expect("live_edit checked above");
        if rt.overlay.is_none() {
            rt.overlay = Some(EditorOverlayRenderer::new(
                &renderer.gpu.device,
                width,
                height,
            )?);
        }
        rt.overlay.take().expect("overlay initialized above")
    };

    let result = render_overlay_passes(renderer, &mut overlay, assets, camera, &vm, frame);
    if let Some(rt) = renderer.scene_gpu.live_edit.as_mut() {
        rt.overlay = Some(overlay);
    }
    result
}

#[cfg(test)]
impl Renderer {
    /// Builds/caches the placement ghost geometry for `(scope, catalog_id)` on `GhostPass`
    /// and returns `(vertex_count, index_count)` if it produced a baked static mesh.
    pub(crate) fn inspect_ghost_baked_mesh_counts(
        &mut self,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Result<Option<(u32, u32)>> {
        let width = self.gpu.targets.width;
        let height = self.gpu.targets.height;
        let mut overlay = {
            let rt = self
                .scene_gpu
                .live_edit
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("live_edit inactive"))?;
            if rt.overlay.is_none() {
                rt.overlay = Some(EditorOverlayRenderer::new(&self.gpu.device, width, height)?);
            }
            rt.overlay.take().expect("overlay initialized")
        };
        let counts = {
            let LiveEditRuntime {
                gpu,
                mdl_meta_cache,
                light_clips,
                ..
            } = self.scene_gpu.live_edit.as_mut().expect("live_edit active");
            let mut ghost_io = GhostResolveCtx {
                device: &self.gpu.device,
                ctx: &self.gpu.ctx,
                assets,
                gpu,
                shaders: &mut self.shaders,
                light_clips,
                mdl_meta_cache,
            };
            overlay
                .ghost
                .cached_baked_mesh_counts(&mut ghost_io, scope, catalog_id)
        };
        if let Some(rt) = self.scene_gpu.live_edit.as_mut() {
            rt.overlay = Some(overlay);
        }
        Ok(counts)
    }
}
