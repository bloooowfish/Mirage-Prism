mod params;

pub use params::{
    pack_apricot_decal_specific, pack_apricot_document_params, pack_apricot_dof_coc_param,
    pack_apricot_instance_extra, pack_apricot_mat4, pack_apricot_model_light_params,
    pack_apricot_model_specific, pack_apricot_per_instance, pack_apricot_ps_parameters,
    pack_apricot_shading_params, pack_apricot_tonemap_param, pack_apricot_uv_transform,
};

use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use half::f16;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11Device,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_SINT, DXGI_SAMPLE_DESC,
};
use windows::core::s;

use super::shader::MAX_QUAD_VERTS;
use crate::assets::avfx::AvfxParticleKind;
use crate::assets::shpk::{NodePass, ShpkPackage};
use crate::assets::{FastSqPack, GameAssets};
use crate::renderer::d3d_helpers::{create_dynamic_cb, create_rt_target, dxbc_ps_output_count};
use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::compile_hlsl;

pub const APRICOT_SHPK_PATHS: [&str; 4] = [
    "shader/sm5/shpk/apricot_powder.shpk",
    "shader/sm5/shpk/apricot_shape.shpk",
    "shader/sm5/shpk/apricot_model.shpk",
    "shader/sm5/shpk/apricot_lightmodel.shpk",
];

pub const APRICOT_DECAL_SHPK_PATHS: [&str; 2] = [
    "shader/sm5/shpk/apricot_decal.shpk",
    "shader/sm5/shpk/apricot_gbuffer_decal.shpk",
];

// Retail `apricot_*.shpk` pass & scene key constants (x64 & DXBC verified).
pub const APRICOT_PASS_0: u32 = 0xC5A5_389C;

pub const APRICOT_KEY_SOFT_PARTICLE: u32 = 0x1F6F_0483;
pub const APRICOT_VAL_SOFT_OFF: u32 = 0xC27B_CF4B;
pub const APRICOT_VAL_SOFT_ON: u32 = 0xCA45_570B;

pub const APRICOT_KEY_BLEND_ENC: u32 = 0xA19D_807E;
pub const APRICOT_VAL_BLEND_DEFAULT: u32 = 0xDA31_3F25;
pub const APRICOT_VAL_BLEND_PREMUL: u32 = 0x1321_587A;
pub const APRICOT_VAL_BLEND_MULT: u32 = 0x9B8D_F63B;

pub const APRICOT_KEY_UV0_SCREEN: u32 = 0x4B77_C38D;
pub const APRICOT_VAL_UV0_SCREEN_OFF: u32 = 0x692C_A241;
pub const APRICOT_VAL_UV0_SCREEN_ON: u32 = 0x8F47_B02C;

// Retail `0x1428BAAC8..0x1428BAAE8` (`UvSetCount_Table`, `0x1403AACE0`):
pub const APRICOT_KEY_UV_SET_COUNT: u32 = 0xFD7A_2BE9;
pub const APRICOT_VAL_UV_SET_COUNT: [u32; 5] = [
    0xF00A_5F39, // UvSetCount_0
    0x870D_6FAF, // UvSetCount_1
    0x1E04_3E15, // UvSetCount_2
    0x6903_0E83, // UvSetCount_3
    0xF767_9B20, // UvSetCount_4
];

// Retail `UvPrecisionType_Table` (`High` = 0.001 int4 UV scaling for `ApricotShapeVertex`):
pub const APRICOT_KEY_UV_PRECISION: u32 = 0x9A80_A23B;
pub const APRICOT_VAL_UV_PRECISION_HIGH: u32 = 0x51D7_0427;

pub const APRICOT_KEY_LUMA_ALPHA: u32 = 0x2182_C4CC;
pub const APRICOT_VAL_LUMA_OFF: u32 = 0x6B6C_B989;
pub const APRICOT_VAL_LUMA_ON: u32 = 0x0933_F504;

pub const APRICOT_KEY_SCREEN_REFRACT: u32 = 0x38F8_1F3C;
pub const APRICOT_VAL_SCREEN_REFRACT_OFF: u32 = 0xEA22_6A56;
pub const APRICOT_VAL_SCREEN_REFRACT_ON: u32 = 0xF9F6_E7D0;

pub const APRICOT_KEY_COLOR1_UV: u32 = 0x640B_0CFA;
pub const APRICOT_VAL_COLOR1_UV: [u32; 4] = [0x5910_EB7B, 0x2E17_DBED, 0xB71E_8A57, 0xC019_BAC1];

pub const APRICOT_KEY_COLOR1_EN: u32 = 0x3045_0F85;
pub const APRICOT_VAL_COLOR1_OFF: u32 = 0x03F3_9E6F;
pub const APRICOT_VAL_COLOR1_ON: u32 = 0x2309_D835;

pub const APRICOT_KEY_COLOR2_C2A: u32 = 0x8E2B_8906;
pub const APRICOT_VAL_COLOR2_C2A_OFF: u32 = 0x81EA_64EB;
pub const APRICOT_VAL_COLOR2_C2A_ON: u32 = 0x5AA9_AE80;

pub const APRICOT_KEY_COLOR2_UV: u32 = 0x1395_DE0A;
pub const APRICOT_VAL_COLOR2_UV: [u32; 4] = [0xDF84_99D5, 0xA883_A943, 0x318A_F8F9, 0x468D_C86F];

pub const APRICOT_KEY_COLOR2_AOP: u32 = 0x4CAB_2E3A;
pub const APRICOT_VAL_COLOR2_AOP_MUL: u32 = 0x337A_817D;
pub const APRICOT_VAL_COLOR2_AOP_NONE: u32 = 0x226D_091D;
pub const APRICOT_VAL_COLOR2_AOP_MAX: u32 = 0x070E_8255;
pub const APRICOT_VAL_COLOR2_AOP_MIN: u32 = 0x3B03_BD0C;

pub const APRICOT_KEY_COLOR2_COP: u32 = 0xE9F7_12D7;
pub const APRICOT_VAL_COLOR2_COP_MUL: u32 = 0x0938_8548;
pub const APRICOT_VAL_COLOR2_COP_ADD: u32 = 0x5D20_D70E;
pub const APRICOT_VAL_COLOR2_COP_NONE: u32 = 0x74E4_8F3A;
pub const APRICOT_VAL_COLOR2_COP_SUB: u32 = 0xF838_2635;
pub const APRICOT_VAL_COLOR2_COP_MAX: u32 = 0x3D4C_8660;
pub const APRICOT_VAL_COLOR2_COP_MIN: u32 = 0x0141_B939;

pub const APRICOT_KEY_COLOR2_EN: u32 = 0x01AD_1518;
pub const APRICOT_VAL_COLOR2_OFF: u32 = 0x3A7E_A2AA;
pub const APRICOT_VAL_COLOR2_ON: u32 = 0xAD86_DFD6;

pub const APRICOT_KEY_DIST_UV: u32 = 0x2957_12ED;
pub const APRICOT_VAL_DIST_UV: [u32; 4] = [0x9FBC_8583, 0xE8BB_B515, 0x71B2_E4AF, 0x06B5_D439];

pub const APRICOT_KEY_DIST_T1: u32 = 0x9756_1751;
pub const APRICOT_VAL_DIST_T1_OFF: u32 = 0x261C_31BD;
pub const APRICOT_VAL_DIST_T1_ON: u32 = 0xA374_AA87;

