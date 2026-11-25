pub(crate) mod ghost;
pub(crate) mod gizmo;
pub(crate) mod grid;
pub(crate) mod light_helpers;
pub(crate) mod outline;
pub(crate) mod primitives;

use std::collections::BTreeMap;

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{D3D11_VIEWPORT, ID3D11Device};

use crate::assets::GameAssets;
use crate::editor::gizmo::GizmoBasis;
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::renderer::d3d_helpers::unbind_ps_srvs;
use crate::renderer::editor_overlay::ghost::{GhostPass, GhostResolveCtx};
use crate::renderer::editor_overlay::gizmo::{GizmoDrawInput, emit_gizmo};
use crate::renderer::editor_overlay::grid::GridPass;
use crate::renderer::editor_overlay::light_helpers::emit_light_helpers;
use crate::renderer::editor_overlay::outline::{
    OutlineBatchDraw, OutlineDrawCtx, OutlinePass, emit_hover_brackets,
};
use crate::renderer::editor_overlay::primitives::{PrimitiveBatcher, PrimitivesPipeline};
use crate::renderer::live_edit::LiveEditRuntime;
use crate::renderer::types::PreparedBatch;
use crate::scene::ids::{SceneOwner, ZoneScope};
use crate::window::arbitration::{EditTool, GizmoHandle};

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
}

#[derive(Clone, Debug)]
pub struct EditorOverlayFrame {
    pub active: bool,
    pub tool: EditTool,
    pub gizmo_basis: Option<GizmoBasis>,
    pub hovered_handle: Option<GizmoHandle>,
    pub active_handle: Option<GizmoHandle>,
    pub rotate_delta_rad: Option<f32>,
    pub selected_owners: Vec<SceneOwner>,
    pub hovered_owner: Option<SceneOwner>,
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
            tool: EditTool::default(),
            gizmo_basis: None,
            hovered_handle: None,
            active_handle: None,
            rotate_delta_rad: None,
            selected_owners: Vec::new(),
            hovered_owner: None,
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

fn render_primitive_layers(
    renderer: &Renderer,
    overlay: &mut EditorOverlayRenderer,
    camera: &Camera,
    vm: &OverlayViewMatrices,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    let device = &renderer.gpu.device;
    let ctx = &renderer.gpu.ctx;
    let present_rtv = &renderer.gpu.targets.present_rtv;
    let depth_dsv = &renderer.gpu.targets.depth_dsv;
    let states = &renderer.states;

    if let Some(basis) = &frame.gizmo_basis {
        emit_gizmo(
            &mut overlay.top_batcher,
            &GizmoDrawInput {
                basis,
                tool: frame.tool,
                camera_pos: camera.pos,
                hovered: frame.hovered_handle,
                active: frame.active_handle,
                rotate_delta_rad: frame.rotate_delta_rad,
            },
        );
    }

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

    if !frame.ghosts.is_empty() {
        let ctx = &renderer.gpu.ctx;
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
        overlay.ghost.render_live_batch(
            &mut ghost_io,
            vm.vp_unjittered,
            camera.pos,
            &frame.ghosts,
        )?;
    }

    overlay.depth_batcher.clear();
    overlay.top_batcher.clear();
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
    if frame.show_light_helpers {
        emit_light_helpers(
            &renderer.scene_gpu.scene_lights,
            &renderer.scene_gpu.light_alive,
            &frame.selected_owners,
            camera.pos,
            &mut overlay.depth_batcher,
            &mut overlay.top_batcher,
        );
    }

    render_primitive_layers(renderer, overlay, camera, vm, frame)?;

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
