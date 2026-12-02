mod bank;
mod refresh;
mod submission;
pub use bank::ShadowChanges;
pub(super) use bank::{OmniShadowBank, ShadowScene};
pub(super) use submission::ShadowDepthPass;
mod selection;
pub use selection::step_shadow_fade;
#[cfg(test)]
pub use selection::{
    DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS, light_includes_furniture_casters, light_signed_distance,
    meets_retail_shadow_intensity_cutoff, rank_shadow_candidates, select_dynamic_shadow_slots,
};

#[cfg(any(test, feature = "test-hooks"))]
pub mod test_hooks {
    pub use super::bank::{OmniShadowBank, ShadowChanges, ShadowScene, target_spec_for_light};
    pub use super::selection::{
        assign_ranked, rank_visible_shadow_candidates, rank_visible_shadow_candidates_for_env,
    };
    pub use super::submission::ShadowWriter;
    pub type ShadowTexture = super::ShadowTexture;

    pub fn create_depth_target(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        size: u32,
    ) -> anyhow::Result<ShadowTexture> {
        super::create_depth_target(device, size)
    }

    pub fn create_black_cube_array_srv(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    ) -> anyhow::Result<(
        windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
        windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
    )> {
        crate::renderer::d3d_helpers::create_black_cube_array_srv(device)
    }
}

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_SHADER_RESOURCE, D3D11_CLEAR_DEPTH,
    D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11RasterizerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R16_UNORM,
    DXGI_SAMPLE_DESC,
};

use crate::assets::env::EvaluatedEnv;
use crate::renderer::PreparedBatch;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::culling::Frustum;
use crate::renderer::shaders::ShaderCache;
use crate::renderer::types::BatchInstance;
use crate::scene::{SceneLight, SceneLightShape};
use windows::core::Interface;

/// Retail `ShadowManager` (`0x1402BC870..0x1402BEF40`): max 20 active local shadow slots
/// (Tier 0: slots `0..4`, Tier 1: slots `4..20`).
pub const MAX_OMNI_SHADOWS: usize = 20;
pub const SHADOW_FADE_DURATION_SEC: f32 = 0.4;
pub const MAX_LOCAL_SHADOW_DISTANCE: f32 = 200.0;
/// Retail `ShadowManager::UpdateShadows` (`0x1402BC870:1976-2016`, `0x140238500`):
/// indoor (`cam_dist <= 40m`) `D16_UNORM` hardware rasterizer `DepthBias` = `6` ULPs.
pub const LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16: i32 = 6;
const OMNI_ATLAS_PRIMARY_SIZE: u32 = 2048;
const OMNI_TILE_PRIMARY_SIZE: u32 = 1024;
const OMNI_ATLAS_SECONDARY_SIZE: u32 = 1024;
const OMNI_TILE_SECONDARY_SIZE: u32 = 512;
// Retail `RTM+352` (2x2 4096^2 @ High = 2048/slot) & `RTM+560` (8x2 8192x2048 @ High = 1024/slot):
// single-face `Spot` and `Plane` slots occupy the full Tier-0 (`2048`) or Tier-1 (`1024`) slot.
const SINGLE_FACE_PRIMARY_SIZE: u32 = 2048;
const SINGLE_FACE_SECONDARY_SIZE: u32 = 1024;
// UV clamp inset (in atlas texels) matching retail `0x1402C7439` (`1.5 / size`) and the 9-tap
// rotated Poisson-disk PCF kernel reach (`max_offset = 0.98px + 0.5px` bilinear = `1.48px <= 1.5px`).
const LOCAL_SHADOW_PCF_UV_INSET_TEXELS: f32 = 1.5;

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
    pub face_frustums: [Frustum; 4],
    pub light_pos: Vec3,
    pub light_dir: Vec3,
    pub light_up: Vec3,
    pub spot_fov_rad: f32,
    pub plane_half_extents: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub owner_furniture_id: Option<u32>,
    pub is_chandelier: bool,
    pub include_furniture_casters: bool,
}

