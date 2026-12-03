pub(crate) mod ghost;
pub(crate) mod grid;
pub(crate) mod light_helpers;
pub(crate) mod outline;
pub(crate) mod primitives;

use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::assets::GameAssets;
use crate::editor_overlay::ghost::{GhostPass, GhostResolveCtx};
use crate::editor_overlay::grid::GridPass;
use crate::editor_overlay::light_helpers::emit_light_helpers;
use crate::editor_overlay::outline::{
    OutlineBatchDraw, OutlineDrawCtx, OutlinePass, emit_colored_brackets, emit_hover_brackets,
};
use crate::editor_overlay::primitives::{PrimitiveBatcher, PrimitivesPipeline};
use crate::housing_assets::HousingAssetTables;
use crate::housing_scene::ids::{SceneOwner, ZoneScope};
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::renderer::overlay_context::OverlayRenderContext;
use crate::scene::OwnerTag;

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
    ctx: &OverlayRenderContext<'_>,
    frame: &EditorOverlayFrame,
    batcher: &mut PrimitiveBatcher,
) {
    if !frame.show_furniture {
        return;
    }
    let bmin = crate::housing_scene::PLACEHOLDER_LOCAL_MIN;
    let bmax = crate::housing_scene::PLACEHOLDER_LOCAL_MAX;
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
    ctx.for_each_placeholder_owner(|tag, owner_world, _| {
        let Some(owner) = SceneOwner::from_owner_tag(tag) else {
            return;
        };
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
        let c = local_corners.map(|p| owner_world.transform_point3(p));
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
    });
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

pub struct EditorOverlayRenderer {
    pub(crate) primitives: PrimitivesPipeline,
    pub(crate) grid: GridPass,
    pub(crate) outline: OutlinePass,
    pub(crate) ghost: GhostPass,
    pub(crate) depth_batcher: PrimitiveBatcher,
    pub(crate) top_batcher: PrimitiveBatcher,
    pub(crate) marquee_batcher: PrimitiveBatcher,
    static_batchers_key: Option<(u64, u64)>,
}

impl EditorOverlayRenderer {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            primitives: PrimitivesPipeline::new(device)?,
            grid: GridPass::new(device)?,
            outline: OutlinePass::new(device, width, height)?,
            ghost: GhostPass::new(device)?,
            depth_batcher: PrimitiveBatcher::default(),
            top_batcher: PrimitiveBatcher::default(),
            marquee_batcher: PrimitiveBatcher::default(),
            static_batchers_key: None,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.static_batchers_key = None;
        self.outline.resize(device, width, height)
    }

    pub fn render(
        &mut self,
        renderer: &mut Renderer,
        housing_assets: &HousingAssetTables,
        assets: &mut GameAssets,
        camera: &Camera,
        frame: &EditorOverlayFrame,
    ) -> Result<()> {
        if !frame.active {
            return Ok(());
        }
        renderer.with_overlay_context(camera, |ctx| {
            self.outline.resize(ctx.device, ctx.width, ctx.height)?;
            render_overlay_passes(ctx, self, housing_assets, assets, camera, frame)
        })?;
        Ok(())
    }

    #[cfg(test)]
    pub fn inspect_ghost_baked_mesh_counts(
        &mut self,
        renderer: &mut Renderer,
        housing_assets: &HousingAssetTables,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Result<Option<(u32, u32)>> {
        let res = renderer.with_overlay_context(&Camera::default(), |ctx| {
            let (device, d3d_ctx, gpu, shaders, light_clips, mdl_meta_cache) =
                ctx.gpu_and_scene_caches_mut();
            let mut ghost_io = GhostResolveCtx {
                device,
                ctx: d3d_ctx,
                assets,
                housing_assets,
                gpu,
                shaders,
                light_clips,
                mdl_meta_cache,
            };
            Ok(self
                .ghost
                .cached_baked_mesh_counts(&mut ghost_io, scope, catalog_id))
        })?;
        Ok(res.flatten())
    }
}

pub fn render_editor_overlay(
    overlay_slot: &mut Option<EditorOverlayRenderer>,
    renderer: &mut Renderer,
    housing_assets: &HousingAssetTables,
    assets: &mut GameAssets,
    camera: &Camera,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    if !frame.active || !renderer.is_dynamic_scene_enabled() {
        return Ok(());
    }
    if overlay_slot.is_none() {
        let (device, _, _, width, height) = renderer.present_ui_targets();
        *overlay_slot = Some(EditorOverlayRenderer::new(device, width, height)?);
    }
    overlay_slot
        .as_mut()
        .expect("overlay initialized above")
        .render(renderer, housing_assets, assets, camera, frame)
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

fn emit_validation_brackets(
    ctx: &OverlayRenderContext<'_>,
    frame: &EditorOverlayFrame,
    batcher: &mut PrimitiveBatcher,
) {
    if frame.error_owners.is_empty() {
        return;
    }
    for &owner in &frame.error_owners {
        if frame.selected_owners.contains(&owner) {
            continue;
        }
        let tag = owner.to_owner_tag();
        if ctx.owner_is_hidden(tag) {
            continue;
        }
        let Some((world, lmin, lmax)) = ctx.owner_obb(tag) else {
            continue;
        };
        if (lmax - lmin).length_squared() <= 1e-8 {
            continue;
        }
        emit_colored_brackets(batcher, world, lmin, lmax, VALIDATION_ERROR_BRACKET_COLOR);
    }
}

fn render_primitive_layers(
    ctx: &OverlayRenderContext<'_>,
    overlay: &mut EditorOverlayRenderer,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    let device = ctx.device;
    let d3d_ctx = ctx.ctx;
    let present_rtv = ctx.present_rtv;
    let depth_dsv = ctx.depth_dsv;

    if !overlay.depth_batcher.is_empty() {
        // SAFETY: Render targets and depth-read-only states belong to this device for depth-tested lines/markers.
        unsafe {
            d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), Some(depth_dsv));
            d3d_ctx.OMSetDepthStencilState(ctx.ds_depth_read_only, 0);
            d3d_ctx.OMSetBlendState(ctx.bs_alpha, None, 0xFFFF_FFFF);
            d3d_ctx.RSSetState(ctx.rs_cull_none);
        }
        overlay.primitives.draw(
            device,
            d3d_ctx,
            ctx.vp_unjittered,
            ctx.light_dir,
            &overlay.depth_batcher,
        )?;
    }

    if !overlay.top_batcher.is_empty() {
        // SAFETY: present_rtv and disabled depth state belong to this device for always-on-top gizmo draws.
        unsafe {
            d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), None);
            d3d_ctx.OMSetDepthStencilState(ctx.ds_disabled, 0);
            d3d_ctx.OMSetBlendState(ctx.bs_alpha, None, 0xFFFF_FFFF);
            d3d_ctx.RSSetState(ctx.rs_cull_none);
        }
        overlay.primitives.draw(
            device,
            d3d_ctx,
            ctx.vp_unjittered,
            ctx.light_dir,
            &overlay.top_batcher,
        )?;
    }

    if let Some((p0, p1)) = frame.marquee_rect_px {
        overlay.marquee_batcher.clear();
        emit_marquee_ndc(
            &mut overlay.marquee_batcher,
            p0,
            p1,
            ctx.width as f32,
            ctx.height as f32,
        );
        if !overlay.marquee_batcher.is_empty() {
            // SAFETY: present_rtv and disabled depth state belong to this device for 2D NDC marquee draws.
            unsafe {
                d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), None);
                d3d_ctx.OMSetDepthStencilState(ctx.ds_disabled, 0);
                d3d_ctx.OMSetBlendState(ctx.bs_alpha, None, 0xFFFF_FFFF);
                d3d_ctx.RSSetState(ctx.rs_cull_none);
            }
            overlay.primitives.draw(
                device,
                d3d_ctx,
                Mat4::IDENTITY,
                Vec3::Y,
                &overlay.marquee_batcher,
            )?;
        }
    }
    Ok(())
}