pub const APRICOT_KEY_DIST_T2: u32 = 0x3121_1CE5;
pub const APRICOT_VAL_DIST_T2_OFF: u32 = 0x261C_31BD;
pub const APRICOT_VAL_DIST_T2_ON: u32 = 0xA374_AA87;

pub const APRICOT_KEY_DIST_EN: u32 = 0x83E5_D9C5;
pub const APRICOT_VAL_DIST_OFF: u32 = 0x9C3A_152B;
pub const APRICOT_VAL_DIST_ON: u32 = 0x5566_3973;

pub const APRICOT_KEY_DIST_T3: u32 = 0x00C9_0678;
pub const APRICOT_KEY_DIST_T4: u32 = 0xA6BE_0DCC;

pub const APRICOT_KEY_COLOR3_C2A: u32 = 0xEB4C_B240;
pub const APRICOT_VAL_COLOR3_C2A_OFF: u32 = 0x6EB8_D20A;
pub const APRICOT_VAL_COLOR3_C2A_ON: u32 = 0xDD0F_65C3;

pub const APRICOT_KEY_COLOR3_UV: u32 = 0x8830_9265;
pub const APRICOT_VAL_COLOR3_UV: [u32; 4] = [0x14D8_4A70, 0x63DF_7AE6, 0xFAD6_2B5C, 0x8DD1_1BCA];

pub const APRICOT_KEY_COLOR3_AOP: u32 = 0x5B83_4AFA;
pub const APRICOT_VAL_COLOR3_AOP_MUL: u32 = 0x561D_BA3B;
pub const APRICOT_VAL_COLOR3_AOP_NONE: u32 = 0xBDB7_8A83;
pub const APRICOT_VAL_COLOR3_AOP_MAX: u32 = 0x6269_B913;
pub const APRICOT_VAL_COLOR3_AOP_MIN: u32 = 0x5E64_864A;

pub const APRICOT_KEY_COLOR3_COP: u32 = 0xFEDF_7617;
pub const APRICOT_VAL_COLOR3_COP_MUL: u32 = 0x6C5F_BE0E;
pub const APRICOT_VAL_COLOR3_COP_ADD: u32 = 0x3847_EC48;
pub const APRICOT_VAL_COLOR3_COP_NONE: u32 = 0xEB3E_0CA4;
pub const APRICOT_VAL_COLOR3_COP_SUB: u32 = 0x9D5F_1D73;
pub const APRICOT_VAL_COLOR3_COP_MAX: u32 = 0x582B_BD26;
pub const APRICOT_VAL_COLOR3_COP_MIN: u32 = 0x6426_827F;

pub const APRICOT_KEY_COLOR3_EN: u32 = 0xA7DA_1EAC;
pub const APRICOT_VAL_COLOR3_OFF: u32 = 0x2D05_B6E9;
pub const APRICOT_VAL_COLOR3_ON: u32 = 0x612C_DF48;

pub const APRICOT_KEY_COLOR4_C2A: u32 = 0x0A08_14D3;
pub const APRICOT_VAL_COLOR4_C2A_OFF: u32 = 0x8F96_D86E;
pub const APRICOT_VAL_COLOR4_C2A_ON: u32 = 0xFD9D_1988;

pub const APRICOT_KEY_COLOR4_UV: u32 = 0xFCA8_7BEA;
pub const APRICOT_VAL_COLOR4_UV: [u32; 4] = [0x09DD_7AC8, 0x7EDA_4A5E, 0xE7D3_1BE4, 0x90D4_2B72];

pub const APRICOT_KEY_COLOR4_AOP: u32 = 0x3E5A_74BA;
pub const APRICOT_VAL_COLOR4_AOP_MUL: u32 = 0xB759_1CA8;
pub const APRICOT_VAL_COLOR4_AOP_NONE: u32 = 0xD450_0CDB;
pub const APRICOT_VAL_COLOR4_AOP_MAX: u32 = 0x832D_1F80;
pub const APRICOT_VAL_COLOR4_AOP_MIN: u32 = 0xBF20_20D9;

pub const APRICOT_KEY_COLOR4_COP: u32 = 0x9B06_4857;
pub const APRICOT_VAL_COLOR4_COP_MUL: u32 = 0x8D1B_189D;
pub const APRICOT_VAL_COLOR4_COP_NONE: u32 = 0x82D9_8AFC;
pub const APRICOT_VAL_COLOR4_COP_ADD: u32 = 0xD903_4ADB;
pub const APRICOT_VAL_COLOR4_COP_SUB: u32 = 0x7C1B_BBE0;
pub const APRICOT_VAL_COLOR4_COP_MAX: u32 = 0xB96F_1BB5;
pub const APRICOT_VAL_COLOR4_COP_MIN: u32 = 0x8562_24EC;

pub const APRICOT_KEY_COLOR4_EN: u32 = 0x627D_2022;
pub const APRICOT_VAL_COLOR4_OFF: u32 = 0x4964_DB20;
pub const APRICOT_VAL_COLOR4_ON: u32 = 0x6BE9_D651;

pub const APRICOT_KEY_NORMAL_UV: u32 = 0x95D3_7D89;
pub const APRICOT_VAL_NORMAL_UV: [u32; 4] = [0x5285_A598, 0x2582_950E, 0xBC8B_C4B4, 0xCB8C_F422];

pub const APRICOT_KEY_NORMAL_EN: u32 = 0x094D_2909;
pub const APRICOT_VAL_NORMAL_OFF: u32 = 0x46C8_F5DD;
pub const APRICOT_VAL_NORMAL_ON: u32 = 0xC73E_1F18;

pub const APRICOT_KEY_REFL_COP: u32 = 0xA1F5_312D;
pub const APRICOT_VAL_REFL_COP_MUL: u32 = 0xCC11_0032;
pub const APRICOT_VAL_REFL_COP_ADD: u32 = 0x9809_5274;
pub const APRICOT_VAL_REFL_COP_SUB: u32 = 0x3D11_A34F;
pub const APRICOT_VAL_REFL_COP_MAX: u32 = 0xF865_031A;

pub const APRICOT_KEY_REFL_EN: u32 = 0xFAFC_F387;
pub const APRICOT_VAL_REFL_OFF: u32 = 0x85CE_8863;
pub const APRICOT_VAL_REFL_ON: u32 = 0xCDCD_00E5;

pub const APRICOT_KEY_PALETTE_EN: u32 = 0x837F_9F33;
pub const APRICOT_VAL_PALETTE_OFF: u32 = 0x4163_B72F;
pub const APRICOT_VAL_PALETTE_ON: u32 = 0x01B8_F41C;

pub const APRICOT_KEY_MODEL_PT_LIGHT: u32 = 0x9391_070F;
pub const APRICOT_VAL_MODEL_PT_OFF: u32 = 0xA1CC_1C77;
pub const APRICOT_VAL_MODEL_PT_1: u32 = 0xA00E_7640;
pub const APRICOT_VAL_MODEL_PT_2: u32 = 0xD709_46D6;

pub const APRICOT_KEY_MODEL_DIR_LIGHT: u32 = 0x907B_83D2;
pub const APRICOT_VAL_MODEL_DIR_OFF: u32 = 0x1207_3AC9;
pub const APRICOT_VAL_MODEL_DIR_ON: u32 = 0xD6A6_22EE;

