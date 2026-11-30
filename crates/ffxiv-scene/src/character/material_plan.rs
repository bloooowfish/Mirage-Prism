//! Pure CPU character constant-buffer packing, colorset 2-channel dye application, and
//! `character*.shpk` pass/key selection (zero D3D11/Win32/app imports).

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::assets::chara::cmp::{CustomizeParameterBytes, HumanCmp};
use crate::assets::chara::color_set::{COLORSET_HALF_COUNT, ColorSetData, ColorSetFormat};
use crate::assets::chara::stm::StmFile;
use crate::assets::mdl::RawVertexElement;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{
    NodePass, PASS_BG_GLASS, PASS_COMPOSITE, PASS_G_OPAQUE, PASS_SEMITRANSPARENCY, ShpkPackage,
};

/// Default retail FFXIV `CharaLight` GraphicsSettings slider (`0..=100`, SystemConfig `0x20` = `100`).
pub const DEFAULT_CHARA_LIGHT: f32 = 100.0;

/// Standard character G-Buffer / Forward subview tuple `[xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")]`.
pub const CHARA_SUBVIEW_MAIN: [u32; 2] = [0xB18F_E63D, 0xF43B_2F35];

/// Character `SceneKey` for rigid vs skinned vertex shader selection.
pub const SCENE_KEY_SKINNING: u32 = 0xA5A1_910D;
pub const SCENE_VAL_SKINNING_RIGID: u32 = 0x4123_B1A3;
pub const SCENE_VAL_SKINNING_SKINNED: u32 = 0x9C14_C8E9;

/// Character `SceneKey` for optional hair/cloth anisotropy `TANGENT0` (`usage == 5`).
pub const SCENE_KEY_FLOW_TANGENT: u32 = 0xCD14_84E7;
pub const SCENE_VAL_FLOW_TANGENT_ON: u32 = 0x2601_F093;

/// Retail `.mtrl` constant ID for `g_AlphaThreshold` (`ffxiv_crc("g_AlphaThreshold")`,
/// verified in `Material::Create` at `0x140266998..0x1402669b4` via `0x142149260`).
pub const MAT_PARAM_ALPHA_THRESHOLD: u32 = 0x29AC_0223;

/// Character `SceneKey` (`ApplyAlphaClip`) enabling PS alpha-test (`discard_nz` against `cb0[0].w`)
/// when [`material_uses_alpha_clip`] is true (verified in `ModelRenderer::Render` `0x140283018` on
/// `character.shpk` PS[28], `characterlegacy.shpk` PS[24], `skin.shpk` PS[30], and `hair.shpk`).
const SCENE_KEY_ALPHA_TEST: u32 = 0xDCFC_844E;
const SCENE_VAL_ALPHA_TEST_ON: u32 = 0x59C4_E6DB;

/// Returns `true` when retail Global 7.58 enables `ApplyAlphaClipOn` (`0xDCFC844E -> 0x59C4E6DB`)
/// for `mtrl`, matching `Material::Create` (`0x140266998..0x1402669b4`) and
/// `ModelRenderer::Render` (`0x140283018..0x140283069`):
/// - Excludes `characterstockings.shpk` (`RenderManager+0x10A90`, index 48).
/// - Enables alpha-clip iff the `.mtrl` declares `g_AlphaThreshold` (`0x29AC0223`) with a finite
///   value strictly greater than `0.0` (e.g. `skin.shpk` face materials with `material_flags = 0x0D`
///   and `g_AlphaThreshold = 0.5`, which clip forehead gems and facial scars via `fac_base.a`).
#[must_use]
pub fn material_uses_alpha_clip(mtrl: &MtrlFile) -> bool {
    let shpk_lower = mtrl.shpk_name.to_ascii_lowercase();
    if shpk_lower == "characterstockings.shpk" || shpk_lower.ends_with("/characterstockings.shpk") {
        return false;
    }
    mtrl.constants.iter().any(|&(id, off, size)| {
        id == MAT_PARAM_ALPHA_THRESHOLD
            && size >= 4
            && mtrl
                .shader_values
                .get(off..off + 4)
                .and_then(|s| s.try_into().ok())
                .map(f32::from_le_bytes)
                .is_some_and(|v| v.is_finite() && v > 0.0)
    })
}