fn render_selected_outline(
    ctx: &mut OverlayRenderContext<'_>,
    outline: &mut OutlinePass,
    selected_owners: &[SceneOwner],
) -> Result<()> {
    if selected_owners.is_empty() {
        return Ok(());
    }
    let tags: Vec<OwnerTag> = selected_owners.iter().map(|o| o.to_owner_tag()).collect();
    let owned_draws = ctx.collect_owner_outline_draws(&tags);
    if owned_draws.is_empty() {
        return Ok(());
    }
    let outline_draws: Vec<OutlineBatchDraw<'_>> = owned_draws
        .iter()
        .map(|draw| OutlineBatchDraw {
            vb: &draw.vb,
            ib: &draw.ib,
            shadow_layout: &draw.shadow_layout,
            vb_strides: draw.vb_strides,
            vb_offsets: draw.vb_offsets,
            mesh_start_index: draw.mesh_start_index,
            mesh_index_count: draw.mesh_index_count,
            two_sided: draw.two_sided,
            worlds: draw.worlds.as_slice(),
        })
        .collect();
    let mut draw_ctx = OutlineDrawCtx {
        ctx: ctx.ctx,
        shaders: ctx.shaders,
        present_rtv: ctx.present_rtv,
        depth_dsv: ctx.depth_dsv,
        ds_depth_read_only: ctx.ds_depth_read_only,
        ds_disabled: ctx.ds_disabled,
        bs_opaque: ctx.bs_opaque,
        bs_alpha: ctx.bs_alpha,
        rs_cull_none: ctx.rs_cull_none,
        cb_shadow_proj: ctx.cb_shadow_proj,
        cb_instancing: ctx.cb_instancing,
        instance_scratch: ctx.instance_scratch,
        view: ctx.view,
        proj_unjittered: ctx.proj_unjittered,
        proj_jittered: ctx.proj_jittered,
        viewport: ctx.viewport,
        anim_motion_epoch: ctx.anim_motion_epoch,
    };
    outline.render_draws(&mut draw_ctx, &outline_draws)
}

