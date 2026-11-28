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
    NodePass, PASS_BG_GLASS, PASS_G_OPAQUE, PASS_SEMITRANSPARENCY, ShpkPackage,
};

/// Standard character G-Buffer / Forward subview tuple `[xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")]`.
pub const CHARA_SUBVIEW_MAIN: [u32; 2] = [0xB18F_E63D, 0xF43B_2F35];

/// Character `SceneKey` for rigid vs skinned vertex shader selection.
pub const SCENE_KEY_SKINNING: u32 = 0xA5A1_910D;
pub const SCENE_VAL_SKINNING_RIGID: u32 = 0x4123_B1A3;
pub const SCENE_VAL_SKINNING_SKINNED: u32 = 0x9C14_C8E9;

/// Character `SceneKey` for optional hair/cloth anisotropy `TANGENT0` (`usage == 5`).
pub const SCENE_KEY_FLOW_TANGENT: u32 = 0xCD14_84E7;
pub const SCENE_VAL_FLOW_TANGENT_ON: u32 = 0x2601_F093;

/// Character `SceneKey` enabling PS alpha-test (`discard_nz` against `cb0[0].w`) when
/// `(mtrl.material_flags & 0x10) != 0` (verified on `character.shpk` PS[28], `characterlegacy.shpk`
/// PS[24], `skin.shpk` PS[30], and `hair.shpk` which requires it unconditionally).
const SCENE_KEY_ALPHA_TEST: u32 = 0xDCFC_844E;
const SCENE_VAL_ALPHA_TEST_ON: u32 = 0x59C4_E6DB;

/// Character `g_InstanceParameter` constant buffer (176 bytes, RDEF-verified across all 16
/// `character*.shpk` packages). Note: `iris_param[0]` MUST be non-zero `[1, 1, 1, 0]` or
/// `iris.shpk` collapses iris UVs.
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
            env_parameter: [1.0, 1.0, 1.0, 1.0],
            diffuse_specular: [0.0; 4],
            rim: [0.0; 4],
            wetness: [0.0; 4],
            wind: [0.0; 4],
            prev_wind: [0.0; 4],
            iris_param: [[1.0, 1.0, 1.0, 0.0], [0.0; 4]],
            param: [0.0; 4],
            head_up_vector: [up.x, up.y, up.z, 0.0],
        }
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

/// Selects the exact `PASS_G_OPAQUE` (`0x03AC862E`) or `PASS_BG_GLASS` (`0xC885BBD3`) `NodePass`
/// for a character shader stage using `CHARA_SUBVIEW_MAIN` (`[0xB18FE63D, 0xF43B2F35]`).
/// When `alpha_test` is true (`(mtrl.material_flags & 0x10) != 0`), prefers the alpha-test variant
/// (`0xDCFC844E -> 0x59C4E6DB`) first so alpha-cutout layers (e.g. `m0966` eyelid shadow shell,
/// fur/lace cards) discard cleanly instead of writing opaque black into the G-Buffer.
#[must_use]
pub fn select_chara_pass_for_stage(
    pkg: &ShpkPackage,
    stage: CharaDrawStage,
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
    let pass_ids: &[u32] = match stage {
        CharaDrawStage::ForwardGlass => &[PASS_BG_GLASS, PASS_SEMITRANSPARENCY],
        CharaDrawStage::OpaqueGBuffer
        | CharaDrawStage::OverlayTattoo
        | CharaDrawStage::OverlayOcclusion => &[PASS_G_OPAQUE],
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
        assert_eq!(inst.env_parameter, [1.0; 4]);
        assert_eq!(inst.iris_param[0], [1.0, 1.0, 1.0, 0.0]);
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
}