/// Character `g_InstanceParameter` constant buffer (176 bytes, RDEF-verified across all 16
/// `character*.shpk` packages). Note: both `iris_param[0]` (left eye) and `iris_param[1]` (right
/// eye) MUST default to `[1, 1, 1, 0]` or `iris.shpk` collapses right-eye iris UVs to `NaN`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct InstanceParameterBytes {
    pub mul_color: [f32; 4],
    pub env_parameter: [f32; 4],
    pub diffuse_specular: [f32; 4],
    pub rim: [f32; 4],
    pub wetness: [f32; 4],
    pub wind: [f32; 4],
    pub prev_wind: [f32; 4],
    pub iris_param: [[f32; 4]; 2],
    pub param: [f32; 4],
    pub head_up_vector: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<InstanceParameterBytes>() == 176);

impl InstanceParameterBytes {
    #[must_use]
    pub fn default_with_view_up(view_up: Vec3) -> Self {
        let up = view_up.normalize_or(Vec3::Y);
        Self {
            mul_color: [1.0, 1.0, 1.0, 1.0],
            env_parameter: [0.0, 0.0, 0.0, 1.0],
            diffuse_specular: [0.0; 4],
            rim: [0.0; 4],
            wetness: [0.0; 4],
            wind: [0.0; 4],
            prev_wind: [0.0; 4],
            iris_param: [[1.0, 1.0, 1.0, 0.0]; 2],
            param: [0.0; 4],
            head_up_vector: [up.x, up.y, up.z, 0.0],
        }
    }

    #[must_use]
    pub fn with_camera_light(mut self, diffuse_specular: [f32; 4], rim: [f32; 4]) -> Self {
        self.diffuse_specular = diffuse_specular;
        self.rim = rim;
        self
    }
}

/// Computes retail Global 7.58 `g_InstanceParameter.m_CameraLight` (`m_DiffuseSpecular`, `m_Rim`),
/// matching `ffxiv_dx11.exe` `0x14025F040` (`CharaLight 0..=100` -> `ModelRenderer+0x568/+0x56C`)
/// and `ComputeCameraLight` (`0x14042C2C0..0x14042C5F3`, defaults `0x140424BB0..0x140424F60`).
#[must_use]
pub fn compute_camera_light(
    chara_light_0_to_100: f32,
    amb_color: [f32; 3],
    fixed_ambient: bool,
    sky_vis: f32,
    env_dir_scale: f32,
) -> ([f32; 4], [f32; 4]) {
    let slider = (chara_light_0_to_100.clamp(0.0, 100.0) / 100.0) * 0.8 + 0.2;
    let u = if slider > 0.2 {
        0.2 + (slider - 0.2) * 0.5
    } else {
        slider
    };
    let amb_luma =
        (0.29891 * amb_color[0] + 0.58661 * amb_color[1] + 0.11448 * amb_color[2]).max(0.0);
    if fixed_ambient {
        let scale = (40.0 * amb_luma).clamp(0.60, 1.0);
        let su = scale * u;
        let rim_xy = su * 0.3 * 0.14;
        (
            [0.15 * su, 0.15 * su, 0.15 * su, 0.17 * su],
            [rim_xy, 0.9, rim_xy, scale * 0.8],
        )
    } else {
        let sv = sky_vis.clamp(0.0, 1.0);
        let v = 1.0 - (1.0 - sv) * (1.0 - sv);
        let s_dir = v * env_dir_scale.max(0.0) + (1.0 - v);
        let k = 20.0 * v + 40.0 * (1.0 - v);
        let scale = (k * s_dir * amb_luma).clamp(0.10, 1.0);
        let su = scale * u;
        let rim_xy = su * 0.3 * 0.264;
        (
            [0.75 * su, 0.75 * su, 0.75 * su, 0.85 * su],
            [rim_xy, 0.9, rim_xy, scale * 0.8],
        )
    }
}