/// Retail `ShadowManager::UpdateShadows` (`0x1402BC870:1976-2016`, `0x140238500`):
/// computes uniform `D16_UNORM` rasterizer `DepthBias` from camera distance (`<= 40m -> 6`, `>= 400m -> 131`).
pub fn local_shadow_depth_bias_d16(cam_dist: f32) -> i32 {
    let t = if cam_dist.is_finite() {
        ((cam_dist - 40.0) / 360.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bias_f = 0.0001 + (0.002 - 0.0001) * t;
    let half_rounded = half::f16::from_f32(bias_f).to_f32();
    (half_rounded * 65_536.0) as i32
}

/// Native regular BG and replacement meshes feed this material selector to
/// the shadow raster writer (7.58 0x1402e0674, 0x1402e09e5, 0x14028c842).
/// Selector zero clears the cull bit even when the color pass culls backfaces.
pub fn local_shadow_two_sided(
    category: crate::assets::mdl::MeshCategory,
    main_two_sided: bool,
    shadow_selector: u32,
) -> bool {
    use crate::assets::mdl::MeshCategory::{Main, MaterialChange};
    main_two_sided || (matches!(category, Main | MaterialChange) && shadow_selector == 0)
}

/// Returns true for `Flat` time-adjusted window lights that are currently inactive
/// (nighttime or sun behind the window normal) and should neither bake nor claim shadow slots.
pub(super) fn is_dormant_window_light(l: &SceneLight, env: &EvaluatedEnv) -> bool {
    l.shape == SceneLightShape::Flat
        && l.follows_directional_light
        && (!env.is_day || compute_plane_skew(l, env).2 <= 0.001)
}

/// Excludes a furniture lamp's own geometry from its local shadow map so internal domes
/// (e.g., Jellyfish `fun_b0_m0710a.mdl`) do not self-occlude their point light.
pub fn should_exclude_self_shadow(light_owner: Option<u32>, inst_owner: Option<u32>) -> bool {
    light_owner.is_some() && inst_owner == light_owner
}

/// Computes retail `ShadowPlaneNear` / `ShadowPlaneFar` (`near >= 0.1`, `Line` adds `0.5 * sx`).
pub fn compute_shadow_near_far(l: &SceneLight) -> (f32, f32) {
    let near = if l.shadow_plane_near.is_finite() {
        l.shadow_plane_near.max(0.1)
    } else {
        0.1
    };
    let limit = match l.shape {
        SceneLightShape::Line => l.effective_range + 0.5 * l.plane_extents[0],
        SceneLightShape::Flat => l.effective_range.min(l.clip_bounds.max.z),
        _ => l.effective_range,
    };
    let far = limit.min(64.0).max(near + 0.1);
    (near, far)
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
    let face_count = if entry.kind == BakedShadowKind::Omni {
        4
    } else {
        1
    };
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
    target: ShadowTexture,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
) -> BakedLocalShadow {
    let primary = tier0_slot.is_some();
    let (atlas_size, tile_size) = if primary {
        (OMNI_ATLAS_PRIMARY_SIZE, OMNI_TILE_PRIMARY_SIZE)
    } else {
        (OMNI_ATLAS_SECONDARY_SIZE, OMNI_TILE_SECONDARY_SIZE)
    };
    let (dsv, srv) = target;
    let (near, far) = compute_shadow_near_far(l);
    let fov = TETRA_FOV_DEG.to_radians();
    let proj = perspective_rh_d3d11(fov, 1.0, near, far);
    let inset = LOCAL_SHADOW_PCF_UV_INSET_TEXELS / atlas_size as f32;

    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    let mut face_frustums = [Frustum {
        planes: [Vec4::ZERO; 6],
    }; 4];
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
        let vp = proj * view;
        face_world_to_atlas[k] = tile_bias * vp;
        face_uv_minmax[k] = [tx + inset, ty + inset, tx + 0.5 - inset, ty + 0.5 - inset];
        face_frustums[k] = Frustum::from_view_proj(vp);
    }

    BakedLocalShadow {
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
        face_frustums,
        light_pos: l.position,
        light_dir: Vec3::NEG_Y,
        light_up: Vec3::Y,
        spot_fov_rad: fov,
        plane_half_extents: [1.0, 1.0],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
        include_furniture_casters: true,
    }
}

fn create_spot_shadow_entry(
    target: ShadowTexture,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
) -> BakedLocalShadow {
    let shadow_size = if tier0_slot.is_some() {
        SINGLE_FACE_PRIMARY_SIZE
    } else {
        SINGLE_FACE_SECONDARY_SIZE
    };
    let (dsv, srv) = target;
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
    let vp = proj * view;
    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    face_world_to_atlas[0] = tex_bias * vp;
    let inset = LOCAL_SHADOW_PCF_UV_INSET_TEXELS / shadow_size as f32;
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    face_uv_minmax[0] = [inset, inset, 1.0 - inset, 1.0 - inset];
    let mut face_frustums = [Frustum {
        planes: [Vec4::ZERO; 6],
    }; 4];
    face_frustums[0] = Frustum::from_view_proj(vp);

    BakedLocalShadow {
        kind: BakedShadowKind::Spot,
        light_idx,
        tier0_slot,
        fade: 0.0,
        dsv,
        srv,
        tile_size: shadow_size,
        resolution: [
            shadow_size as f32,
            shadow_size as f32,
            1.0 / shadow_size as f32,
            1.0 / shadow_size as f32,
        ],
        face_world_to_atlas,
        face_uv_minmax,
        face_frustums,
        light_pos: l.position,
        light_dir: l.direction,
        light_up: Vec3::Y,
        spot_fov_rad,
        plane_half_extents: [1.0, 1.0],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
        include_furniture_casters: true,
    }
}

/// Retail `Camera_OmniShadow` (`0x1402654C0..0x1402657F5`): `child[0]` builds
/// `OrthoRH(width = diag, height = diag, near, far)`, so each half-extent is `0.5 * diag`.
pub(crate) fn plane_shadow_half_extent([x, y]: [f32; 2], falloff_deg: f32) -> f32 {
    let border = 2.0 * (falloff_deg / 50.0).max(0.0001);
    0.5 * (x + border).hypot(y + border)
}

fn create_plane_shadow_entry(
    target: ShadowTexture,
    light_idx: usize,
    l: &SceneLight,
    tier0_slot: Option<usize>,
    env: &EvaluatedEnv,
) -> BakedLocalShadow {
    let shadow_size = if tier0_slot.is_some() {
        SINGLE_FACE_PRIMARY_SIZE
    } else {
        SINGLE_FACE_SECONDARY_SIZE
    };
    let (dsv, srv) = target;
    let (near, far) = compute_shadow_near_far(l);
    let half_extent = plane_shadow_half_extent(l.plane_extents, l.spot_cone_falloff_deg);
    // Camera_OmniShadow builds the flat view from the spatial origin (7.58 0x140264AF4).
    let eye = l.position;
    let (_, shadow_dir, _, m_world_skew) = compute_plane_skew(l, env);
    let up = (m_world_skew * Vec3::Y).normalize_or(Vec3::Y);
    let proj = ortho_rh_d3d11(
        -half_extent,
        half_extent,
        -half_extent,
        half_extent,
        near,
        far,
    );
    let view = shadow_look_at_rh_dir(eye, shadow_dir, up);
    let tex_bias = Mat4::from_cols(
        Vec4::new(0.5, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -0.5, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(0.5, 0.5, 0.0, 1.0),
    );
    let vp = proj * view;
    let mut face_world_to_atlas = [Mat4::IDENTITY; 4];
    face_world_to_atlas[0] = tex_bias * vp;
    let inset = LOCAL_SHADOW_PCF_UV_INSET_TEXELS / shadow_size as f32;
    let mut face_uv_minmax = [[0.0f32; 4]; 4];
    face_uv_minmax[0] = [inset, inset, 1.0 - inset, 1.0 - inset];
    let mut face_frustums = [Frustum {
        planes: [Vec4::ZERO; 6],
    }; 4];
    face_frustums[0] = Frustum::from_view_proj(vp);

    BakedLocalShadow {
        kind: BakedShadowKind::Plane,
        light_idx,
        tier0_slot,
        fade: 0.0,
        dsv,
        srv,
        tile_size: shadow_size,
        resolution: [
            shadow_size as f32,
            shadow_size as f32,
            1.0 / shadow_size as f32,
            1.0 / shadow_size as f32,
        ],
        face_world_to_atlas,
        face_uv_minmax,
        face_frustums,
        light_pos: eye,
        light_dir: shadow_dir,
        light_up: up,
        spot_fov_rad: 0.0,
        plane_half_extents: [half_extent; 2],
        near,
        far,
        owner_furniture_id: l.owner_furniture_id,
        is_chandelier: l.is_chandelier,
        include_furniture_casters: true,
    }
}

type ShadowTexture = (ID3D11DepthStencilView, ID3D11ShaderResourceView);

fn create_depth_target(
    device: &ID3D11Device,
    size: u32,
) -> Result<(ID3D11DepthStencilView, ID3D11ShaderResourceView)> {
    // Retail `sub_1402D9D30` / `sub_140218340:110-118` (`0x5140`): local shadow depth targets
    // use `R16_TYPELESS` with `D16_UNORM` DSV and `R16_UNORM` SRV.
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16_TYPELESS,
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
        Format: DXGI_FORMAT_D16_UNORM,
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
        Format: DXGI_FORMAT_R16_UNORM,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasterFilter {
    All,
    StaticOnly,
    DynamicOnly,
}

impl CasterFilter {
    pub fn matches_instance(self, inst: &BatchInstance) -> bool {
        match self {
            Self::All => true,
            Self::StaticOnly => {
                !inst.is_animated && inst.object_behavior.is_none() && !inst.shadow_dynamic
            }
            Self::DynamicOnly => {
                inst.is_animated || inst.object_behavior.is_some() || inst.shadow_dynamic
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ShadowBindCache {
    rs_two_sided: Option<bool>,
    cutout: bool,
    layout: usize,
    vb: usize,
    vb_strides: [u32; 3],
    vb_offsets: [u32; 3],
    ib: usize,
    srv: usize,
    samp: usize,
}

impl ShadowBindCache {
    pub(super) fn bind_batch(
        &mut self,
        ctx: &ID3D11DeviceContext,
        shaders: &ShaderCache,
        rs_shadow_back: &ID3D11RasterizerState,
        rs_shadow_none: &ID3D11RasterizerState,
        batch: &PreparedBatch,
    ) {
        if self.rs_two_sided != Some(batch.local_shadow_two_sided) {
            let rs = if batch.local_shadow_two_sided {
                rs_shadow_none
            } else {
                rs_shadow_back
            };
            // SAFETY: Both rasterizer states belong to this context's device.
            unsafe {
                ctx.RSSetState(rs);
            }
            self.rs_two_sided = Some(batch.local_shadow_two_sided);
        }

        let cutout_setup = if batch.uses_discard {
            batch
                .shadow_cutout_layout
                .as_ref()
                .zip(batch.cutout_srv.as_ref())
                .zip(batch.cutout_sampler.as_ref())
        } else {
            None
        };

        // SAFETY: All bound layouts, shaders, SRVs, samplers, and buffers belong to this device
        // and match the prepared batch's vertex streams and u16 index buffer.
        unsafe {
            if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                if !self.cutout {
                    ctx.VSSetShader(&shaders.shadow_cutout_vs, None);
                    ctx.PSSetShader(&shaders.shadow_cutout_ps, None);
                    self.cutout = true;
                }
                let layout_ptr = cutout_layout.as_raw() as usize;
                if self.layout != layout_ptr {
                    ctx.IASetInputLayout(cutout_layout);
                    self.layout = layout_ptr;
                }
                let srv_ptr = srv.as_raw() as usize;
                if self.srv != srv_ptr {
                    ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    self.srv = srv_ptr;
                }
                let samp_ptr = samp.as_raw() as usize;
                if self.samp != samp_ptr {
                    ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
                    self.samp = samp_ptr;
                }
            } else {
                if self.cutout {
                    ctx.VSSetShader(&shaders.shadow_depth_vs, None);
                    ctx.PSSetShader(None, None);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    self.cutout = false;
                    self.srv = 0;
                }
                let layout_ptr = batch.shadow_layout.as_raw() as usize;
                if self.layout != layout_ptr {
                    ctx.IASetInputLayout(&batch.shadow_layout);
                    self.layout = layout_ptr;
                }
            }

            let vb_ptr = batch.vb.as_raw() as usize;
            if self.vb != vb_ptr
                || self.vb_strides != batch.vb_strides
                || self.vb_offsets != batch.vb_offsets
            {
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
                self.vb = vb_ptr;
                self.vb_strides = batch.vb_strides;
                self.vb_offsets = batch.vb_offsets;
            }

            let ib_ptr = batch.ib.as_raw() as usize;
            if self.ib != ib_ptr {
                ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                self.ib = ib_ptr;
            }
        }
    }

    pub(super) fn finish(&mut self, ctx: &ID3D11DeviceContext, shaders: &ShaderCache) {
        if self.cutout {
            // SAFETY: Restoring depth-only VS and unbinding PS/SRV[0] leaves the context clean.
            unsafe {
                ctx.PSSetShader(None, None);
                ctx.PSSetShaderResources(0, Some(&[None]));
                ctx.VSSetShader(&shaders.shadow_depth_vs, None);
            }
            self.cutout = false;
            self.srv = 0;
        }
    }
}

pub(super) fn collect_light_candidate_batches(
    batches: &[PreparedBatch],
    entry: &BakedLocalShadow,
    show_furniture: bool,
    filter: CasterFilter,
    out: &mut Vec<usize>,
) {
    out.clear();
    let face_count = if entry.kind == BakedShadowKind::Omni {
        4
    } else {
        1
    };
    for (bi, batch) in batches.iter().enumerate() {
        if batch.mesh_index_count == 0 || batch.is_transparent {
            continue;
        }
        if !batch.any_always_visible
            && !entry.face_frustums[..face_count]
                .iter()
                .any(|f| f.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max))
        {
            continue;
        }
        let has_caster = batch.instances.iter().any(|inst| {
            inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && filter.matches_instance(inst)
                && !should_exclude_self_shadow(entry.owner_furniture_id, inst.owner_furniture_id)
                && ((show_furniture && entry.include_furniture_casters) || !inst.is_furniture)
        });
        if has_caster {
            out.push(bi);
        }
    }
    out.sort_unstable_by_key(|&bi| {
        let b = &batches[bi];
        (
            b.uses_discard,
            b.local_shadow_two_sided,
            b.vb.as_raw() as usize,
            b.ib.as_raw() as usize,
        )
    });
}

pub(super) struct ShadowFaceState<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub shaders: &'a ShaderCache,
    pub rs_shadow_back: &'a ID3D11RasterizerState,
    pub rs_shadow_none: &'a ID3D11RasterizerState,
    pub cb_instancing: &'a ID3D11Buffer,
    pub instance_scratch: &'a mut [f32],
    pub batches: &'a [PreparedBatch],
    pub show_furniture: bool,
    pub entry: &'a BakedLocalShadow,
    pub filter: CasterFilter,
    pub cand_len: usize,
}

pub(super) fn render_depth_face(
    state: &mut ShadowFaceState<'_>,
    cache: &mut ShadowBindCache,
    vp: D3D11_VIEWPORT,
    light_view: Mat4,
    light_frustum: &Frustum,
    indices: &mut Vec<usize>,
) -> Result<()> {
    // SAFETY: The viewport slice lives through the RSSetViewports call.
    unsafe {
        state.ctx.RSSetViewports(Some(&[vp]));
    }
    let entry = state.entry;
    let filter = state.filter;
    let cand_len = state.cand_len;

    for ci in 0..cand_len {
        let batch_idx = indices[ci];
        let batch = &state.batches[batch_idx];
        if !batch.any_always_visible
            && !light_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
        {
            continue;
        }
        indices.truncate(cand_len);
        for (i, inst) in batch.instances.iter().enumerate() {
            if inst.visible
                && !inst.is_chandelier
                && inst.cast_omni_shadow
                && filter.matches_instance(inst)
                && !should_exclude_self_shadow(entry.owner_furniture_id, inst.owner_furniture_id)
                && ((state.show_furniture && entry.include_furniture_casters) || !inst.is_furniture)
                && (inst.always_visible
                    || light_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
            {
                indices.push(i);
            }
        }
        if indices.len() == cand_len {
            continue;
        }
        cache.bind_batch(
            state.ctx,
            state.shaders,
            state.rs_shadow_back,
            state.rs_shadow_none,
            batch,
        );

        let active = &indices[cand_len..];
        for chunk in active.chunks(33) {
            for (slot, &inst_idx) in chunk.iter().enumerate() {
                let inst = &batch.instances[inst_idx];
                let mv_t = (light_view * inst.world).transpose();
                let off = slot * 24;
                state.instance_scratch[off..off + 4].copy_from_slice(&mv_t.x_axis.to_array());
                state.instance_scratch[off + 4..off + 8].copy_from_slice(&mv_t.y_axis.to_array());
                state.instance_scratch[off + 8..off + 12].copy_from_slice(&mv_t.z_axis.to_array());
            }
            let used_floats = chunk.len() * 24 - 12;
            update_dyn(
                state.ctx,
                state.cb_instancing,
                cast_slice(&state.instance_scratch[..used_floats]),
            )?;
            // SAFETY: Mesh index ranges come from the prepared batch; each draw uses at most the 33 uploaded transforms.
            unsafe {
                state.ctx.DrawIndexedInstanced(
                    batch.mesh_index_count,
                    chunk.len() as u32,
                    batch.mesh_start_index,
                    0,
                    0,
                );
            }
        }
    }
    indices.truncate(cand_len);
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
