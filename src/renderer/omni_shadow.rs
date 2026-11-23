use std::collections::HashMap;

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_SHADER_RESOURCE, D3D11_CLEAR_DEPTH,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DSV_DIMENSION_TEXTURE2D,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
    ID3D11Buffer, ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11RasterizerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_TYPELESS,
    DXGI_SAMPLE_DESC,
};

use crate::assets::env::EvaluatedEnv;
use crate::renderer::PreparedBatch;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::culling::{Frustum, dist_sq_point_to_aabb};
use crate::renderer::shaders::ShaderCache;
use crate::scene::{SceneLight, SceneLightShape};

/// Retail `ShadowManager` (`0x1402BC870..0x1402BEF40`): max 20 active local shadow slots
/// (Tier 0: slots `0..4`, Tier 1: slots `4..20`).
pub const MAX_OMNI_SHADOWS: usize = 20;
pub const SHADOW_FADE_DURATION_SEC: f32 = 0.4;
pub const MAX_LOCAL_SHADOW_DISTANCE: f32 = 200.0;
const OMNI_ATLAS_PRIMARY_SIZE: u32 = 2048;
const OMNI_TILE_PRIMARY_SIZE: u32 = 1024;
const OMNI_ATLAS_SECONDARY_SIZE: u32 = 1024;
const OMNI_TILE_SECONDARY_SIZE: u32 = 512;
const SPOT_SHADOW_SIZE: u32 = 1024;
const PLANE_SHADOW_SIZE: u32 = 512;

/// 4 unit face directions for regular tetrahedral omnidirectional shadow mapping,
/// aligned with retail `-omni_shadow_index_table.tex` channels `(R=0, G=1, B=2, A=3)`.
pub const TETRA_FACES: [Vec3; 4] = [
    Vec3::new(-0.57735026, 0.57735026, 0.57735026),
    Vec3::new(0.57735026, 0.57735026, -0.57735026),
    Vec3::new(0.57735026, -0.57735026, 0.57735026),
    Vec3::new(-0.57735026, -0.57735026, -0.57735026),
];

/// Retail `Camera_OmniShadow` (`0x140264D70`) FOV = `140.0°` -> `tan(70.0°) = 2.7474774`.
pub const TETRA_FOV_DEG: f32 = 140.0;
#[cfg(test)]
pub const TETRA_HALF_FOV_TAN: f32 = 2.747_477_4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakedShadowKind {
    Omni,
    Spot,
    Plane,
}

#[derive(Clone)]
pub struct BakedLocalShadow {
    pub kind: BakedShadowKind,
    pub light_idx: usize,
    pub tier0_slot: Option<usize>,
    pub fade: f32,
    pub dsv: ID3D11DepthStencilView,
    pub srv: ID3D11ShaderResourceView,
    pub tile_size: u32,
    pub resolution: [f32; 4],
    pub face_world_to_atlas: [Mat4; 4],
    pub face_uv_minmax: [[f32; 4]; 4],
    pub light_pos: Vec3,
    pub light_dir: Vec3,
    pub light_up: Vec3,
    pub spot_fov_rad: f32,
    pub plane_half_extents: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub owner_furniture_id: Option<u32>,
    #[expect(dead_code, reason = "remediation: baked entries carry source light classification for local-shadow maintenance")]
    pub is_chandelier: bool,
}

/// Excludes a furniture lamp's own geometry from its local shadow map so internal domes
/// (e.g., Jellyfish `fun_b0_m0710a.mdl`) do not self-occlude their point light.
pub fn should_exclude_self_shadow(light_owner: Option<u32>, inst_owner: Option<u32>) -> bool {
    light_owner.is_some() && inst_owner == light_owner
}

pub struct OmniShadowBank {
    pub index_cube_srv: ID3D11ShaderResourceView,
    /// Maps index into `Scene::point_lights` -> index in `baked`.
    pub light_to_shadow: HashMap<usize, usize>,
    pub baked: Vec<BakedLocalShadow>,
    dynamic_rebake_cursor: usize,
}

/// Computes retail `ShadowPlaneNear` / `ShadowPlaneFar` (`near >= 0.1`, `Line` adds `0.5 * sx`).
pub fn compute_shadow_near_far(l: &SceneLight) -> (f32, f32) {
    let near = if l.shadow_plane_near.is_finite() {
        l.shadow_plane_near.max(0.1)
    } else {
        0.1
    };
    let line_pad = if l.shape == SceneLightShape::Line {
        0.5 * l.plane_extents[0]
    } else {
        0.0
    };
    let far = (l.effective_range + line_pad).clamp(near + 0.1, 64.0);
    (near, far)
}

