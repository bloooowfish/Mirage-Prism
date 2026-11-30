use glam::{Mat4, Vec3};

use crate::assets::avfx::AvfxUvSet;

/// Retail `g_VS_ViewProjectionMatrix` / `g_VS_ProjectionInverseMatrix` / `g_PS_ViewProjectionInverseMatrix` (64B).
pub fn pack_apricot_mat4(m: Mat4) -> [[f32; 4]; 4] {
    m.to_cols_array_2d()
}

/// Retail `g_VS_PerInstanceParameters` (`0x3AA5C7E1`, 96B = 6 `float4`s).
pub fn pack_apricot_per_instance(
    world: Mat4,
    depth_offset: f32,
    color_sqrt: [f32; 4],
) -> [[f32; 4]; 6] {
    let cols = world.to_cols_array_2d();
    [
        cols[0],
        cols[1],
        cols[2],
        cols[3],
        [depth_offset, 0.0, 0.0, 0.0],
        color_sqrt,
    ]
}

/// Retail `g_PS_DocumentParameters` (`0x3AC51127`, 80B = 5 `float4`s).
pub fn pack_apricot_document_params(
    w: f32,
    h: f32,
    soft_range: f32,
    modulate_rgba: [f32; 4],
    fog_param: [f32; 4],
    cam_param: [f32; 4],
) -> [[f32; 4]; 5] {
    [
        [
            w.max(1.0),
            h.max(1.0),
            1.0 / w.max(1.0),
            soft_range.max(0.05),
        ],
        [w.max(1.0), h.max(1.0), 0.0, 0.0],
        modulate_rgba,
        fog_param,
        [
            cam_param[0],
            cam_param[1],
            cam_param[2],
            if cam_param[3] == 0.0 {
                1.0
            } else {
                cam_param[3]
            },
        ],
    ]
}

/// Retail `g_PS_ModelSpecificParameters` (`0x1FEBF18F`, 96B = 6 `float4`s).
pub fn pack_apricot_model_specific(
    cam_pos: Vec3,
    fresnel_enabled: bool,
    fresnel_exp: f32,
    edge_rgba: [f32; 4],
    center_rgba: [f32; 4],
    world_pos: Vec3,
    viewport_uv: [f32; 2],
) -> [[f32; 4]; 6] {
    [
        [cam_pos.x, cam_pos.y, cam_pos.z, 1.0],
        if fresnel_enabled {
            [cam_pos.x, cam_pos.y, cam_pos.z, fresnel_exp]
        } else {
            [0.0, 0.0, 1.0, 0.0]
        },
        if fresnel_enabled { edge_rgba } else { [1.0; 4] },
        if fresnel_enabled {
            center_rgba
        } else {
            [1.0; 4]
        },
        [world_pos.x, world_pos.y, world_pos.z, 1.0],
        [viewport_uv[0], viewport_uv[1], 0.0, 0.0],
    ]
}

/// Retail `g_PS_ModelLightParameters` (`0x988D1ABE`, 112B = 7 `float4`s).
pub fn pack_apricot_model_light_params(
    ambient_sqrt: [f32; 3],
    dir_toward_surface: Vec3,
    dir_color_sqrt: [f32; 3],
    pt0: Option<(Vec3, [f32; 3], f32)>,
    pt1: Option<(Vec3, [f32; 3], f32)>,
) -> [[f32; 4]; 7] {
    let pack_pt = |pt: Option<(Vec3, [f32; 3], f32)>| -> ([f32; 4], [f32; 4]) {
        match pt {
            Some((pos, col, range)) => (
                [pos.x, pos.y, pos.z, 0.0],
                [col[0], col[1], col[2], range.max(0.01)],
            ),
            None => ([0.0; 4], [0.0, 0.0, 0.0, 1.0]),
        }
    };
    let (p0a, p0b) = pack_pt(pt0);
    let (p1a, p1b) = pack_pt(pt1);
    [
        [ambient_sqrt[0], ambient_sqrt[1], ambient_sqrt[2], 1.0],
        [
            dir_toward_surface.x,
            dir_toward_surface.y,
            dir_toward_surface.z,
            0.0,
        ],
        [dir_color_sqrt[0], dir_color_sqrt[1], dir_color_sqrt[2], 0.0],
        p0a,
        p0b,
        p1a,
        p1b,
    ]
}