/// Character `g_ModelParameter` (16 B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ModelParameterBytes {
    pub params: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<ModelParameterBytes>() == 16);

/// Character `g_MaterialParameterDynamic` (16 B, default `[1, 1, 1, 0]`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MaterialParameterDynamicBytes {
    pub params: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<MaterialParameterDynamicBytes>() == 16);

impl Default for MaterialParameterDynamicBytes {
    fn default() -> Self {
        Self {
            params: [1.0, 1.0, 1.0, 0.0],
        }
    }
}

/// Character `g_DecalColor` (16 B).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct DecalColorBytes {
    pub rgba: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<DecalColorBytes>() == 16);

/// Character `g_ConnectionVertex` (16 B, required by `skin.shpk` VS).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ConnectionVertexBytes {
    pub data: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<ConnectionVertexBytes>() == 16);

/// Character `g_WorldViewMatrix` (`row_major float3x4[2]`, 96 B, rigid fallback).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct WorldViewMatrixBytes {
    pub current: [[f32; 4]; 3],
    pub previous: [[f32; 4]; 3],
}

const _: () = assert!(std::mem::size_of::<WorldViewMatrixBytes>() == 96);

impl WorldViewMatrixBytes {
    #[must_use]
    pub fn from_mats(curr_world_view: Mat4, prev_world_view: Mat4) -> Self {
        let pack3 = |m: Mat4| -> [[f32; 4]; 3] {
            let t = m.transpose();
            [
                t.x_axis.to_array(),
                t.y_axis.to_array(),
                t.z_axis.to_array(),
            ]
        };
        Self {
            current: pack3(curr_world_view),
            previous: pack3(prev_world_view),
        }
    }
}

/// Character draw stage classification derived from `.mtrl`'s `.shpk` name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CharaDrawStage {
    /// Standard 5-MRT opaque / alpha-cutout G-Buffer (`character`, `characterlegacy`, `skin`, `hair`, `iris`, etc.).
    OpaqueGBuffer,
    /// Facial tattoo / eyebrow G-Buffer overlay writing `SV_Target2` only with alpha blend.
    OverlayTattoo,
    /// Eyelid ambient occlusion G-Buffer overlay writing `SV_Target1, SV_Target2` with multiplicative blend.
    OverlayOcclusion,
    /// Post-composite forward refracting/translucent pass (`characterglass`, `charactertransparency`).
    ForwardGlass,
}

#[must_use]
pub fn classify_chara_shader(shpk_name: &str) -> CharaDrawStage {
    let lower = shpk_name.to_ascii_lowercase();
    if lower.ends_with("charactertattoo.shpk") {
        CharaDrawStage::OverlayTattoo
    } else if lower.ends_with("characterocclusion.shpk") {
        CharaDrawStage::OverlayOcclusion
    } else if lower.ends_with("characterglass.shpk")
        || lower.ends_with("charactertransparency.shpk")
    {
        CharaDrawStage::ForwardGlass
    } else {
        CharaDrawStage::OpaqueGBuffer
    }
}

/// Returns `true` when the mesh vertex declaration carries `usage == 5` (`TANGENT0` anisotropy flow).
#[must_use]
pub fn mesh_has_flow_tangent(elements: &[RawVertexElement]) -> bool {
    elements.iter().any(|el| el.vertex_usage == 5)
}

