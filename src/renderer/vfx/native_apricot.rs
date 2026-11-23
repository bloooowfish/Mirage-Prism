use std::collections::HashMap;
use std::mem::size_of;

use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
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
use crate::assets::GameAssets;
use crate::assets::avfx::AvfxUvSet;
use crate::assets::shpk::{NodePass, ShpkPackage};
use crate::renderer::d3d_helpers::{create_dynamic_cb, create_rt_target, dxbc_ps_output_count};
use crate::renderer::gpu_cache::create_immutable_buffer;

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
#[expect(dead_code, reason = "Preserve the retail default selector value for native Apricot shaders.")]
pub const APRICOT_VAL_UV0_SCREEN_OFF: u32 = 0x692C_A241;
pub const APRICOT_VAL_UV0_SCREEN_ON: u32 = 0x8F47_B02C;

pub const APRICOT_KEY_UV_MODE: u32 = 0xFD7A_2BE9;
#[expect(dead_code, reason = "Preserve the retail default selector value for native Apricot shaders.")]
pub const APRICOT_VAL_UV_MODE_DEFAULT: u32 = 0xF00A_5F39;
pub const APRICOT_VAL_UV_MODE_ACTIVE: u32 = 0xF767_9B20;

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
    pub uv_scale_1000: bool,
}

#[expect(clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: map retail Apricot keys for all render modes")]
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

    if matches!(
        kind,
        ApricotShpkKind::Model
            | ApricotShpkKind::LightModel
            | ApricotShpkKind::Shape
            | ApricotShpkKind::Decal
    ) && (c1_en
        || req.color2_en
        || req.color3_en
        || req.color4_en
        || req.normal_en
        || req.uv_scale_1000
        || (kind == ApricotShpkKind::Model && (req.dir_light || req.point_light_count > 0)))
    {
        ov.push((APRICOT_KEY_UV_MODE, APRICOT_VAL_UV_MODE_ACTIVE));
        if kind == ApricotShpkKind::Shape {
            hard.push(APRICOT_KEY_UV_MODE);
        }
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
            let aop_val = match req.color2_aop {
                1 => APRICOT_VAL_COLOR2_AOP_MAX,
                2 => APRICOT_VAL_COLOR2_AOP_MIN,
                3 => APRICOT_VAL_COLOR2_AOP_NONE,
                _ => APRICOT_VAL_COLOR2_AOP_MUL,
            };
            ov.push((APRICOT_KEY_COLOR2_AOP, aop_val));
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
    pub pos_depth: [f32; 4],     // [wx, wy, wz, depth_offset]
    pub color_int4: [i32; 4],    // round(color_sqrt * 1000.0)
    pub uv0_uv1_int4: [i32; 4],  // round([u0, v0, u1, v1] * 1000.0)
    pub uv2_uv3_int4: [i32; 4],  // round([u2, v2, u3, v3] * 1000.0)
    pub dist_param: [f32; 4],    // [dist_power, dist_power, 1.0, 0.0]
}

#[expect(dead_code, reason = "Retain shader package counts for native parity inspection.")]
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
    selector_cache: HashMap<ApricotSceneRequest, NodePass>,
    vs_cache: HashMap<u32, CompiledApricotVs>,
    ps_cache: HashMap<u32, CompiledApricotPs>,
}

impl LoadedApricotPackage {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        path: &'static str,
    ) -> Result<Self> {
        let bytes = assets
            .read_bytes(path)
            .with_context(|| format!("missing retail Apricot shader package: {path}"))?;
        let pkg = ShpkPackage::parse(path, &bytes)?;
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
                        format!("CreateVertexShader failed for {} vs={}", self.path, pass.vs_index)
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
                        format!("CreatePixelShader failed for {} ps={}", self.path, pass.ps_index)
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

    pub fn compiled(&self, vs_idx: u32, ps_idx: u32) -> (&CompiledApricotVs, &CompiledApricotPs) {
        (&self.vs_cache[&vs_idx], &self.ps_cache[&ps_idx])
    }
}