/// Retail `g_PS_UvTransform` (`0x22F9941B`, 128B = 8 `float4`s = 4 `float2x3` using `.xyw`!).
pub fn pack_apricot_uv_transform(
    uv_sets: &[AvfxUvSet],
    frame: f32,
    _screen_refract_uv0: bool,
    _decal_centered: bool,
) -> [[f32; 4]; 8] {
    let mut out = [[0.0f32; 4]; 8];
    for i in 0..4 {
        let (sx, sy, ox, oy, rot) = if let Some(uv) = uv_sets.get(i) {
            (
                uv.scale_x.eval(frame, 1.0),
                uv.scale_y.eval(frame, 1.0),
                uv.scroll_x.eval(frame, 0.0),
                uv.scroll_y.eval(frame, 0.0),
                uv.rot.eval(frame, 0.0),
            )
        } else {
            (1.0, 1.0, 0.0, 0.0, 0.0)
        };
        let (sin_r, cos_r) = rot.sin_cos();
        let m00 = cos_r * sx;
        let m01 = -sin_r * sx;
        let m10 = sin_r * sy;
        let m11 = cos_r * sy;
        let tx = 0.5 + ox;
        let ty = 0.5 + oy;
        out[i * 2] = [m00, m01, 0.0, tx];
        out[i * 2 + 1] = [m10, m11, 0.0, ty];
    }
    out
}

/// Retail `g_PS_Parameters` (`0xABCD80A5`, 16B = `[dist_power, palette_offset, reflection_rate, normal_power]`).
pub fn pack_apricot_ps_parameters(
    dist_power: f32,
    palette_offset: f32,
    reflection_rate: f32,
    normal_power: f32,
) -> [f32; 4] {
    [dist_power, palette_offset, reflection_rate, normal_power]
}

/// Retail `g_ShadingParameters` (`0xE5267DD8`, 64B = 4 `float4`s for `apricot_lightmodel.shpk`).
pub fn pack_apricot_shading_params(
    ambient_lin: [f32; 3],
    dir_col_lin: [f32; 3],
    dir_toward_surface: Vec3,
) -> [[f32; 4]; 4] {
    [
        [ambient_lin[0], ambient_lin[1], ambient_lin[2], 1.0],
        [dir_col_lin[0], dir_col_lin[1], dir_col_lin[2], 1.0],
        [
            dir_toward_surface.x,
            dir_toward_surface.y,
            dir_toward_surface.z,
            0.0,
        ],
        [0.0, 1.0, 1.0, 0.0],
    ]
}

/// Retail `g_PS_DecalSpecificParameters` (`0x3438DAFC`, 32B = 2 `float4`s).
pub fn pack_apricot_decal_specific(
    blend_rate_rgba: [f32; 4],
    light_apply_rate: [f32; 4],
) -> [[f32; 4]; 2] {
    [blend_rate_rgba, light_apply_rate]
}

/// Retail `g_ToneMapParameter` (`0x5384C172`): `[blend, blend, curve, hdr_scale]`.
pub fn pack_apricot_tonemap_param(tm_blend: f32, tm_curve: f32, hdr_scale: f32) -> [f32; 4] {
    [tm_blend, tm_blend, tm_curve, hdr_scale]
}

/// Retail `g_PS_InstanceExtraParameters` (`0xFCAC9DDA`, 32 bytes / 2 `float4`s).
pub fn pack_apricot_instance_extra(
    fresnel_axis_mod: f32,
    calc_color: f32,
    calc_alpha: f32,
    apply_tm: f32,
    blend_state_type: f32,
) -> [[f32; 4]; 2] {
    [
        [fresnel_axis_mod, calc_color, calc_alpha, apply_tm],
        [blend_state_type, 0.0, 0.0, 0.0],
    ]
}

/// Retail `g_PS_DofCocParam` (`0x5D9CEADA`): `[lutStartZ, invRange, 0, 0]`.
pub fn pack_apricot_dof_coc_param(lut_start_z: f32, inv_range: f32) -> [f32; 4] {
    [lut_start_z, inv_range, 0.0, 0.0]
}