pub const APRICOT_SAMPLER_TONEMAP: u32 = 0x5925_95B8;
pub const APRICOT_SAMPLER_DOF_LUT: u32 = 0x1DDF_1E70;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApricotShpkKind {
    Powder,
    Shape,
    Model,
    LightModel,
    Decal,
    GBufferDecal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ApricotSceneRequest {
    pub blend_enc: u8, // 0=default, 1=screen/premul, 2=multiply
    pub soft_particle: bool,
    pub color1_en: bool,
    pub color1_uv: u8,
    pub color1_c2a: bool,
    pub screen_refract: bool,
    pub color2_en: bool,
    pub color2_uv: u8,
    pub color2_c2a: bool,
    pub color2_cop: i32,
    pub color2_aop: i32,
    pub color3_en: bool,
    pub color3_uv: u8,
    pub color3_c2a: bool,
    pub color3_cop: i32,
    pub color3_aop: i32,
    pub color4_en: bool,
    pub color4_uv: u8,
    pub color4_c2a: bool,
    pub color4_cop: i32,
    pub color4_aop: i32,
    pub dist_en: bool,
    pub dist_uv: u8,
    pub dist_t1: bool,
    pub dist_t2: bool,
    pub dist_t3: bool,
    pub dist_t4: bool,
    pub normal_en: bool,
    pub normal_uv: u8,
    pub refl_en: bool,
    pub refl_cop: i32,
    pub palette_en: bool,
    pub dir_light: bool,
    pub point_light_count: u8,
    pub uv_set_count: u8,
    pub uv_scale_1000: bool,
}

/// Retail `0x1403AACE0` (`JT1` at `0x1403AB4E8`): `PrVT 1/2 -> 0`, `PrVT 4 -> 1`,
/// `PrVT 3/5..13 -> Ptcl.UvSN` (clamped `0..=4`).
pub fn retail_apricot_uv_set_count(kind: AvfxParticleKind, authored_uv_sets: u8) -> u8 {
    match kind {
        AvfxParticleKind::Billboard | AvfxParticleKind::Windmill => 0,
        AvfxParticleKind::Laser => 1,
        _ => authored_uv_sets.min(4),
    }
}

fn effective_uv_set_count(kind: ApricotShpkKind, req: &ApricotSceneRequest) -> usize {
    let dist_en = req.dist_en && (req.dist_t1 || req.dist_t2 || req.dist_t3 || req.dist_t4);
    let mut min_used = 0u8;
    if req.color1_en {
        min_used = min_used.max(req.color1_uv.min(3) + 1);
    }
    if req.color2_en {
        min_used = min_used.max(req.color2_uv.min(3) + 1);
    }
    if req.color3_en {
        min_used = min_used.max(req.color3_uv.min(3) + 1);
    }
    if req.color4_en {
        min_used = min_used.max(req.color4_uv.min(3) + 1);
    }
    if dist_en {
        min_used = min_used.max(req.dist_uv.min(3) + 1);
    }
    if kind == ApricotShpkKind::Model && req.normal_en {
        min_used = min_used.max(req.normal_uv.min(3) + 1);
    }
    usize::from(req.uv_set_count.max(min_used).min(4))
}

#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "remediation: map retail Apricot keys for all render modes"
)]
pub fn build_apricot_scene_keys(
    kind: ApricotShpkKind,
    req: &ApricotSceneRequest,
) -> (Vec<(u32, u32)>, Vec<u32>) {
    let mut ov = Vec::with_capacity(32);
    let mut hard = Vec::with_capacity(14);

    let blend_val = match req.blend_enc {
        1 => APRICOT_VAL_BLEND_PREMUL,
        2 => APRICOT_VAL_BLEND_MULT,
        _ => APRICOT_VAL_BLEND_DEFAULT,
    };
    ov.push((APRICOT_KEY_BLEND_ENC, blend_val));
    hard.push(APRICOT_KEY_BLEND_ENC);

    let c1_en = req.color1_en || req.screen_refract;
    ov.push((
        APRICOT_KEY_COLOR1_EN,
        if c1_en {
            APRICOT_VAL_COLOR1_ON
        } else {
            APRICOT_VAL_COLOR1_OFF
        },
    ));
    hard.push(APRICOT_KEY_COLOR1_EN);

    ov.push((
        APRICOT_KEY_LUMA_ALPHA,
        if req.color1_c2a {
            APRICOT_VAL_LUMA_ON
        } else {
            APRICOT_VAL_LUMA_OFF
        },
    ));
    hard.push(APRICOT_KEY_LUMA_ALPHA);

    if req.uv_scale_1000 {
        ov.push((APRICOT_KEY_UV_PRECISION, APRICOT_VAL_UV_PRECISION_HIGH));
        hard.push(APRICOT_KEY_UV_PRECISION);
    }

    if matches!(
        kind,
        ApricotShpkKind::Model
            | ApricotShpkKind::LightModel
            | ApricotShpkKind::Shape
            | ApricotShpkKind::Decal
    ) {
        let uv_cnt = effective_uv_set_count(kind, req);
        ov.push((APRICOT_KEY_UV_SET_COUNT, APRICOT_VAL_UV_SET_COUNT[uv_cnt]));
    }

    if kind != ApricotShpkKind::Powder {
        let c1_uv = usize::from(req.color1_uv.min(3));
        ov.push((APRICOT_KEY_COLOR1_UV, APRICOT_VAL_COLOR1_UV[c1_uv]));

        ov.push((
            APRICOT_KEY_COLOR2_EN,
            if req.color2_en {
                APRICOT_VAL_COLOR2_ON
            } else {
                APRICOT_VAL_COLOR2_OFF
            },
        ));
        hard.push(APRICOT_KEY_COLOR2_EN);

        if req.color2_en {
            let c2_uv = usize::from(req.color2_uv.min(3));
            ov.push((APRICOT_KEY_COLOR2_UV, APRICOT_VAL_COLOR2_UV[c2_uv]));
            ov.push((
                APRICOT_KEY_COLOR2_C2A,
                if req.color2_c2a {
                    APRICOT_VAL_COLOR2_C2A_ON
                } else {
                    APRICOT_VAL_COLOR2_C2A_OFF
                },
            ));
            let cop_val = match req.color2_cop {
                1 => APRICOT_VAL_COLOR2_COP_ADD,
                2 => APRICOT_VAL_COLOR2_COP_SUB,
                3 => APRICOT_VAL_COLOR2_COP_MAX,
                4 => APRICOT_VAL_COLOR2_COP_MIN,
                5 => APRICOT_VAL_COLOR2_COP_NONE,
                _ => APRICOT_VAL_COLOR2_COP_MUL,
            };
            ov.push((APRICOT_KEY_COLOR2_COP, cop_val));
            hard.push(APRICOT_KEY_COLOR2_COP);
            let aop_val = match req.color2_aop {
                1 => APRICOT_VAL_COLOR2_AOP_MAX,
                2 => APRICOT_VAL_COLOR2_AOP_MIN,
                3 => APRICOT_VAL_COLOR2_AOP_NONE,
                _ => APRICOT_VAL_COLOR2_AOP_MUL,
            };
            ov.push((APRICOT_KEY_COLOR2_AOP, aop_val));
            hard.push(APRICOT_KEY_COLOR2_AOP);
        }

        // Color3 (`TC3` supported on Shape, Model, LightModel, Decal, GBufferDecal)
        ov.push((
            APRICOT_KEY_COLOR3_EN,
            if req.color3_en {
                APRICOT_VAL_COLOR3_ON
            } else {
                APRICOT_VAL_COLOR3_OFF
            },
        ));
        hard.push(APRICOT_KEY_COLOR3_EN);
        if req.color3_en {
            let c3_uv = usize::from(req.color3_uv.min(3));
            ov.push((APRICOT_KEY_COLOR3_UV, APRICOT_VAL_COLOR3_UV[c3_uv]));
            ov.push((
                APRICOT_KEY_COLOR3_C2A,
                if req.color3_c2a {
                    APRICOT_VAL_COLOR3_C2A_ON
                } else {
                    APRICOT_VAL_COLOR3_C2A_OFF
                },
            ));
            let cop3 = match req.color3_cop {
                1 => APRICOT_VAL_COLOR3_COP_ADD,
                2 => APRICOT_VAL_COLOR3_COP_SUB,
                3 => APRICOT_VAL_COLOR3_COP_MAX,
                4 => APRICOT_VAL_COLOR3_COP_MIN,
                5 => APRICOT_VAL_COLOR3_COP_NONE,
                _ => APRICOT_VAL_COLOR3_COP_MUL,
            };
            ov.push((APRICOT_KEY_COLOR3_COP, cop3));
            let aop3 = match req.color3_aop {
                1 => APRICOT_VAL_COLOR3_AOP_MAX,
                2 => APRICOT_VAL_COLOR3_AOP_MIN,
                3 => APRICOT_VAL_COLOR3_AOP_NONE,
                _ => APRICOT_VAL_COLOR3_AOP_MUL,
            };
            ov.push((APRICOT_KEY_COLOR3_AOP, aop3));
        }

        // Color4 (`TC4` supported on Shape, Model, LightModel, Decal)
        if kind != ApricotShpkKind::GBufferDecal {
            ov.push((
                APRICOT_KEY_COLOR4_EN,
                if req.color4_en {
                    APRICOT_VAL_COLOR4_ON
                } else {
                    APRICOT_VAL_COLOR4_OFF
                },
            ));
            hard.push(APRICOT_KEY_COLOR4_EN);
            if req.color4_en {
                let c4_uv = usize::from(req.color4_uv.min(3));
                ov.push((APRICOT_KEY_COLOR4_UV, APRICOT_VAL_COLOR4_UV[c4_uv]));
                ov.push((
                    APRICOT_KEY_COLOR4_C2A,
                    if req.color4_c2a {
                        APRICOT_VAL_COLOR4_C2A_ON
                    } else {
                        APRICOT_VAL_COLOR4_C2A_OFF
                    },
                ));
                let cop4 = match req.color4_cop {
                    1 => APRICOT_VAL_COLOR4_COP_ADD,
                    2 => APRICOT_VAL_COLOR4_COP_SUB,
                    3 => APRICOT_VAL_COLOR4_COP_MAX,
                    4 => APRICOT_VAL_COLOR4_COP_MIN,
                    5 => APRICOT_VAL_COLOR4_COP_NONE,
                    _ => APRICOT_VAL_COLOR4_COP_MUL,
                };
                ov.push((APRICOT_KEY_COLOR4_COP, cop4));
                let aop4 = match req.color4_aop {
                    1 => APRICOT_VAL_COLOR4_AOP_MAX,
                    2 => APRICOT_VAL_COLOR4_AOP_MIN,
                    3 => APRICOT_VAL_COLOR4_AOP_NONE,
                    _ => APRICOT_VAL_COLOR4_AOP_MUL,
                };
                ov.push((APRICOT_KEY_COLOR4_AOP, aop4));
            }

            // Palette (`TP` supported on Shape, Model, LightModel, Decal)
            ov.push((
                APRICOT_KEY_PALETTE_EN,
                if req.palette_en {
                    APRICOT_VAL_PALETTE_ON
                } else {
                    APRICOT_VAL_PALETTE_OFF
                },
            ));
            if req.palette_en {
                hard.push(APRICOT_KEY_PALETTE_EN);
            }
        }

        let dist_en = req.dist_en && (req.dist_t1 || req.dist_t2 || req.dist_t3 || req.dist_t4);
        ov.push((
            APRICOT_KEY_DIST_EN,
            if dist_en {
                APRICOT_VAL_DIST_ON
            } else {
                APRICOT_VAL_DIST_OFF
            },
        ));
        hard.push(APRICOT_KEY_DIST_EN);

        if dist_en {
            let d_uv = usize::from(req.dist_uv.min(3));
            ov.push((APRICOT_KEY_DIST_UV, APRICOT_VAL_DIST_UV[d_uv]));
            ov.push((
                APRICOT_KEY_DIST_T1,
                if req.dist_t1 {
                    APRICOT_VAL_DIST_T1_ON
                } else {
                    APRICOT_VAL_DIST_T1_OFF
                },
            ));
            ov.push((
                APRICOT_KEY_DIST_T2,
                if req.dist_t2 {
                    APRICOT_VAL_DIST_T2_ON
                } else {
                    APRICOT_VAL_DIST_T2_OFF
                },
            ));
            ov.push((
                APRICOT_KEY_DIST_T3,
                if req.dist_t3 {
                    APRICOT_VAL_DIST_T2_ON
                } else {
                    APRICOT_VAL_DIST_T2_OFF
                },
            ));
            ov.push((
                APRICOT_KEY_DIST_T4,
                if req.dist_t4 {
                    APRICOT_VAL_DIST_T2_ON
                } else {
                    APRICOT_VAL_DIST_T2_OFF
                },
            ));
        }
    }

    if !matches!(kind, ApricotShpkKind::Decal | ApricotShpkKind::GBufferDecal) {
        ov.push((
            APRICOT_KEY_SOFT_PARTICLE,
            if req.soft_particle {
                APRICOT_VAL_SOFT_ON
            } else {
                APRICOT_VAL_SOFT_OFF
            },
        ));
        hard.push(APRICOT_KEY_SOFT_PARTICLE);
    }

    if matches!(
        kind,
        ApricotShpkKind::Model | ApricotShpkKind::LightModel | ApricotShpkKind::Shape
    ) {
        ov.push((
            APRICOT_KEY_SCREEN_REFRACT,
            if req.screen_refract {
                APRICOT_VAL_SCREEN_REFRACT_ON
            } else {
                APRICOT_VAL_SCREEN_REFRACT_OFF
            },
        ));
        hard.push(APRICOT_KEY_SCREEN_REFRACT);
        if kind == ApricotShpkKind::Shape && req.screen_refract {
            ov.push((APRICOT_KEY_UV0_SCREEN, APRICOT_VAL_UV0_SCREEN_ON));
        }
    }

    if kind == ApricotShpkKind::Model {
        ov.push((
            APRICOT_KEY_NORMAL_EN,
            if req.normal_en {
                APRICOT_VAL_NORMAL_ON
            } else {
                APRICOT_VAL_NORMAL_OFF
            },
        ));
        if req.normal_en {
            hard.push(APRICOT_KEY_NORMAL_EN);
            let n_uv = usize::from(req.normal_uv.min(3));
            ov.push((APRICOT_KEY_NORMAL_UV, APRICOT_VAL_NORMAL_UV[n_uv]));
        }

        ov.push((
            APRICOT_KEY_REFL_EN,
            if req.refl_en {
                APRICOT_VAL_REFL_ON
            } else {
                APRICOT_VAL_REFL_OFF
            },
        ));
        if req.refl_en {
            hard.push(APRICOT_KEY_REFL_EN);
            let r_cop = match req.refl_cop {
                2 => APRICOT_VAL_REFL_COP_ADD,
                3 => APRICOT_VAL_REFL_COP_SUB,
                4 => APRICOT_VAL_REFL_COP_MAX,
                _ => APRICOT_VAL_REFL_COP_MUL,
            };
            ov.push((APRICOT_KEY_REFL_COP, r_cop));
        }

        let dir_on = req.dir_light || req.point_light_count > 0;
        ov.push((
            APRICOT_KEY_MODEL_DIR_LIGHT,
            if dir_on {
                APRICOT_VAL_MODEL_DIR_ON
            } else {
                APRICOT_VAL_MODEL_DIR_OFF
            },
        ));
        if dir_on {
            hard.push(APRICOT_KEY_MODEL_DIR_LIGHT);
        }
        let pt_val = match req.point_light_count.min(2) {
            2 => APRICOT_VAL_MODEL_PT_2,
            1 => APRICOT_VAL_MODEL_PT_1,
            _ => APRICOT_VAL_MODEL_PT_OFF,
        };
        ov.push((APRICOT_KEY_MODEL_PT_LIGHT, pt_val));
    }

    (ov, hard)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApricotCbSlot {
    VsViewProj,
    VsProjInv,
    VsPerInstance,
    PsViewProjInv,
    PsInstanceExtra,
    PsDocument,
    PsModelSpecific,
    PsModelLight,
    PsToneMap,
    PsDofCoc,
    PsParameters,
    PsUvTransform,
    PsShading,
    PsDecalSpecific,
    ZeroFallback,
}

impl ApricotCbSlot {
    pub fn from_id(id: u32) -> Self {
        match id {
            0xFE4B_6980 => Self::VsViewProj,
            0x53CF_4462 => Self::VsProjInv,
            0x3AA5_C7E1 => Self::VsPerInstance,
            0xAC2A_66C9 => Self::PsViewProjInv,
            0xFCAC_9DDA => Self::PsInstanceExtra,
            0x3AC5_1127 => Self::PsDocument,
            0x1FEB_F18F => Self::PsModelSpecific,
            0x988D_1ABE => Self::PsModelLight,
            0x5384_C172 => Self::PsToneMap,
            0x5D9C_EADA => Self::PsDofCoc,
            0xABCD_80A5 => Self::PsParameters,
            0x22F9_941B => Self::PsUvTransform,
            0xE526_7DD8 => Self::PsShading,
            0x3438_DAFC => Self::PsDecalSpecific,
            _ => Self::ZeroFallback,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApricotTexSlot {
    Color1,
    Color2,
    Color3,
    Color4,
    Distortion,
    Normal,
    Palette,
    Reflection,
    Depth,
    ToneMap,
    DofLut,
    WhiteFallback,
}

impl ApricotTexSlot {
    pub fn from_id(id: u32) -> Self {
        match id {
            0x77B7_4A36 => Self::Color1,
            0xEEBE_1B8C => Self::Color2,
            0x99B9_2B1A => Self::Color3,
            0x07DD_BEB9 => Self::Color4,
            0xD703_3544 => Self::Distortion,
            0x0C5E_C1F1 => Self::Normal,
            0x7817_77B1 => Self::Palette,
            0xF33E_870F => Self::Reflection,
            0x2C8F_F4B0 => Self::Depth,
            APRICOT_SAMPLER_TONEMAP => Self::ToneMap,
            APRICOT_SAMPLER_DOF_LUT => Self::DofLut,
            _ => Self::WhiteFallback,
        }
    }
}

pub struct CompiledApricotVs {
    pub shader: ID3D11VertexShader,
    pub cbs: Vec<(u32, ApricotCbSlot)>,
}

pub struct CompiledApricotPs {
    pub shader: ID3D11PixelShader,
    pub cbs: Vec<(u32, ApricotCbSlot)>,
    pub texs: Vec<(u32, ApricotTexSlot)>,
    pub sams: Vec<(u32, ApricotTexSlot)>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ApricotPowderVertex {
    pub local_pos: [f32; 3], // [cx * sx, cy * sy, depth_offset]
    pub rot_xyz: [f32; 3],
    pub world_center: [f32; 3],
    pub uv: [f32; 2],
    pub color_int4: [i32; 4], // round(color_sqrt * 1000.0)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ApricotShapeVertex {
    pub pos_depth: [f32; 4],    // [wx, wy, wz, depth_offset]
    pub color_int4: [i32; 4],   // round(color_sqrt * 1000.0)
    pub uv0_uv1_int4: [i32; 4], // round([u0, v0, u1, v1] * 1000.0)
    pub uv2_uv3_int4: [i32; 4], // round([u2, v2, u3, v3] * 1000.0)
    pub dist_param: [f32; 4],   // [dist_power, dist_power, 1.0, 0.0]
}

pub struct LoadedApricotPackage {
    pub path: &'static str,
    pub pkg: ShpkPackage,
    pub node_count: usize,
    pub vs_count: usize,
    pub ps_count: usize,
    pub default_vs: ID3D11VertexShader,
    pub default_ps: ID3D11PixelShader,
    pub ps_rt_count: u32,
    pub has_tonemap_sampler: bool,
    pub has_dof_lut_sampler: bool,
    pub(crate) selector_cache: HashMap<ApricotSceneRequest, NodePass>,
    pub(crate) vs_cache: HashMap<u32, CompiledApricotVs>,
    ps_cache: HashMap<u32, CompiledApricotPs>,
}

impl LoadedApricotPackage {
    pub(crate) fn load_from_fast(
        device: &ID3D11Device,
        fast: &FastSqPack,
        path: &'static str,
    ) -> Result<Self> {
        let mut pool = fast.new_reader_pool();
        let bytes = fast
            .read_with_pool(path, &mut pool)
            .with_context(|| format!("missing retail Apricot shader package: {path}"))?;
        let pkg = ShpkPackage::parse_shared(path, Arc::from(bytes))?;
        let pass = pkg
            .select_pass_by_id(&[], &[], APRICOT_PASS_0)
            .ok_or_else(|| anyhow!("{path} missing PASS_0 (0x{APRICOT_PASS_0:08X})"))?;
        let vs_prog = pkg
            .vertex_shaders
            .get(pass.vs_index as usize)
            .ok_or_else(|| anyhow!("{path} invalid vs_index {}", pass.vs_index))?;
        let ps_prog = pkg
            .pixel_shaders
            .get(pass.ps_index as usize)
            .ok_or_else(|| anyhow!("{path} invalid ps_index {}", pass.ps_index))?;

        let mut default_vs = None;
        let mut default_ps = None;
        // SAFETY: Both bytecode slices and shader output slots remain live during the device calls.
        unsafe {
            device
                .CreateVertexShader(&vs_prog.bytecode, None, Some(&mut default_vs))
                .with_context(|| format!("CreateVertexShader failed for {path}"))?;
            device
                .CreatePixelShader(&ps_prog.bytecode, None, Some(&mut default_ps))
                .with_context(|| format!("CreatePixelShader failed for {path}"))?;
        }
        let default_vs = default_vs.ok_or_else(|| anyhow!("null VS for {path}"))?;
        let default_ps = default_ps.ok_or_else(|| anyhow!("null PS for {path}"))?;

        let ps_rt_count = dxbc_ps_output_count(&ps_prog.bytecode);
        let has_tonemap_sampler = ps_prog
            .samplers
            .iter()
            .chain(ps_prog.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_TONEMAP);
        let has_dof_lut_sampler = ps_prog
            .samplers
            .iter()
            .chain(ps_prog.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_DOF_LUT);

        let mut vs_cache = HashMap::new();
        vs_cache.insert(
            pass.vs_index,
            CompiledApricotVs {
                shader: default_vs.clone(),
                cbs: vs_prog
                    .cbs
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                    .collect(),
            },
        );
        let mut ps_cache = HashMap::new();
        ps_cache.insert(
            pass.ps_index,
            CompiledApricotPs {
                shader: default_ps.clone(),
                cbs: ps_prog
                    .cbs
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                    .collect(),
                texs: ps_prog
                    .textures
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                    .collect(),
                sams: ps_prog
                    .samplers
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                    .collect(),
            },
        );

        Ok(Self {
            path,
            node_count: pkg.nodes.len(),
            vs_count: pkg.vertex_shaders.len(),
            ps_count: pkg.pixel_shaders.len(),
            pkg,
            default_vs,
            default_ps,
            ps_rt_count,
            has_tonemap_sampler,
            has_dof_lut_sampler,
            selector_cache: HashMap::new(),
            vs_cache,
            ps_cache,
        })
    }

    pub fn resolve_and_compile(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        req: ApricotSceneRequest,
    ) -> Result<(u32, u32)> {
        let pass = if let Some(&cached) = self.selector_cache.get(&req) {
            cached
        } else {
            let (ov, hard) = build_apricot_scene_keys(kind, &req);
            let p = self
                .pkg
                .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
                .ok_or_else(|| anyhow!("{} missing PASS_0 fallback", self.path))?;
            self.selector_cache.insert(req, p);
            p
        };

        if !self.vs_cache.contains_key(&pass.vs_index) {
            let vs_prog = self
                .pkg
                .vertex_shaders
                .get(pass.vs_index as usize)
                .ok_or_else(|| anyhow!("{} invalid vs_index {}", self.path, pass.vs_index))?;
            let mut vs = None;
            // SAFETY: The selected bytecode and writable output slot live through vertex shader creation.
            unsafe {
                device
                    .CreateVertexShader(&vs_prog.bytecode, None, Some(&mut vs))
                    .with_context(|| {
                        format!(
                            "CreateVertexShader failed for {} vs={}",
                            self.path, pass.vs_index
                        )
                    })?;
            }
            self.vs_cache.insert(
                pass.vs_index,
                CompiledApricotVs {
                    shader: vs.ok_or_else(|| anyhow!("null VS"))?,
                    cbs: vs_prog
                        .cbs
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                        .collect(),
                },
            );
        }

        if !self.ps_cache.contains_key(&pass.ps_index) {
            let ps_prog = self
                .pkg
                .pixel_shaders
                .get(pass.ps_index as usize)
                .ok_or_else(|| anyhow!("{} invalid ps_index {}", self.path, pass.ps_index))?;
            let mut ps = None;
            // SAFETY: The selected bytecode and writable output slot live through pixel shader creation.
            unsafe {
                device
                    .CreatePixelShader(&ps_prog.bytecode, None, Some(&mut ps))
                    .with_context(|| {
                        format!(
                            "CreatePixelShader failed for {} ps={}",
                            self.path, pass.ps_index
                        )
                    })?;
            }
            self.ps_cache.insert(
                pass.ps_index,
                CompiledApricotPs {
                    shader: ps.ok_or_else(|| anyhow!("null PS"))?,
                    cbs: ps_prog
                        .cbs
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                        .collect(),
                    texs: ps_prog
                        .textures
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                        .collect(),
                    sams: ps_prog
                        .samplers
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                        .collect(),
                },
            );
        }

        Ok((pass.vs_index, pass.ps_index))
    }

    pub fn compiled(
        &self,
        vs_idx: u32,
        ps_idx: u32,
    ) -> Result<(&CompiledApricotVs, &CompiledApricotPs)> {
        let vs = self
            .vs_cache
            .get(&vs_idx)
            .with_context(|| format!("{} unprepared VS {vs_idx}", self.path))?;
        let ps = self
            .ps_cache
            .get(&ps_idx)
            .with_context(|| format!("{} unprepared PS {ps_idx}", self.path))?;
        Ok((vs, ps))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ApricotNeededKinds {
    pub powder: bool,
    pub shape: bool,
    pub model: bool,
    pub light_model: bool,
    pub decal: bool,
    pub gbuffer_decal: bool,
}

impl ApricotNeededKinds {
    fn as_flags(self) -> [bool; 6] {
        [
            self.powder,
            self.shape,
            self.model,
            self.light_model,
            self.decal,
            self.gbuffer_decal,
        ]
    }
}

pub(crate) const ALL_APRICOT_PATHS: [&str; 6] = [
    APRICOT_SHPK_PATHS[0],
    APRICOT_SHPK_PATHS[1],
    APRICOT_SHPK_PATHS[2],
    APRICOT_SHPK_PATHS[3],
    APRICOT_DECAL_SHPK_PATHS[0],
    APRICOT_DECAL_SHPK_PATHS[1],
];

pub(crate) fn kind_slot_index(kind: ApricotShpkKind) -> usize {
    match kind {
        ApricotShpkKind::Powder => 0,
        ApricotShpkKind::Shape => 1,
        ApricotShpkKind::Model => 2,
        ApricotShpkKind::LightModel => 3,
        ApricotShpkKind::Decal => 4,
        ApricotShpkKind::GBufferDecal => 5,
    }
}

const MODEL_STUB_VS_HLSL: &str = r#"
struct In {
    float4 p : POSITION;
    float4 n : NORMAL;
    float4 t : TANGENT;
    float4 c : COLOR;
    float4 u0 : TEXCOORD0;
    float4 u1 : TEXCOORD1;
};
float4 VSMain(In i) : SV_Position { return i.p + i.n * 0.0 + i.t * 0.0 + i.c * 0.0 + i.u0 * 0.0 + i.u1 * 0.0; }
"#;

const POWDER_STUB_VS_HLSL: &str = r#"
struct In {
    float3 p : POSITION;
    float3 u0 : TEXCOORD0;
    float3 u1 : TEXCOORD1;
    float2 u2 : TEXCOORD2;
    int4 u3 : TEXCOORD3;
};
float4 VSMain(In i) : SV_Position { return float4(i.p + i.u0 * 0.0 + i.u1 * 0.0, 1.0) + float4(i.u2, 0.0, 0.0) * 0.0 + (float4)i.u3 * 0.0; }
"#;

const SHAPE_STUB_VS_HLSL: &str = r#"
struct In {
    float4 p : POSITION;
    int4 u0 : TEXCOORD0;
    int4 u1 : TEXCOORD1;
    int4 u2 : TEXCOORD2;
    float4 u3 : TEXCOORD3;
};
float4 VSMain(In i) : SV_Position { return i.p + (float4)i.u0 * 0.0 + (float4)i.u1 * 0.0 + (float4)i.u2 * 0.0 + i.u3 * 0.0; }
"#;

const DECAL_STUB_VS_HLSL: &str = r#"
float4 VSMain(float4 p : POSITION) : SV_Position { return p; }
"#;

fn build_model_layout(
    device: &ID3D11Device,
    model_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = model_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(1)
            .or_else(|| pkg.pkg.vertex_shaders.bytecode(0))
            .ok_or_else(|| anyhow!("apricot_model missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(MODEL_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("NORMAL"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TANGENT"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("COLOR"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 20,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 28,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ],
    )
}

fn build_powder_layout(
    device: &ID3D11Device,
    powder_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = powder_pkg {
        let pass = pkg
            .pkg
            .select_pass_weighted(
                &[(APRICOT_KEY_COLOR1_EN, APRICOT_VAL_COLOR1_ON)],
                &[APRICOT_KEY_COLOR1_EN],
                APRICOT_PASS_0,
            )
            .ok_or_else(|| anyhow!("apricot_powder missing Color1 pass"))?;
        pkg.pkg
            .vertex_shaders
            .bytecode(pass.vs_index as usize)
            .ok_or_else(|| anyhow!("apricot_powder missing Color1 VS bytecode"))?
    } else {
        stub_bc = compile_hlsl(POWDER_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 24,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 2,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 36,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 3,
                Format: DXGI_FORMAT_R32G32B32A32_SINT,
                InputSlot: 0,
                AlignedByteOffset: 44,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ],
    )
}

fn build_shape_layout(
    device: &ID3D11Device,
    shape_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = shape_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(4)
            .or_else(|| pkg.pkg.vertex_shaders.bytecode(0))
            .ok_or_else(|| anyhow!("apricot_shape missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(SHAPE_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_SINT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32B32A32_SINT,
                InputSlot: 0,
                AlignedByteOffset: 32,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 2,
                Format: DXGI_FORMAT_R32G32B32A32_SINT,
                InputSlot: 0,
                AlignedByteOffset: 48,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 3,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 64,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ],
    )
}

fn build_decal_layout(
    device: &ID3D11Device,
    decal_pkg: Option<&LoadedApricotPackage>,
) -> Result<ID3D11InputLayout> {
    let stub_bc;
    let vs_bc: &[u8] = if let Some(pkg) = decal_pkg {
        pkg.pkg
            .vertex_shaders
            .bytecode(0)
            .ok_or_else(|| anyhow!("apricot_decal missing vertex shader bytecode"))?
    } else {
        stub_bc = compile_hlsl(DECAL_STUB_VS_HLSL, "VSMain", "vs_5_0")?;
        &stub_bc
    };
    create_input_layout(
        device,
        vs_bc,
        &[D3D11_INPUT_ELEMENT_DESC {
            SemanticName: s!("POSITION"),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        }],
    )
}

pub struct NativeApricotShaders {
    device: ID3D11Device,
    pub(crate) fast: Arc<FastSqPack>,
    pub(crate) slots: [Option<LoadedApricotPackage>; 6],
    pub(crate) runtime_failures: HashSet<(ApricotShpkKind, ApricotSceneRequest)>,
    pub dof_mask_rtv: ID3D11RenderTargetView,
    pub dof_mask_srv: ID3D11ShaderResourceView,
    pub dof_lut_srv: ID3D11ShaderResourceView,
    pub model_layout: ID3D11InputLayout,
    pub powder_layout: ID3D11InputLayout,
    pub shape_layout: ID3D11InputLayout,
    pub decal_layout: ID3D11InputLayout,
    pub powder_vb: ID3D11Buffer,
    pub shape_vb: ID3D11Buffer,
    pub decal_vb: ID3D11Buffer,
    pub decal_ib: ID3D11Buffer,
    pub cb_vs_view_proj: ID3D11Buffer,
    pub cb_vs_proj_inv: ID3D11Buffer,
    pub cb_vs_per_instance: ID3D11Buffer,
    pub cb_ps_view_proj_inv: ID3D11Buffer,
    pub cb_ps_instance_extra: ID3D11Buffer,
    pub cb_ps_document: ID3D11Buffer,
    pub cb_ps_model_specific: ID3D11Buffer,
    pub cb_ps_model_light: ID3D11Buffer,
    pub cb_ps_tonemap: ID3D11Buffer,
    pub cb_ps_dof_coc: ID3D11Buffer,
    pub cb_ps_parameters: ID3D11Buffer,
    pub cb_ps_uv_transform: ID3D11Buffer,
    pub cb_ps_shading: ID3D11Buffer,
    pub cb_ps_decal_specific: ID3D11Buffer,
    pub cb_zero_fallback: ID3D11Buffer,
}

impl NativeApricotShaders {
    pub fn load(
        device: &ID3D11Device,
        assets: &GameAssets,
        width: u32,
        height: u32,
        needed: ApricotNeededKinds,
    ) -> Result<Self> {
        let fast = assets.fast_sqpack();
        let flags = needed.as_flags();
        let loaded_results: [Option<Result<LoadedApricotPackage>>; 6] = std::thread::scope(|s| {
            let handles: [Option<_>; 6] = std::array::from_fn(|idx| {
                if flags[idx] {
                    let fast_ref = &fast;
                    let path = ALL_APRICOT_PATHS[idx];
                    Some(s.spawn(move || {
                        LoadedApricotPackage::load_from_fast(device, fast_ref, path)
                    }))
                } else {
                    None
                }
            });
            handles.map(|opt| {
                opt.map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(anyhow!("Apricot shader loader panicked")))
                })
            })
        });
        let mut slots: [Option<LoadedApricotPackage>; 6] = [None, None, None, None, None, None];
        for (slot, res) in slots.iter_mut().zip(loaded_results) {
            if let Some(pkg) = res {
                *slot = Some(pkg?);
            }
        }

        let (_, dof_mask_rtv, dof_mask_srv) = create_rt_target(
            device,
            width.max(1),
            height.max(1),
            DXGI_FORMAT_B8G8R8A8_UNORM,
        )?;
        let dof_lut_srv = create_identity_dof_lut(device)?;

        let model_layout = build_model_layout(device, slots[2].as_ref())?;
        let powder_layout = build_powder_layout(device, slots[0].as_ref())?;
        let shape_layout = build_shape_layout(device, slots[1].as_ref())?;
        let decal_layout = build_decal_layout(device, slots[4].as_ref())?;

        let powder_vb =
            create_dynamic_vb(device, MAX_QUAD_VERTS * size_of::<ApricotPowderVertex>())?;
        let shape_vb = create_dynamic_vb(device, MAX_QUAD_VERTS * size_of::<ApricotShapeVertex>())?;

        let decal_verts: [[f32; 4]; 8] = [
            [-0.5, -0.5, -0.5, 1.0],
            [0.5, -0.5, -0.5, 1.0],
            [0.5, 0.5, -0.5, 1.0],
            [-0.5, 0.5, -0.5, 1.0],
            [-0.5, -0.5, 0.5, 1.0],
            [0.5, -0.5, 0.5, 1.0],
            [0.5, 0.5, 0.5, 1.0],
            [-0.5, 0.5, 0.5, 1.0],
        ];
        let decal_indices: [u16; 36] = [
            0, 2, 1, 0, 3, 2, // -Z
            4, 5, 6, 4, 6, 7, // +Z
            0, 7, 3, 0, 4, 7, // -X
            1, 2, 6, 1, 6, 5, // +X
            0, 1, 5, 0, 5, 4, // -Y
            3, 6, 2, 3, 7, 6, // +Y
        ];
        let decal_vb = create_immutable_buffer(
            device,
            cast_slice(&decal_verts),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;
        let decal_ib = create_immutable_buffer(
            device,
            cast_slice(&decal_indices),
            D3D11_BIND_INDEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let cb_zero_fallback = create_immutable_buffer(
            device,
            &[0u8; 400],
            windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;

        Ok(Self {
            device: device.clone(),
            fast,
            slots,
            runtime_failures: HashSet::new(),
            dof_mask_rtv,
            dof_mask_srv,
            dof_lut_srv,
            model_layout,
            powder_layout,
            shape_layout,
            decal_layout,
            powder_vb,
            shape_vb,
            decal_vb,
            decal_ib,
            cb_vs_view_proj: create_dynamic_cb(device, 64)?,
            cb_vs_proj_inv: create_dynamic_cb(device, 64)?,
            cb_vs_per_instance: create_dynamic_cb(device, 96)?,
            cb_ps_view_proj_inv: create_dynamic_cb(device, 64)?,
            cb_ps_instance_extra: create_dynamic_cb(device, 32)?,
            cb_ps_document: create_dynamic_cb(device, 80)?,
            cb_ps_model_specific: create_dynamic_cb(device, 96)?,
            cb_ps_model_light: create_dynamic_cb(device, 112)?,
            cb_ps_tonemap: create_dynamic_cb(device, 16)?,
            cb_ps_dof_coc: create_dynamic_cb(device, 16)?,
            cb_ps_parameters: create_dynamic_cb(device, 16)?,
            cb_ps_uv_transform: create_dynamic_cb(device, 128)?,
            cb_ps_shading: create_dynamic_cb(device, 64)?,
            cb_ps_decal_specific: create_immutable_buffer(
                device,
                bytemuck::bytes_of(&pack_apricot_decal_specific([1.; 4], [1.; 4])),
                windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                0,
                0,
            )?,
            cb_zero_fallback,
        })
    }

    pub fn package(&self, kind: ApricotShpkKind) -> Result<&LoadedApricotPackage> {
        let index = kind_slot_index(kind);
        self.slots[index]
            .as_ref()
            .with_context(|| format!("Apricot package not prepared: {}", ALL_APRICOT_PATHS[index]))
    }

    pub fn package_mut(&mut self, kind: ApricotShpkKind) -> Result<&mut LoadedApricotPackage> {
        let index = kind_slot_index(kind);
        if self.slots[index].is_none() {
            let package = LoadedApricotPackage::load_from_fast(
                &self.device,
                &self.fast,
                ALL_APRICOT_PATHS[index],
            )?;
            self.slots[index] = Some(package);
        }
        self.slots[index]
            .as_mut()
            .context("Apricot package unavailable after loading")
    }

    pub(crate) fn prepare_variant(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        request: ApricotSceneRequest,
    ) -> Result<(u32, u32)> {
        let package = self.package_mut(kind)?;
        let pair = package
            .resolve_and_compile(device, kind, request)
            .with_context(|| format!("Preparing {kind:?} Apricot variant {request:?}"))?;
        package.compiled(pair.0, pair.1)?;
        self.runtime_failures.remove(&(kind, request));
        Ok(pair)
    }

    /// An unanticipated frame-only selector can fail independently of other effects.
    pub(crate) fn variant_for_draw(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        request: ApricotSceneRequest,
    ) -> Option<(u32, u32)> {
        if self.runtime_failures.contains(&(kind, request)) {
            return None;
        }
        let index = kind_slot_index(kind);
        let result = self.slots[index]
            .as_mut()
            .with_context(|| format!("Unprepared package {}", ALL_APRICOT_PATHS[index]))
            .and_then(|pkg| pkg.resolve_and_compile(device, kind, request));
        match result {
            Ok(pair) => Some(pair),
            Err(err) => {
                self.runtime_failures.insert((kind, request));
                tracing::warn!(target: "mirage_prism::renderer::d3d11",
                    count = self.runtime_failures.len(), error_kind = crate::diag::classify_core_error(&err),
                    "Skipping unavailable VFX shader variant");
                None
            }
        }
    }

    pub fn cb_for_slot(&self, slot: ApricotCbSlot) -> &ID3D11Buffer {
        match slot {
            ApricotCbSlot::VsViewProj => &self.cb_vs_view_proj,
            ApricotCbSlot::VsProjInv => &self.cb_vs_proj_inv,
            ApricotCbSlot::VsPerInstance => &self.cb_vs_per_instance,
            ApricotCbSlot::PsViewProjInv => &self.cb_ps_view_proj_inv,
            ApricotCbSlot::PsInstanceExtra => &self.cb_ps_instance_extra,
            ApricotCbSlot::PsDocument => &self.cb_ps_document,
            ApricotCbSlot::PsModelSpecific => &self.cb_ps_model_specific,
            ApricotCbSlot::PsModelLight => &self.cb_ps_model_light,
            ApricotCbSlot::PsToneMap => &self.cb_ps_tonemap,
            ApricotCbSlot::PsDofCoc => &self.cb_ps_dof_coc,
            ApricotCbSlot::PsParameters => &self.cb_ps_parameters,
            ApricotCbSlot::PsUvTransform => &self.cb_ps_uv_transform,
            ApricotCbSlot::PsShading => &self.cb_ps_shading,
            ApricotCbSlot::PsDecalSpecific => &self.cb_ps_decal_specific,
            ApricotCbSlot::ZeroFallback => &self.cb_zero_fallback,
        }
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let (_, rtv, srv) = create_rt_target(
            device,
            width.max(1),
            height.max(1),
            DXGI_FORMAT_B8G8R8A8_UNORM,
        )?;
        self.dof_mask_rtv = rtv;
        self.dof_mask_srv = srv;
        Ok(())
    }
}

fn create_input_layout(
    device: &ID3D11Device,
    vs_bc: &[u8],
    elems: &[D3D11_INPUT_ELEMENT_DESC],
) -> Result<ID3D11InputLayout> {
    let mut out = None;
    // SAFETY: The input layout descriptors use static semantic names and the shader bytecode is borrowed for this call.
    unsafe {
        device.CreateInputLayout(elems, vs_bc, Some(&mut out))?;
    }
    out.ok_or_else(|| anyhow!("CreateInputLayout returned null for Apricot shader"))
}

fn create_dynamic_vb(device: &ID3D11Device, byte_width: usize) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut out = None;
    // SAFETY: The dynamic vertex buffer requires no initial data and the COM output slot is live.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut out))?;
    }
    out.ok_or_else(|| anyhow!("CreateBuffer (dynamic Apricot VB) returned null"))
}

fn create_identity_dof_lut(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let pixel: [u16; 4] = [
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(1.0).to_bits(),
    ];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: std::mem::size_of_val(&pixel) as u32,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    // SAFETY: The 1x1 immutable texture reads one RGBA16F pixel and the SRV describes that texture.
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (dof_lut) returned null"))?;
        let mut sdesc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        sdesc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&t, Some(&sdesc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (dof_lut) returned null"))
}