pub struct NativeApricotShaders {
    pub packages: Vec<LoadedApricotPackage>,
    pub decal_packages: Vec<LoadedApricotPackage>,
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
    #[expect(clippy::too_many_lines, reason = "remediation: Apricot initialization allocates the native pass resources and layouts")]
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut packages = Vec::with_capacity(APRICOT_SHPK_PATHS.len());
        for &path in &APRICOT_SHPK_PATHS {
            packages.push(LoadedApricotPackage::load(device, assets, path)?);
        }
        let mut decal_packages = Vec::with_capacity(APRICOT_DECAL_SHPK_PATHS.len());
        for &path in &APRICOT_DECAL_SHPK_PATHS {
            decal_packages.push(LoadedApricotPackage::load(device, assets, path)?);
        }

        let (_, dof_mask_rtv, dof_mask_srv) =
            create_rt_target(device, width.max(1), height.max(1), DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let dof_lut_srv = create_identity_dof_lut(device)?;

        let model_vs_bc = &packages[2]
            .pkg
            .vertex_shaders
            .get(1)
            .unwrap_or(&packages[2].pkg.vertex_shaders[0])
            .bytecode;
        let model_layout = create_input_layout(
            device,
            model_vs_bc,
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
        )?;

        let powder_c1_pass = packages[0]
            .pkg
            .select_pass_weighted(
                &[(APRICOT_KEY_COLOR1_EN, APRICOT_VAL_COLOR1_ON)],
                &[APRICOT_KEY_COLOR1_EN],
                APRICOT_PASS_0,
            )
            .ok_or_else(|| anyhow!("apricot_powder missing Color1 pass"))?;
        let powder_vs_bc = &packages[0].pkg.vertex_shaders[powder_c1_pass.vs_index as usize].bytecode;
        let powder_layout = create_input_layout(
            device,
            powder_vs_bc,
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
        )?;

        let shape_vs_bc = &packages[1]
            .pkg
            .vertex_shaders
            .get(4)
            .unwrap_or(&packages[1].pkg.vertex_shaders[0])
            .bytecode;
        let shape_layout = create_input_layout(
            device,
            shape_vs_bc,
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
        )?;

        let decal_vs_bc = &decal_packages[0].pkg.vertex_shaders[0].bytecode;
        let decal_layout = create_input_layout(
            device,
            decal_vs_bc,
            &[D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            }],
        )?;

        let powder_vb = create_dynamic_vb(device, MAX_QUAD_VERTS * size_of::<ApricotPowderVertex>())?;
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
            packages,
            decal_packages,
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
            cb_ps_decal_specific: create_dynamic_cb(device, 32)?,
            cb_zero_fallback,
        })
    }

    pub fn package(&self, kind: ApricotShpkKind) -> &LoadedApricotPackage {
        match kind {
            ApricotShpkKind::Powder => &self.packages[0],
            ApricotShpkKind::Shape => &self.packages[1],
            ApricotShpkKind::Model => &self.packages[2],
            ApricotShpkKind::LightModel => &self.packages[3],
            ApricotShpkKind::Decal => &self.decal_packages[0],
            ApricotShpkKind::GBufferDecal => &self.decal_packages[1],
        }
    }

    pub fn package_mut(&mut self, kind: ApricotShpkKind) -> &mut LoadedApricotPackage {
        match kind {
            ApricotShpkKind::Powder => &mut self.packages[0],
            ApricotShpkKind::Shape => &mut self.packages[1],
            ApricotShpkKind::Model => &mut self.packages[2],
            ApricotShpkKind::LightModel => &mut self.packages[3],
            ApricotShpkKind::Decal => &mut self.decal_packages[0],
            ApricotShpkKind::GBufferDecal => &mut self.decal_packages[1],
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
        let (_, rtv, srv) =
            create_rt_target(device, width.max(1), height.max(1), DXGI_FORMAT_B8G8R8A8_UNORM)?;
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
        [w.max(1.0), h.max(1.0), 1.0 / w.max(1.0), soft_range.max(0.05)],
        [w.max(1.0), h.max(1.0), 0.0, 0.0],
        modulate_rgba,
        fog_param,
        [
            cam_param[0],
            cam_param[1],
            cam_param[2],
            if cam_param[3] == 0.0 { 1.0 } else { cam_param[3] },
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
        if fresnel_enabled {
            edge_rgba
        } else {
            [1.0; 4]
        },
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
        [dir_toward_surface.x, dir_toward_surface.y, dir_toward_surface.z, 0.0],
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
        [dir_toward_surface.x, dir_toward_surface.y, dir_toward_surface.z, 0.0],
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