/// Builds per-mesh character `SceneKey` overrides:
/// - `0xA5A1910D -> 0x9C14C8E9` (Skinned) or `0x4123B1A3` (Rigid)
/// - `0xCD1484E7 -> 0x2601F093` (Flow `TANGENT0`) ONLY when mesh declares `usage == 5`
#[must_use]
pub fn build_chara_scene_overrides(skinned: bool, has_flow_tangent: bool) -> Vec<(u32, u32)> {
    let mut ov = Vec::with_capacity(2);
    ov.push((
        SCENE_KEY_SKINNING,
        if skinned {
            SCENE_VAL_SKINNING_SKINNED
        } else {
            SCENE_VAL_SKINNING_RIGID
        },
    ));
    if has_flow_tangent {
        ov.push((SCENE_KEY_FLOW_TANGENT, SCENE_VAL_FLOW_TANGENT_ON));
    }
    ov
}

fn select_chara_pass_with_ids(
    pkg: &ShpkPackage,
    pass_ids: &[u32],
    skinned: bool,
    has_flow_tangent: bool,
    alpha_test: bool,
    mtrl_keys: &[(u32, u32)],
) -> Option<NodePass> {
    let base = build_chara_scene_overrides(skinned, has_flow_tangent);
    let mut with_alpha = base.clone();
    with_alpha.push((SCENE_KEY_ALPHA_TEST, SCENE_VAL_ALPHA_TEST_ON));
    let no_flow = build_chara_scene_overrides(skinned, false);
    let mut no_flow_alpha = no_flow.clone();
    no_flow_alpha.push((SCENE_KEY_ALPHA_TEST, SCENE_VAL_ALPHA_TEST_ON));

    let attempts = if alpha_test {
        [with_alpha, no_flow_alpha, base, no_flow]
    } else {
        // Keep `with_alpha` fallback for `hair.shpk`, whose nodes only exist with ALPHA_TEST_ON.
        [base, with_alpha, no_flow, no_flow_alpha]
    };
    for &pass_id in pass_ids {
        for ov in &attempts {
            if let Some(pass) = pkg.select_pass_by_id(ov, mtrl_keys, pass_id) {
                return Some(pass);
            }
        }
        if let Some(pass) = pkg.select_pass_by_id(&[], mtrl_keys, pass_id) {
            return Some(pass);
        }
    }
    None
}

/// Selects the exact `PASS_G_OPAQUE` (`0x03AC862E`) or `PASS_BG_GLASS` (`0xC885BBD3`) `NodePass`
/// for a character shader stage using `CHARA_SUBVIEW_MAIN` (`[0xB18FE63D, 0xF43B2F35]`).
/// When `alpha_test` is true ([`material_uses_alpha_clip`]), prefers the alpha-test variant
/// (`0xDCFC844E -> 0x59C4E6DB`) first so alpha-cutout layers (e.g. `skin.shpk` forehead gems &
/// facial scars, `m0966` eyelid shadow shell, fur/lace cards) discard cleanly instead of writing
/// opaque boxes into the G-Buffer.
#[must_use]
pub fn select_chara_pass_for_stage(
    pkg: &ShpkPackage,
    stage: CharaDrawStage,
    skinned: bool,
    has_flow_tangent: bool,
    alpha_test: bool,
    mtrl_keys: &[(u32, u32)],
) -> Option<NodePass> {
    let pass_ids: &[u32] = match stage {
        CharaDrawStage::ForwardGlass => &[PASS_BG_GLASS, PASS_SEMITRANSPARENCY],
        CharaDrawStage::OpaqueGBuffer
        | CharaDrawStage::OverlayTattoo
        | CharaDrawStage::OverlayOcclusion => &[PASS_G_OPAQUE],
    };
    select_chara_pass_with_ids(
        pkg,
        pass_ids,
        skinned,
        has_flow_tangent,
        alpha_test,
        mtrl_keys,
    )
}

/// Selects the per-material retail `PASS_COMPOSITE` (`0x955C0B73`) `NodePass` for opaque character
/// shaders (`skin`, `character`, `characterlegacy`, `hair`, `iris`, etc.) using `CHARA_SUBVIEW_MAIN`.
#[must_use]
pub fn select_chara_composite_pass(
    pkg: &ShpkPackage,
    skinned: bool,
    has_flow_tangent: bool,
    alpha_test: bool,
    mtrl_keys: &[(u32, u32)],
) -> Option<NodePass> {
    select_chara_pass_with_ids(
        pkg,
        &[PASS_COMPOSITE],
        skinned,
        has_flow_tangent,
        alpha_test,
        mtrl_keys,
    )
}