/// Computes signed distance from camera to a light's bounding volume for retail `ShadowManager` sorting.
pub fn light_signed_distance(l: &SceneLight, cam_pos: Vec3) -> f32 {
    match l.shape {
        SceneLightShape::Point | SceneLightShape::Spot => {
            cam_pos.distance(l.position) - l.effective_range
        }
        SceneLightShape::Line => {
            let sx = l.plane_extents[0].max(0.01);
            let axis = l.world.x_axis.truncate().normalize_or(Vec3::X);
            let a = l.position - axis * (0.5 * sx);
            let b = l.position + axis * (0.5 * sx);
            let ab = b - a;
            let len_sq = ab.length_squared().max(1e-6);
            let t = ((cam_pos - a).dot(ab) / len_sq).clamp(0.0, 1.0);
            let closest = a + ab * t;
            cam_pos.distance(closest) - l.effective_range
        }
        SceneLightShape::Flat => {
            let px = l.world.x_axis.truncate().normalize_or(Vec3::X);
            let py = l.world.y_axis.truncate().normalize_or(Vec3::Y);
            let pz = l.world.z_axis.truncate().normalize_or(Vec3::Z);
            let hx = 0.5 * l.plane_extents[0].max(0.01);
            let hy = 0.5 * l.plane_extents[1].max(0.01);
            let hz = 0.5 * l.effective_range.max(0.1);
            let center = l.position + pz * hz;
            let d = cam_pos - center;
            let lx = d.dot(px).abs() - hx;
            let ly = d.dot(py).abs() - hy;
            let lz = d.dot(pz).abs() - hz;
            let outside = Vec3::new(lx.max(0.0), ly.max(0.0), lz.max(0.0)).length();
            let inside = lx.max(ly).max(lz).min(0.0);
            outside + inside
        }
    }
}

/// Filters `bg_shadow_enabled` local lights, sorts ascending by signed distance, and caps to 20 slots.
pub fn rank_shadow_candidates(lights: &[SceneLight], cam_pos: Vec3) -> Vec<usize> {
    let mut ranked: Vec<(usize, f32)> = lights
        .iter()
        .enumerate()
        .filter_map(|(idx, l)| {
            if !l.visible || !l.bg_shadow_enabled {
                return None;
            }
            if !matches!(
                l.shape,
                SceneLightShape::Point
                    | SceneLightShape::Spot
                    | SceneLightShape::Flat
                    | SceneLightShape::Line
            ) {
                return None;
            }
            let dist = light_signed_distance(l, cam_pos);
            if dist > MAX_LOCAL_SHADOW_DISTANCE {
                return None;
            }
            Some((idx, dist))
        })
        .collect();

    ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(MAX_OMNI_SHADOWS);
    ranked.into_iter().map(|(i, _)| i).collect()
}

/// Retail smooth fade (`0.0` = full shadow, `1.0` = faded out) over `0.4s` (`SM+0x40`).
pub fn step_shadow_fade(current: f32, active: bool, dt_sec: f32) -> f32 {
    let step = dt_sec.max(0.0) / SHADOW_FADE_DURATION_SEC;
    if active {
        (current - step).max(0.0)
    } else {
        (current + step).min(1.0)
    }
}

impl OmniShadowBank {
    pub fn new(
        device: &ID3D11Device,
        lights: &[SceneLight],
        index_cube_srv: ID3D11ShaderResourceView,
    ) -> Result<Self> {
        let candidates = rank_shadow_candidates(lights, Vec3::ZERO);

        let mut light_to_shadow = HashMap::with_capacity(candidates.len());
        let mut baked = Vec::with_capacity(candidates.len());

        for (slot, light_idx) in candidates.into_iter().enumerate() {
            let l = &lights[light_idx];
            let tier0_slot = if slot < 4 { Some(slot) } else { None };
            let entry = match l.shape {
                SceneLightShape::Point | SceneLightShape::Line => {
                    create_omni_shadow_entry(device, light_idx, l, tier0_slot)?
                }
                SceneLightShape::Spot => {
                    create_spot_shadow_entry(device, light_idx, l, tier0_slot)?
                }
                SceneLightShape::Flat => {
                    create_plane_shadow_entry(device, light_idx, l, tier0_slot)?
                }
            };
            light_to_shadow.insert(light_idx, baked.len());
            baked.push(entry);
        }

        Ok(Self {
            index_cube_srv,
            light_to_shadow,
            baked,
            dynamic_rebake_cursor: 0,
        })
    }

    pub fn update_fades(&mut self, lights: &[SceneLight], cam_pos: Vec3, dt_sec: f32) {
        for entry in &mut self.baked {
            let active = lights.get(entry.light_idx).is_some_and(|l| {
                light_signed_distance(l, cam_pos) <= MAX_LOCAL_SHADOW_DISTANCE
            });
            entry.fade = step_shadow_fade(entry.fade, active, dt_sec);
        }
    }