fn render_ghost_passes(
    ctx: &mut OverlayRenderContext<'_>,
    overlay: &mut EditorOverlayRenderer,
    housing_assets: &HousingAssetTables,
    assets: &mut GameAssets,
    camera: &Camera,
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

    let present_rtv = ctx.present_rtv.clone();
    let depth_dsv = ctx.depth_dsv.clone();
    let ds_depth_read_only = ctx.ds_depth_read_only.clone();
    let ds_disabled = ctx.ds_disabled.clone();
    let bs_alpha = ctx.bs_alpha.clone();
    let rs_cull_none = ctx.rs_cull_none.clone();
    let vp_unjittered = ctx.vp_unjittered;
    let vp_jittered = ctx.proj_jittered * ctx.view;

    let (device, d3d_ctx, gpu, shaders, light_clips, mdl_meta_cache) =
        ctx.gpu_and_scene_caches_mut();
    let mut ghost_io = GhostResolveCtx {
        device,
        ctx: d3d_ctx,
        assets,
        housing_assets,
        gpu,
        shaders,
        light_clips,
        mdl_meta_cache,
    };

    if !preview_ghosts.is_empty() {
        // SAFETY: Targets and pipeline states belong to this device and stay live during ghost rendering.
        unsafe {
            d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), Some(&depth_dsv));
            d3d_ctx.OMSetDepthStencilState(&ds_depth_read_only, 0);
            d3d_ctx.OMSetBlendState(&bs_alpha, None, 0xFFFF_FFFF);
            d3d_ctx.RSSetState(&rs_cull_none);
        }
        overlay.ghost.render_live_batch(
            &mut ghost_io,
            vp_unjittered,
            camera.pos,
            &preview_ghosts,
        )?;
    }

    if !existing_ghosts.is_empty() {
        // SAFETY: Render targets and biased raster state prevent Z-fighting against jittered GBuffer depth.
        unsafe {
            d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv.clone())]), Some(&depth_dsv));
            d3d_ctx.OMSetDepthStencilState(&ds_depth_read_only, 0);
            d3d_ctx.OMSetBlendState(&bs_alpha, None, 0xFFFF_FFFF);
            d3d_ctx.RSSetState(&overlay.ghost.rs_bias_none);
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
            d3d_ctx.OMSetRenderTargets(Some(&[Some(present_rtv)]), None);
            d3d_ctx.OMSetDepthStencilState(&ds_disabled, 0);
            d3d_ctx.OMSetBlendState(&bs_alpha, None, 0xFFFF_FFFF);
            d3d_ctx.RSSetState(&rs_cull_none);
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
    ctx: &mut OverlayRenderContext<'_>,
    overlay: &mut EditorOverlayRenderer,
    housing_assets: &HousingAssetTables,
    assets: &mut GameAssets,
    camera: &Camera,
    frame: &EditorOverlayFrame,
) -> Result<()> {
    if let Some(grid_y) = frame.grid_y {
        // SAFETY: Targets and pipeline states belong to this device and remain live for the grid draw.
        unsafe {
            ctx.ctx
                .OMSetRenderTargets(Some(&[Some(ctx.present_rtv.clone())]), Some(ctx.depth_dsv));
            ctx.ctx.OMSetDepthStencilState(ctx.ds_depth_read_only, 0);
            ctx.ctx.OMSetBlendState(ctx.bs_alpha, None, 0xFFFF_FFFF);
            ctx.ctx.RSSetState(ctx.rs_cull_none);
        }
        overlay.grid.render(
            ctx.ctx,
            ctx.vp_unjittered,
            camera.pos,
            grid_y,
            frame.grid_step,
        )?;
    }

    render_selected_outline(ctx, &mut overlay.outline, &frame.selected_owners)?;
    render_ghost_passes(ctx, overlay, housing_assets, assets, camera, &frame.ghosts)?;

    let batcher_key = compute_static_batcher_key(ctx.anim_motion_epoch, camera.pos, frame);
    if overlay.static_batchers_key != Some(batcher_key) {
        overlay.depth_batcher.clear();
        overlay.top_batcher.clear();
        emit_validation_brackets(ctx, frame, &mut overlay.depth_batcher);
        if let Some(hovered) = frame.hovered_owner
            && !frame.selected_owners.contains(&hovered)
        {
            let tag = hovered.to_owner_tag();
            if !ctx.owner_is_hidden(tag)
                && let Some((world, lmin, lmax)) = ctx.owner_obb(tag)
            {
                emit_hover_brackets(&mut overlay.depth_batcher, world, lmin, lmax);
            }
        }
        emit_missing_placeholders(ctx, frame, &mut overlay.depth_batcher);

        if frame.show_light_helpers {
            emit_light_helpers(
                ctx.scene_lights,
                ctx.light_alive,
                frame.show_furniture,
                &frame.selected_owners,
                camera.pos,
                &mut overlay.depth_batcher,
                &mut overlay.top_batcher,
            );
        }
        overlay.static_batchers_key = Some(batcher_key);
    }

    render_primitive_layers(ctx, overlay, frame)
}