/// Builds the 8×32 `RGBA16F` (`[u16; 1024]`) colorset payload for `g_SamplerTable` from an `.mtrl`,
/// applying Dawntrail 2-channel (`stainingtemplate_gud.stm`) or Legacy (`stainingtemplate.stm`)
/// dye transforms when `stain0 != 0 || stain1 != 0`.
#[must_use]
pub fn build_colorset_table_halfs(
    mtrl: &MtrlFile,
    stm_gud: Option<&StmFile>,
    stm_legacy: Option<&StmFile>,
    stain0: u8,
    stain1: u8,
) -> Option<[u16; COLORSET_HALF_COUNT]> {
    let cs = ColorSetData::parse(&mtrl.data_set, mtrl.data_flags)
        .ok()
        .flatten()?;
    if stain0 == 0 && stain1 == 0 {
        return Some(cs.base_table);
    }
    let use_legacy_stm = cs.format == ColorSetFormat::Legacy16x4
        || mtrl
            .shpk_name
            .to_ascii_lowercase()
            .ends_with("characterlegacy.shpk");
    let stm = if use_legacy_stm { stm_legacy } else { stm_gud };
    Some(match stm {
        Some(table) => cs.apply_stains(table, stain0, stain1),
        None => cs.base_table,
    })
}

/// Per-actor CPU constant buffer set derived once at spawn / appearance update.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterActorCbPlan {
    pub customize: CustomizeParameterBytes,
    pub decal_color: DecalColorBytes,
    pub model_param: ModelParameterBytes,
    pub material_dynamic: MaterialParameterDynamicBytes,
    pub connection_vertex: ConnectionVertexBytes,
}