    pub fn get_for_light(&self, light_idx: usize) -> Option<&BakedLocalShadow> {
        self.light_to_shadow
            .get(&light_idx)
            .and_then(|&i| self.baked.get(i))
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: share the local shadow depth pass resources across bakers")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting bake_all into draw stages")]
    pub fn bake_all(
        &self,
        ctx: &ID3D11DeviceContext,
        shaders: &ShaderCache,
        ds_shadow: &ID3D11DepthStencilState,
        rs_shadow_back: &ID3D11RasterizerState,
        rs_shadow_none: &ID3D11RasterizerState,
        cb_shadow_proj: &ID3D11Buffer,
        cb_instancing: &ID3D11Buffer,
        instance_scratch: &mut [f32],
        batches: &[PreparedBatch],
        show_furniture: bool,
    ) -> Result<()> {
        if self.baked.is_empty() {
            return Ok(());
        }
        unsafe {
            ctx.OMSetDepthStencilState(ds_shadow, 0);
            ctx.VSSetShader(&shaders.shadow_depth_vs, None);
            ctx.PSSetShader(None, None);
            ctx.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
        }

        let mut active_indices = Vec::with_capacity(64);
        for entry in &self.baked {
            let include_furniture = show_furniture;
            unsafe {
                ctx.ClearDepthStencilView(&entry.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
                ctx.OMSetRenderTargets(None, Some(&entry.dsv));
            }
            match entry.kind {
                BakedShadowKind::Omni => {
                    let fov = TETRA_FOV_DEG.to_radians();
                    let proj = perspective_rh_d3d11(fov, 1.0, entry.near, entry.far);
                    for (face_idx, &dir) in TETRA_FACES.iter().enumerate() {
                        let tile_x = (face_idx % 2) as f32 * entry.tile_size as f32;
                        let tile_y = (face_idx / 2) as f32 * entry.tile_size as f32;
                        let vp = D3D11_VIEWPORT {
                            TopLeftX: tile_x,
                            TopLeftY: tile_y,
                            Width: entry.tile_size as f32,
                            Height: entry.tile_size as f32,
                            MinDepth: 0.0,
                            MaxDepth: 1.0,
                        };
                        let view = shadow_look_at_rh_dir(entry.light_pos, dir, Vec3::Y);
                        render_depth_batches(
                            ctx,
                            vp,
                            view,
                            proj,
                            shaders,
                            rs_shadow_back,
                            rs_shadow_none,
                            cb_shadow_proj,
                            cb_instancing,
                            instance_scratch,
                            &mut active_indices,
                            batches,
                            include_furniture,
                            entry.owner_furniture_id,
                        )?;
                    }
                }
                BakedShadowKind::Spot => {
                    let vp = D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: entry.tile_size as f32,
                        Height: entry.tile_size as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    };
                    let proj = perspective_rh_d3d11(entry.spot_fov_rad, 1.0, entry.near, entry.far);
                    let view = shadow_look_at_rh_dir(entry.light_pos, entry.light_dir, Vec3::Y);
                    render_depth_batches(
                        ctx,
                        vp,
                        view,
                        proj,
                        shaders,
                        rs_shadow_back,
                        rs_shadow_none,
                        cb_shadow_proj,
                        cb_instancing,
                        instance_scratch,
                        &mut active_indices,
                        batches,
                        include_furniture,
                        entry.owner_furniture_id,
                    )?;
                }
                BakedShadowKind::Plane => {
                    let vp = D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: entry.tile_size as f32,
                        Height: entry.tile_size as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    };
                    let [hx, hy] = entry.plane_half_extents;
                    let proj = ortho_rh_d3d11(-hx, hx, -hy, hy, entry.near, entry.far);
                    let view = shadow_look_at_rh_dir(entry.light_pos, entry.light_dir, entry.light_up);
                    render_depth_batches(
                        ctx,
                        vp,
                        view,
                        proj,
                        shaders,
                        rs_shadow_back,
                        rs_shadow_none,
                        cb_shadow_proj,
                        cb_instancing,
                        instance_scratch,
                        &mut active_indices,
                        batches,
                        include_furniture,
                        entry.owner_furniture_id,
                    )?;
                }
            }
        }

        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: share the local shadow depth pass resources across bakers")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting rebake_plane_shadows into draw stages")]
    pub fn rebake_plane_shadows(
        &mut self,
        ctx: &ID3D11DeviceContext,
        shaders: &ShaderCache,
        ds_shadow: &ID3D11DepthStencilState,
        rs_shadow_back: &ID3D11RasterizerState,
        rs_shadow_none: &ID3D11RasterizerState,
        cb_shadow_proj: &ID3D11Buffer,
        cb_instancing: &ID3D11Buffer,
        instance_scratch: &mut [f32],
        batches: &[PreparedBatch],
        lights: &[SceneLight],
        eval_env: &EvaluatedEnv,
        show_furniture: bool,
    ) -> Result<()> {
        if !self.baked.iter().any(|e| e.kind == BakedShadowKind::Plane) {
            return Ok(());
        }
        unsafe {
            ctx.OMSetDepthStencilState(ds_shadow, 0);
            ctx.VSSetShader(&shaders.shadow_depth_vs, None);
            ctx.PSSetShader(None, None);
            ctx.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
        }

        let tex_bias = Mat4::from_cols(
            Vec4::new(0.5, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.5, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.5, 0.5, 0.0, 1.0),
        );

        let mut active_indices = Vec::with_capacity(64);
        for entry in &mut self.baked {
            if entry.kind != BakedShadowKind::Plane {
                continue;
            }
            let Some(l) = lights.get(entry.light_idx) else {
                continue;
            };
            let (_, shadow_dir, _, m_world_skew) = compute_plane_skew(l, eval_env);
            let [hx, hy] = entry.plane_half_extents;
            let proj = ortho_rh_d3d11(-hx, hx, -hy, hy, entry.near, entry.far);
            let up = (m_world_skew * Vec3::Y).normalize_or(entry.light_up);
            let view = shadow_look_at_rh_dir(entry.light_pos, shadow_dir, up);
            entry.light_dir = shadow_dir;
            entry.light_up = up;
            entry.face_world_to_atlas[0] = tex_bias * proj * view;

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: entry.tile_size as f32,
                Height: entry.tile_size as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            unsafe {
                ctx.ClearDepthStencilView(&entry.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
                ctx.OMSetRenderTargets(None, Some(&entry.dsv));
            }
            render_depth_batches(
                ctx,
                vp,
                view,
                proj,
                shaders,
                rs_shadow_back,
                rs_shadow_none,
                cb_shadow_proj,
                cb_instancing,
                instance_scratch,
                &mut active_indices,
                batches,
                show_furniture,
                entry.owner_furniture_id,
            )?;
        }

        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// Incrementally re-bakes local shadow maps affected by animated lights or animated shadow casters.
    /// Returns `true` when every affected shadow map has been updated for the current animation state.
    #[expect(clippy::too_many_arguments, reason = "remediation: separate dirty scheduling from local shadow draw submission")]
    #[expect(clippy::too_many_lines, reason = "remediation: separate local shadow dirty scheduling from depth submission")]
    #[expect(clippy::undocumented_unsafe_blocks, reason = "remediation: document the individual D3D11 bindings when splitting rebake_dynamic_shadows into draw stages")]
    pub fn rebake_dynamic_shadows(
        &mut self,
        ctx: &ID3D11DeviceContext,
        shaders: &ShaderCache,
        ds_shadow: &ID3D11DepthStencilState,
        rs_shadow_back: &ID3D11RasterizerState,
        rs_shadow_none: &ID3D11RasterizerState,
        cb_shadow_proj: &ID3D11Buffer,
        cb_instancing: &ID3D11Buffer,
        instance_scratch: &mut [f32],
        batches: &[PreparedBatch],
        animated_batch_instances: &[(usize, usize)],
        lights: &[SceneLight],
        eval_env: &EvaluatedEnv,
        show_furniture: bool,
        max_rebakes: usize,
    ) -> Result<bool> {
        if self.baked.is_empty() || max_rebakes == 0 {
            return Ok(true);
        }

        let mut animated_casters: Vec<(Option<u32>, Vec3, Vec3)> = Vec::new();
        for &(bi, ii) in animated_batch_instances {
            let inst = &batches[bi].instances[ii];
            if inst.cast_omni_shadow && (show_furniture || !inst.is_furniture) {
                animated_casters.push((inst.owner_furniture_id, inst.aabb_min, inst.aabb_max));
            }
        }

        let mut dirty: Vec<usize> = Vec::new();
        for (ei, entry) in self.baked.iter().enumerate() {
            let light_animated = lights
                .get(entry.light_idx)
                .is_some_and(|l| !l.anim_chain.is_empty());
            let caster_nearby = !light_animated
                && animated_casters.iter().any(|&(owner, bmin, bmax)| {
                    !should_exclude_self_shadow(entry.owner_furniture_id, owner)
                        && dist_sq_point_to_aabb(entry.light_pos, bmin, bmax)
                            <= entry.far * entry.far
                });
            if light_animated || caster_nearby {
                dirty.push(ei);
            }
        }
        if dirty.is_empty() {
            return Ok(true);
        }

        let all_covered = max_rebakes >= dirty.len();
        let count = dirty.len().min(max_rebakes);
        let start = self.dynamic_rebake_cursor % dirty.len();
        self.dynamic_rebake_cursor = (start + count) % dirty.len();

        unsafe {
            ctx.OMSetDepthStencilState(ds_shadow, 0);
            ctx.VSSetShader(&shaders.shadow_depth_vs, None);
            ctx.PSSetShader(None, None);
            ctx.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
        }

        let tex_bias = Mat4::from_cols(
            Vec4::new(0.5, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.5, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.5, 0.5, 0.0, 1.0),
        );

        let mut active_indices = Vec::with_capacity(64);
        for step in 0..count {
            let ei = dirty[(start + step) % dirty.len()];
            let entry = &mut self.baked[ei];
            if let Some(l) = lights.get(entry.light_idx)
                && !l.anim_chain.is_empty()
            {
                match entry.kind {
                    BakedShadowKind::Omni => {
                        entry.light_pos = l.position;
                        let proj = perspective_rh_d3d11(
                            TETRA_FOV_DEG.to_radians(),
                            1.0,
                            entry.near,
                            entry.far,
                        );
                        for (k, &dir) in TETRA_FACES.iter().enumerate() {
                            let tx = (k % 2) as f32 * 0.5;
                            let ty = (k / 2) as f32 * 0.5;
                            let tile_bias = Mat4::from_cols(
                                Vec4::new(0.25, 0.0, 0.0, 0.0),
                                Vec4::new(0.0, -0.25, 0.0, 0.0),
                                Vec4::new(0.0, 0.0, 1.0, 0.0),
                                Vec4::new(tx + 0.25, ty + 0.25, 0.0, 1.0),
                            );
                            let view = shadow_look_at_rh_dir(entry.light_pos, dir, Vec3::Y);
                            entry.face_world_to_atlas[k] = tile_bias * proj * view;
                        }
                    }
                    BakedShadowKind::Spot => {
                        entry.light_pos = l.position;
                        entry.light_dir = l.direction;
                        let proj =
                            perspective_rh_d3d11(entry.spot_fov_rad, 1.0, entry.near, entry.far);
                        let view =
                            shadow_look_at_rh_dir(entry.light_pos, entry.light_dir, Vec3::Y);
                        entry.face_world_to_atlas[0] = tex_bias * proj * view;
                    }
                    BakedShadowKind::Plane => {
                        entry.light_pos = l.position + l.direction * 0.45;
                        let (_, shadow_dir, _, m_world_skew) = compute_plane_skew(l, eval_env);
                        let [hx, hy] = entry.plane_half_extents;
                        let proj = ortho_rh_d3d11(-hx, hx, -hy, hy, entry.near, entry.far);
                        let up = (m_world_skew * Vec3::Y).normalize_or(entry.light_up);
                        let view = shadow_look_at_rh_dir(entry.light_pos, shadow_dir, up);
                        entry.light_dir = shadow_dir;
                        entry.light_up = up;
                        entry.face_world_to_atlas[0] = tex_bias * proj * view;
                    }
                }
            }

            unsafe {
                ctx.ClearDepthStencilView(&entry.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
                ctx.OMSetRenderTargets(None, Some(&entry.dsv));
            }
            match entry.kind {
                BakedShadowKind::Omni => {
                    let proj =
                        perspective_rh_d3d11(TETRA_FOV_DEG.to_radians(), 1.0, entry.near, entry.far);
                    for (face_idx, &dir) in TETRA_FACES.iter().enumerate() {
                        let vp = D3D11_VIEWPORT {
                            TopLeftX: (face_idx % 2) as f32 * entry.tile_size as f32,
                            TopLeftY: (face_idx / 2) as f32 * entry.tile_size as f32,
                            Width: entry.tile_size as f32,
                            Height: entry.tile_size as f32,
                            MinDepth: 0.0,
                            MaxDepth: 1.0,
                        };
                        let view = shadow_look_at_rh_dir(entry.light_pos, dir, Vec3::Y);
                        render_depth_batches(
                            ctx,
                            vp,
                            view,
                            proj,
                            shaders,
                            rs_shadow_back,
                            rs_shadow_none,
                            cb_shadow_proj,
                            cb_instancing,
                            instance_scratch,
                            &mut active_indices,
                            batches,
                            show_furniture,
                            entry.owner_furniture_id,
                        )?;
                    }
                }
                BakedShadowKind::Spot => {
                    let vp = D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: entry.tile_size as f32,
                        Height: entry.tile_size as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    };
                    let proj = perspective_rh_d3d11(entry.spot_fov_rad, 1.0, entry.near, entry.far);
                    let view = shadow_look_at_rh_dir(entry.light_pos, entry.light_dir, Vec3::Y);
                    render_depth_batches(
                        ctx,
                        vp,
                        view,
                        proj,
                        shaders,
                        rs_shadow_back,
                        rs_shadow_none,
                        cb_shadow_proj,
                        cb_instancing,
                        instance_scratch,
                        &mut active_indices,
                        batches,
                        show_furniture,
                        entry.owner_furniture_id,
                    )?;
                }
                BakedShadowKind::Plane => {
                    let vp = D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: entry.tile_size as f32,
                        Height: entry.tile_size as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    };
                    let [hx, hy] = entry.plane_half_extents;
                    let proj = ortho_rh_d3d11(-hx, hx, -hy, hy, entry.near, entry.far);
                    let view =
                        shadow_look_at_rh_dir(entry.light_pos, entry.light_dir, entry.light_up);
                    render_depth_batches(
                        ctx,
                        vp,
                        view,
                        proj,
                        shaders,
                        rs_shadow_back,
                        rs_shadow_none,
                        cb_shadow_proj,
                        cb_instancing,
                        instance_scratch,
                        &mut active_indices,
                        batches,
                        show_furniture,
                        entry.owner_furniture_id,
                    )?;
                }
            }
        }

        unsafe {
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(all_covered)
    }
}

/// Computes `(ray_local, world_dir, incidence_cos, m_world_skew)` for a `PlaneLight` (`Shape == 3`).
///
/// Matches FFXIV 7.58 `0x1402CF7E0`:
/// - `TimeAdjusted` (`PostColor[0] != 0`): `M_skew = RotMat(DirLight) * inv(RotMat(Plane))`
/// - Fixed skew: `M_skew = RotX(skew.x) * RotY(skew.y)` (in radians)
/// - `M_world_skew = M_skew * RotMat(Plane)`, `incidence_cos = clamp(M_skew[2][2], 0, 1)`
pub fn compute_plane_skew(
    light: &SceneLight,
    eval_env: &EvaluatedEnv,
) -> (Vec3, Vec3, f32, glam::Mat3) {
    let px = light.world.x_axis.truncate().normalize_or(Vec3::X);
    let py = light.world.y_axis.truncate().normalize_or(Vec3::Y);
    let pz = light.world.z_axis.truncate().normalize_or(Vec3::Z);
    let plane_rot = glam::Mat3::from_cols(px, py, pz);

    let (m_skew, m_world_skew) = if light.follows_directional_light {
        let dz = (-eval_env.sun_dir).normalize_or(pz);
        let up_ref = if dz.y.abs() < 0.99 { Vec3::Y } else { Vec3::Z };
        let dx = up_ref.cross(dz).normalize_or(px);
        let dy = dz.cross(dx).normalize_or(py);
        let dir_rot = glam::Mat3::from_cols(dx, dy, dz);
        (plane_rot.transpose() * dir_rot, dir_rot)
    } else {
        // Row-vector DX `RotX(rx) * RotY(ry)` equals col-vector `RotY(ry) * RotX(rx)` for +Z ray.
        let m_skew = glam::Mat3::from_rotation_y(light.flat_skew_rad[1])
            * glam::Mat3::from_rotation_x(light.flat_skew_rad[0]);
        (m_skew, plane_rot * m_skew)
    };

    let ray_local = (m_skew * Vec3::Z).normalize_or(Vec3::Z);
    let world_dir = (m_world_skew * Vec3::Z).normalize_or(pz);
    let incidence_cos = ray_local.z.clamp(0.0, 1.0);
    (ray_local, world_dir, incidence_cos, m_world_skew)
}

pub fn pack_omni_shadow_param(entry: &BakedLocalShadow, inv_cam_view: Mat4) -> [u8; 672] {
    let mut rows = [[0.0f32; 4]; 42];
    let face_count = if entry.kind == BakedShadowKind::Omni { 4 } else { 1 };
    for k in 0..face_count {
        let view_to_atlas = entry.face_world_to_atlas[k] * inv_cam_view;
        write_mat4_rows(&mut rows, k * 4, view_to_atlas, 4);
        rows[17 + k] = entry.face_uv_minmax[k];
    }
    rows[16] = entry.resolution;

    let mut out = [0u8; 672];
    out.copy_from_slice(cast_slice(&rows));
    out
}

#[cfg(test)]
pub fn tetrahedral_face_for_dir(dir: Vec3) -> usize {
    let mut best_k = 0usize;
    let mut best_dot = f32::NEG_INFINITY;
    for (k, &n) in TETRA_FACES.iter().enumerate() {
        let d = dir.dot(n);
        if d > best_dot {
            best_dot = d;
            best_k = k;
        }
    }
    best_k
}

#[cfg(test)]
pub fn d3d11_cubemap_face_dir(face: usize, u: f32, v: f32) -> Vec3 {
    match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    }
    .normalize()
}