fn compute_static_batcher_key(
    anim_motion_epoch: u64,
    cam_pos: Vec3,
    frame: &EditorOverlayFrame,
) -> (u64, u64) {
    let mut h1 = 0xCBF2_9CE4_8422_2325u64;
    let mut h2 = 0x9E37_79B9_7F4A_7C15u64;
    let mut mix = |v: u64| {
        h1 ^= v;
        h1 = h1.wrapping_mul(0x1000_0000_01B3);
        h2 = h2.wrapping_add(v ^ 0xBF58_476D_1CE4_E5B9);
        h2 = h2.rotate_left(13).wrapping_mul(0x94D0_49BB_1331_11EB);
    };
    mix(anim_motion_epoch);
    mix(u64::from(frame.show_furniture));
    mix(u64::from(frame.show_light_helpers));
    if frame.show_light_helpers {
        for c in cam_pos.to_array() {
            mix(u64::from(c.to_bits()));
        }
    }
    mix(frame.hovered_owner.map_or(0, |o| o.to_owner_tag().0 + 1));
    mix(frame.selected_owners.len() as u64);
    for o in &frame.selected_owners {
        mix(o.to_owner_tag().0);
    }
    mix(frame.error_owners.len() as u64);
    for o in &frame.error_owners {
        mix(o.to_owner_tag().0);
    }
    (h1, h2)
}