impl CharacterActorCbPlan {
    #[must_use]
    pub fn from_customize(cmp: Option<&HumanCmp>, customize_raw: &[u8; 26]) -> Self {
        let (customize, decal_rgba) = match cmp {
            Some(c) => (
                c.build_customize_parameter(customize_raw),
                c.build_decal_color(customize_raw),
            ),
            None => (
                CustomizeParameterBytes {
                    skin_color: [0.65, 0.45, 0.35, 0.5],
                    lip_color: [0.0; 4],
                    main_color: [0.08, 0.05, 0.03, 1.0],
                    mesh_color: [0.08, 0.05, 0.03, 0.0],
                    left_color: [0.1, 0.25, 0.5, 0.0],
                    right_color: [0.1, 0.25, 0.5, 0.0],
                    option_color0: [0.05, 0.04, 0.03, 1.0],
                },
                [0.0; 4],
            ),
        };
        Self {
            customize,
            decal_color: DecalColorBytes { rgba: decal_rgba },
            model_param: ModelParameterBytes::default(),
            material_dynamic: MaterialParameterDynamicBytes::default(),
            connection_vertex: ConnectionVertexBytes::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::xiv_crc;

    #[test]
    fn quick_no_assets_chara_material_plan_constants_and_cb() {
        assert_eq!(
            CHARA_SUBVIEW_MAIN,
            [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")]
        );
        let inst = InstanceParameterBytes::default_with_view_up(Vec3::Y);
        assert_eq!(inst.mul_color, [1.0; 4]);
        assert_eq!(inst.env_parameter, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(inst.iris_param, [[1.0, 1.0, 1.0, 0.0]; 2]);
        assert_eq!(inst.head_up_vector, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            MaterialParameterDynamicBytes::default().params,
            [1.0, 1.0, 1.0, 0.0]
        );

        assert_eq!(
            classify_chara_shader("character.shpk"),
            CharaDrawStage::OpaqueGBuffer
        );
        assert_eq!(
            classify_chara_shader("skin.shpk"),
            CharaDrawStage::OpaqueGBuffer
        );
        assert_eq!(
            classify_chara_shader("shader/sm5/shpk/charactertattoo.shpk"),
            CharaDrawStage::OverlayTattoo
        );
        assert_eq!(
            classify_chara_shader("characterocclusion.shpk"),
            CharaDrawStage::OverlayOcclusion
        );
        assert_eq!(
            classify_chara_shader("characterglass.shpk"),
            CharaDrawStage::ForwardGlass
        );

        let no_flow = [RawVertexElement {
            stream: 0,
            offset: 0,
            vertex_type: 8,
            vertex_usage: 6,
            usage_index: 0,
        }];
        let with_flow = [
            no_flow[0],
            RawVertexElement {
                stream: 1,
                offset: 16,
                vertex_type: 8,
                vertex_usage: 5,
                usage_index: 0,
            },
        ];
        assert!(!mesh_has_flow_tangent(&no_flow));
        assert!(mesh_has_flow_tangent(&with_flow));
        assert_eq!(
            build_chara_scene_overrides(true, false),
            vec![(SCENE_KEY_SKINNING, SCENE_VAL_SKINNING_SKINNED)]
        );
        assert_eq!(
            build_chara_scene_overrides(true, true),
            vec![
                (SCENE_KEY_SKINNING, SCENE_VAL_SKINNING_SKINNED),
                (SCENE_KEY_FLOW_TANGENT, SCENE_VAL_FLOW_TANGENT_ON),
            ]
        );
        let wv = WorldViewMatrixBytes::from_mats(Mat4::IDENTITY, Mat4::IDENTITY);
        assert_eq!(wv.current[0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(wv.current[1], [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(wv.current[2], [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn quick_no_assets_chara_camera_light_fixed_and_outdoor() {
        let eps = 1e-5;
        let assert_arr4 = |actual: [f32; 4], expected: [f32; 4]| {
            for i in 0..4 {
                assert!(
                    (actual[i] - expected[i]).abs() < eps,
                    "lane {i}: actual={} expected={}",
                    actual[i],
                    expected[i]
                );
            }
        };

        // Fixed-ambient indoor room (e.g. Estate 34000003, amb_luma >= 0.025 -> scale = 1.0).
        let bright_amb = [0.10, 0.08, 0.06];
        for (slider, u) in [(0.0f32, 0.20f32), (50.0, 0.40), (DEFAULT_CHARA_LIGHT, 0.60)] {
            let (ds, rim) = compute_camera_light(slider, bright_amb, true, 0.0, 1.0);
            assert_arr4(ds, [0.15 * u, 0.15 * u, 0.15 * u, 0.17 * u]);
            let r = 0.3 * 0.14 * u;
            assert_arr4(rim, [r, 0.9, r, 0.8]);
        }
        // Pitch-black fixed-ambient room hits the 0.60 floor (`ModelRenderer+0x4e4`).
        let (ds_floor, rim_floor) = compute_camera_light(100.0, [0.0; 3], true, 0.0, 1.0);
        assert_arr4(
            ds_floor,
            [0.15 * 0.36, 0.15 * 0.36, 0.15 * 0.36, 0.17 * 0.36],
        );
        assert_arr4(
            rim_floor,
            [0.3 * 0.14 * 0.36, 0.9, 0.3 * 0.14 * 0.36, 0.8 * 0.60],
        );

        // Outdoor non-fixed ambient (`fixed_ambient == false`, `sky_vis = 1.0`, `amb_luma >= 0.05` -> scale = 1.0).
        for (slider, u) in [(0.0f32, 0.20f32), (50.0, 0.40), (100.0, 0.60)] {
            let (ds, rim) = compute_camera_light(slider, [0.2, 0.2, 0.2], false, 1.0, 1.0);
            assert_arr4(ds, [0.75 * u, 0.75 * u, 0.75 * u, 0.85 * u]);
            let r = 0.3 * 0.264 * u;
            assert_arr4(rim, [r, 0.9, r, 0.8]);
        }
        // Dark non-fixed zone hits the 0.10 floor (`ModelRenderer+0x4e0`).
        let (ds_dark, rim_dark) = compute_camera_light(100.0, [0.0; 3], false, 1.0, 1.0);
        assert_arr4(
            ds_dark,
            [0.75 * 0.06, 0.75 * 0.06, 0.75 * 0.06, 0.85 * 0.06],
        );
        assert_arr4(
            rim_dark,
            [0.3 * 0.264 * 0.06, 0.9, 0.3 * 0.264 * 0.06, 0.8 * 0.10],
        );

        let inst = InstanceParameterBytes::default_with_view_up(Vec3::Y)
            .with_camera_light(ds_floor, rim_floor);
        assert_eq!(inst.diffuse_specular, ds_floor);
        assert_eq!(inst.rim, rim_floor);
    }

    fn mock_mtrl_with_alpha_threshold(
        shpk_name: &str,
        material_flags: u32,
        threshold: Option<f32>,
    ) -> MtrlFile {
        let (constants, shader_values) = match threshold {
            Some(v) => (
                vec![(MAT_PARAM_ALPHA_THRESHOLD, 0, 4)],
                v.to_le_bytes().to_vec(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        MtrlFile {
            shpk_name: shpk_name.to_owned(),
            texture_paths: Vec::new(),
            texture_flags: Vec::new(),
            shader_keys: Vec::new(),
            constants,
            samplers: Vec::new(),
            shader_values,
            material_flags,
            has_additional_data: false,
            data_flags: 0,
            data_set: Vec::new(),
        }
    }

    #[test]
    fn quick_no_assets_chara_alpha_clip_matches_retail_rule() {
        // Retail human faces (`mt_c0801f0001_fac_a.mtrl`): mflags=0x0D (& 0x10 == 0), g_AlphaThreshold=0.5 -> ON
        let face_skin = mock_mtrl_with_alpha_threshold("skin.shpk", 0x0D, Some(0.5));
        assert!(material_uses_alpha_clip(&face_skin));

        // Retail human body (`mt_c0101b0001_a.mtrl`): mflags=0x0D, g_AlphaThreshold=0.0 -> OFF
        let body_skin = mock_mtrl_with_alpha_threshold("skin.shpk", 0x0D, Some(0.0));
        assert!(!material_uses_alpha_clip(&body_skin));

        // Retail explicit exclusion (`RenderManager+0x10A90` index 48): characterstockings.shpk -> OFF even when > 0
        let stockings_base =
            mock_mtrl_with_alpha_threshold("characterstockings.shpk", 0x0D, Some(0.5));
        assert!(!material_uses_alpha_clip(&stockings_base));
        let stockings_full = mock_mtrl_with_alpha_threshold(
            "shader/sm5/shpk/characterstockings.shpk",
            0x1D,
            Some(0.5),
        );
        assert!(!material_uses_alpha_clip(&stockings_full));

        // Retail monster/equipment (`m0966` character.shpk & characterlegacy.shpk): g_AlphaThreshold=0.5 -> ON
        let m0966_a = mock_mtrl_with_alpha_threshold("character.shpk", 0x11, Some(0.5));
        assert!(material_uses_alpha_clip(&m0966_a));
        let m0966_b = mock_mtrl_with_alpha_threshold("character.shpk", 0x00, Some(0.5));
        assert!(material_uses_alpha_clip(&m0966_b));

        // Absent or non-finite threshold -> OFF
        let iris = mock_mtrl_with_alpha_threshold("iris.shpk", 0x0D, None);
        assert!(!material_uses_alpha_clip(&iris));
        let nan_mtrl = mock_mtrl_with_alpha_threshold("skin.shpk", 0x0D, Some(f32::NAN));
        assert!(!material_uses_alpha_clip(&nan_mtrl));
    }
}