pub fn shadow_look_at_rh_dir(eye: Vec3, forward_dir: Vec3, up: Vec3) -> Mat4 {
    let f = forward_dir.normalize_or(Vec3::NEG_Y);
    let ref_up = if f.cross(up).length_squared() < 1e-6 {
        Vec3::Z
    } else {
        up
    };
    let s = f.cross(ref_up).normalize();
    let u = s.cross(f);
    Mat4::from_rows(
        Vec4::new(s.x, s.y, s.z, -s.dot(eye)),
        Vec4::new(u.x, u.y, u.z, -u.dot(eye)),
        Vec4::new(-f.x, -f.y, -f.z, f.dot(eye)),
        Vec4::new(0.0, 0.0, 0.0, 1.0),
    )
}

/// Right-handed forward-Z (`[0, 1]`) D3D11 perspective projection for shadow maps (`-near -> 0.0`, `-far -> 1.0`).
pub fn perspective_rh_d3d11(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y_rad * 0.5).tan();
    let inv_span = 1.0 / (far - near).max(0.01);
    Mat4::from_cols(
        Vec4::new(f / aspect.max(0.01), 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -far * inv_span, -1.0),
        Vec4::new(0.0, 0.0, -(far * near) * inv_span, 0.0),
    )
}

fn ortho_rh_d3d11(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
    let inv_w = 1.0 / (right - left);
    let inv_h = 1.0 / (top - bottom);
    let inv_d = 1.0 / (far - near).max(0.01);
    Mat4::from_cols(
        Vec4::new(2.0 * inv_w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 * inv_h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -inv_d, 0.0),
        Vec4::new(
            -(right + left) * inv_w,
            -(top + bottom) * inv_h,
            -near * inv_d,
            1.0,
        ),
    )
}

fn create_omni_shadow_entry(
    device: &ID3D11Device,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
) -> Result<BakedLocalShadow> {
    let primary = tier0_slot.is_some();
    let (atlas_size, tile_size) = if primary {
        (OMNI_ATLAS_PRIMARY_SIZE, OMNI_TILE_PRIMARY_SIZE)
    } else {
        (OMNI_ATLAS_SECONDARY_SIZE, OMNI_TILE_SECONDARY_SIZE)
    };
    let (dsv, srv) = create_depth_target(device, atlas_size)?;
    let (near, far) = compute_shadow_near_far(l);
    let fov = TETRA_FOV_DEG.to_radians();
    let proj = perspective_rh_d3d11(fov, 1.0, near, far);
    let inset = 1.5 / atlas_size as f32;

    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    for (k, &dir) in TETRA_FACES.iter().enumerate() {
        let tx = (k % 2) as f32 * 0.5;
        let ty = (k / 2) as f32 * 0.5;
        let tile_bias = Mat4::from_cols(
            Vec4::new(0.25, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.25, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(tx + 0.25, ty + 0.25, 0.0, 1.0),
        );
        let view = shadow_look_at_rh_dir(l.position, dir, Vec3::Y);
        face_world_to_atlas[k] = tile_bias * proj * view;
        face_uv_minmax[k] = [tx + inset, ty + inset, tx + 0.5 - inset, ty + 0.5 - inset];
    }

    Ok(BakedLocalShadow {
        kind: BakedShadowKind::Omni,
        light_idx,
        tier0_slot,
        fade: 0.0,
        dsv,
        srv,
        tile_size,
        resolution: [
            atlas_size as f32,
            atlas_size as f32,
            1.0 / atlas_size as f32,
            1.0 / atlas_size as f32,
        ],
        face_world_to_atlas,
        face_uv_minmax,
        light_pos: l.position,
        light_dir: Vec3::NEG_Y,
        light_up: Vec3::Y,
        spot_fov_rad: fov,
        plane_half_extents: [1.0, 1.0],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
    })
}

fn create_spot_shadow_entry(
    device: &ID3D11Device,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
) -> Result<BakedLocalShadow> {
    let (dsv, srv) = create_depth_target(device, SPOT_SHADOW_SIZE)?;
    let (near, far) = compute_shadow_near_far(l);
    let outer_deg = (l.spot_angle_deg + l.spot_cone_falloff_deg.max(0.0)).clamp(15.0, 150.0);
    let spot_fov_rad = (outer_deg + 4.0).to_radians();
    let proj = perspective_rh_d3d11(spot_fov_rad, 1.0, near, far);
    let view = shadow_look_at_rh_dir(l.position, l.direction, Vec3::Y);
    let tex_bias = Mat4::from_cols(
        Vec4::new(0.5, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -0.5, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(0.5, 0.5, 0.0, 1.0),
    );
    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    face_world_to_atlas[0] = tex_bias * proj * view;
    let inset = 1.5 / SPOT_SHADOW_SIZE as f32;
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    face_uv_minmax[0] = [inset, inset, 1.0 - inset, 1.0 - inset];

    Ok(BakedLocalShadow {
        kind: BakedShadowKind::Spot,
        light_idx,
        tier0_slot,
        fade: 0.0,
        dsv,
        srv,
        tile_size: SPOT_SHADOW_SIZE,
        resolution: [
            SPOT_SHADOW_SIZE as f32,
            SPOT_SHADOW_SIZE as f32,
            1.0 / SPOT_SHADOW_SIZE as f32,
            1.0 / SPOT_SHADOW_SIZE as f32,
        ],
        face_world_to_atlas,
        face_uv_minmax,
        light_pos: l.position,
        light_dir: l.direction,
        light_up: Vec3::Y,
        spot_fov_rad,
        plane_half_extents: [1.0, 1.0],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
    })
}

fn create_plane_shadow_entry(
    device: &ID3D11Device,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
) -> Result<BakedLocalShadow> {
    let (dsv, srv) = create_depth_target(device, PLANE_SHADOW_SIZE)?;
    let (near, far) = compute_shadow_near_far(l);
    let f = (l.spot_cone_falloff_deg / 50.0).max(0.0001);
    let hx = 0.5 * (l.plane_extents[0] + 2.0 * f);
    let hy = 0.5 * (l.plane_extents[1] + 2.0 * f);
    let eye = l.position + l.direction * 0.45;
    let default_env = crate::assets::env::ZoneEnvironment::default().evaluate(12.0);
    let (_, shadow_dir, _, m_world_skew) = compute_plane_skew(l, &default_env);
    let up = (m_world_skew * Vec3::Y).normalize_or(Vec3::Y);
    let proj = ortho_rh_d3d11(-hx, hx, -hy, hy, near, far);
    let view = shadow_look_at_rh_dir(eye, shadow_dir, up);
    let tex_bias = Mat4::from_cols(
        Vec4::new(0.5, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -0.5, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(0.5, 0.5, 0.0, 1.0),
    );
    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    face_world_to_atlas[0] = tex_bias * proj * view;
    let inset = 1.5 / PLANE_SHADOW_SIZE as f32;
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    face_uv_minmax[0] = [inset, inset, 1.0 - inset, 1.0 - inset];

    Ok(BakedLocalShadow {
        kind: BakedShadowKind::Plane,
        light_idx,
        tier0_slot,
        fade: 0.0,
        dsv,
        srv,
        tile_size: PLANE_SHADOW_SIZE,
        resolution: [
            PLANE_SHADOW_SIZE as f32,
            PLANE_SHADOW_SIZE as f32,
            1.0 / PLANE_SHADOW_SIZE as f32,
            1.0 / PLANE_SHADOW_SIZE as f32,
        ],
        face_world_to_atlas,
        face_uv_minmax,
        light_pos: eye,
        light_dir: shadow_dir,
        light_up: up,
        spot_fov_rad: 0.0,
        plane_half_extents: [hx, hy],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
    })
}

fn create_depth_target(
    device: &ID3D11Device,
    size: u32,
) -> Result<(ID3D11DepthStencilView, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    let tex = tex.unwrap();

    let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D32_FLOAT,
        ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    dsv_desc.Anonymous.Texture2D.MipSlice = 0;
    let mut dsv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateDepthStencilView(&tex, Some(&dsv_desc), Some(&mut dsv))?;
    }

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    srv_desc.Anonymous.Texture2D.MipLevels = 1;
    let mut srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;
    }

    Ok((dsv.unwrap(), srv.unwrap()))
}

#[expect(clippy::too_many_arguments, reason = "remediation: extract a shared local shadow depth draw context")]
fn render_depth_batches(
    ctx: &ID3D11DeviceContext,
    vp: D3D11_VIEWPORT,
    light_view: Mat4,
    light_proj: Mat4,
    shaders: &ShaderCache,
    rs_shadow_back: &ID3D11RasterizerState,
    rs_shadow_none: &ID3D11RasterizerState,
    cb_shadow_proj: &ID3D11Buffer,
    cb_instancing: &ID3D11Buffer,
    instance_scratch: &mut [f32],
    active_indices: &mut Vec<usize>,
    batches: &[PreparedBatch],
    show_furniture: bool,
    owner_furniture_id: Option<u32>,
) -> Result<()> {
    let proj_t = light_proj.transpose();
    update_dyn(ctx, cb_shadow_proj, cast_slice(&proj_t.to_cols_array()))?;
    let light_frustum = Frustum::from_view_proj(light_proj * light_view);
    let mut cur_cutout = false;
    // SAFETY: The viewport is borrowed for the call and each bound pipeline state belongs to the context device.
    unsafe {
        ctx.RSSetViewports(Some(&[vp]));
        ctx.VSSetShader(&shaders.shadow_depth_vs, None);
        ctx.PSSetShader(None, None);
        ctx.VSSetConstantBuffers(
            0,
            Some(&[Some(cb_shadow_proj.clone()), Some(cb_instancing.clone())]),
        );
    }

    for batch in batches {
        if batch.mesh_index_count == 0 || batch.is_transparent {
            continue;
        }
        if !batch.any_always_visible
            && !light_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            continue;
        }
        active_indices.clear();
        for (i, inst) in batch.instances.iter().enumerate() {
            if inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && !should_exclude_self_shadow(owner_furniture_id, inst.owner_furniture_id)
                && (show_furniture || !inst.is_furniture)
                && (inst.always_visible || light_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
            {
                active_indices.push(i);
            }
        }
        if active_indices.is_empty() {
            continue;
        }
        let rs = if batch.two_sided {
            rs_shadow_none
        } else {
            rs_shadow_back
        };
        let cutout_setup = if batch.uses_discard {
            batch
                .shadow_cutout_layout
                .as_ref()
                .zip(batch.cutout_srv.as_ref())
                .zip(batch.cutout_sampler.as_ref())
        } else {
            None
        };
        // SAFETY: The three vertex bindings have three matching strides and offsets, all borrowed for the bind call.
        unsafe {
            ctx.RSSetState(rs);
            if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                if !cur_cutout {
                    ctx.VSSetShader(&shaders.shadow_cutout_vs, None);
                    ctx.PSSetShader(&shaders.shadow_cutout_ps, None);
                    cur_cutout = true;
                }
                ctx.IASetInputLayout(cutout_layout);
                ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
            } else {
                if cur_cutout {
                    ctx.VSSetShader(&shaders.shadow_depth_vs, None);
                    ctx.PSSetShader(None, None);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    cur_cutout = false;
                }
                ctx.IASetInputLayout(&batch.shadow_layout);
            }
            let vbs = [
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
                Some(batch.vb.clone()),
            ];
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(batch.vb_strides.as_ptr()),
                Some(batch.vb_offsets.as_ptr()),
            );
            ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
        }

        for chunk in active_indices.chunks(33) {
            instance_scratch.fill(0.0);
            for (ci, &inst_idx) in chunk.iter().enumerate() {
                let inst = &batch.instances[inst_idx];
                let mv_t = (light_view * inst.world).transpose();
                let off = ci * 24;
                instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                instance_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
                instance_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
            }
            update_dyn(ctx, cb_instancing, cast_slice(instance_scratch))?;
            // SAFETY: Mesh index ranges come from the prepared batch; each draw uses at most the 33 uploaded transforms.
            unsafe {
                ctx.DrawIndexedInstanced(
                    batch.mesh_index_count,
                    chunk.len() as u32,
                    batch.mesh_start_index,
                    0,
                    0,
                );
            }
        }
    }
    if cur_cutout {
        // SAFETY: The resource-slot slice is valid for the duration of the context call.
        unsafe {
            ctx.PSSetShader(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.VSSetShader(&shaders.shadow_depth_vs, None);
        }
    }
    Ok(())
}

fn update_dyn(ctx: &ID3D11DeviceContext, buf: &ID3D11Buffer, data: &[u8]) -> Result<()> {
    let mut mapped = windows::Win32::Graphics::Direct3D11::D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: The caller packs at most the destination constant buffer size; the successful write mapping is separate from data and is unmapped after copying.
    unsafe {
        ctx.Map(
            buf,
            0,
            windows::Win32::Graphics::Direct3D11::D3D11_MAP_WRITE_DISCARD,
            0,
            Some(&mut mapped),
        )?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}
