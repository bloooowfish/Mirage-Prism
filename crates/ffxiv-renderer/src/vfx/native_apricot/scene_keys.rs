use crate::assets::avfx::AvfxParticleKind;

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
    for (en, uv) in [
        (req.color1_en, req.color1_uv),
        (req.color2_en, req.color2_uv),
        (req.color3_en, req.color3_uv),
        (req.color4_en, req.color4_uv),
        (dist_en, req.dist_uv),
        (
            kind == ApricotShpkKind::Model && req.normal_en,
            req.normal_uv,
        ),
    ] {
        if en {
            min_used = min_used.max(uv.min(3) + 1);
        }
    }
    usize::from(req.uv_set_count.max(min_used).min(4))
}

struct ColorChannelKeys {
    en: (u32, u32, u32),
    uv: (u32, [u32; 4]),
    c2a: (u32, u32, u32),
    cop: (u32, [u32; 6]),
    aop: (u32, [u32; 4]),
    hard_ops: bool,
}

const COLOR2_KEYS: ColorChannelKeys = ColorChannelKeys {
    en: (
        APRICOT_KEY_COLOR2_EN,
        APRICOT_VAL_COLOR2_OFF,
        APRICOT_VAL_COLOR2_ON,
    ),
    uv: (APRICOT_KEY_COLOR2_UV, APRICOT_VAL_COLOR2_UV),
    c2a: (
        APRICOT_KEY_COLOR2_C2A,
        APRICOT_VAL_COLOR2_C2A_OFF,
        APRICOT_VAL_COLOR2_C2A_ON,
    ),
    cop: (
        APRICOT_KEY_COLOR2_COP,
        [
            APRICOT_VAL_COLOR2_COP_MUL,
            APRICOT_VAL_COLOR2_COP_ADD,
            APRICOT_VAL_COLOR2_COP_SUB,
            APRICOT_VAL_COLOR2_COP_MAX,
            APRICOT_VAL_COLOR2_COP_MIN,
            APRICOT_VAL_COLOR2_COP_NONE,
        ],
    ),
    aop: (
        APRICOT_KEY_COLOR2_AOP,
        [
            APRICOT_VAL_COLOR2_AOP_MUL,
            APRICOT_VAL_COLOR2_AOP_MAX,
            APRICOT_VAL_COLOR2_AOP_MIN,
            APRICOT_VAL_COLOR2_AOP_NONE,
        ],
    ),
    hard_ops: true,
};

const COLOR3_KEYS: ColorChannelKeys = ColorChannelKeys {
    en: (
        APRICOT_KEY_COLOR3_EN,
        APRICOT_VAL_COLOR3_OFF,
        APRICOT_VAL_COLOR3_ON,
    ),
    uv: (APRICOT_KEY_COLOR3_UV, APRICOT_VAL_COLOR3_UV),
    c2a: (
        APRICOT_KEY_COLOR3_C2A,
        APRICOT_VAL_COLOR3_C2A_OFF,
        APRICOT_VAL_COLOR3_C2A_ON,
    ),
    cop: (
        APRICOT_KEY_COLOR3_COP,
        [
            APRICOT_VAL_COLOR3_COP_MUL,
            APRICOT_VAL_COLOR3_COP_ADD,
            APRICOT_VAL_COLOR3_COP_SUB,
            APRICOT_VAL_COLOR3_COP_MAX,
            APRICOT_VAL_COLOR3_COP_MIN,
            APRICOT_VAL_COLOR3_COP_NONE,
        ],
    ),
    aop: (
        APRICOT_KEY_COLOR3_AOP,
        [
            APRICOT_VAL_COLOR3_AOP_MUL,
            APRICOT_VAL_COLOR3_AOP_MAX,
            APRICOT_VAL_COLOR3_AOP_MIN,
            APRICOT_VAL_COLOR3_AOP_NONE,
        ],
    ),
    hard_ops: false,
};

const COLOR4_KEYS: ColorChannelKeys = ColorChannelKeys {
    en: (
        APRICOT_KEY_COLOR4_EN,
        APRICOT_VAL_COLOR4_OFF,
        APRICOT_VAL_COLOR4_ON,
    ),
    uv: (APRICOT_KEY_COLOR4_UV, APRICOT_VAL_COLOR4_UV),
    c2a: (
        APRICOT_KEY_COLOR4_C2A,
        APRICOT_VAL_COLOR4_C2A_OFF,
        APRICOT_VAL_COLOR4_C2A_ON,
    ),
    cop: (
        APRICOT_KEY_COLOR4_COP,
        [
            APRICOT_VAL_COLOR4_COP_MUL,
            APRICOT_VAL_COLOR4_COP_ADD,
            APRICOT_VAL_COLOR4_COP_SUB,
            APRICOT_VAL_COLOR4_COP_MAX,
            APRICOT_VAL_COLOR4_COP_MIN,
            APRICOT_VAL_COLOR4_COP_NONE,
        ],
    ),
    aop: (
        APRICOT_KEY_COLOR4_AOP,
        [
            APRICOT_VAL_COLOR4_AOP_MUL,
            APRICOT_VAL_COLOR4_AOP_MAX,
            APRICOT_VAL_COLOR4_AOP_MIN,
            APRICOT_VAL_COLOR4_AOP_NONE,
        ],
    ),
    hard_ops: false,
};

struct ColorChannelInput {
    en: bool,
    uv: u8,
    c2a: bool,
    cop: i32,
    aop: i32,
}

fn push_bool_key(ov: &mut Vec<(u32, u32)>, key: u32, enabled: bool, off: u32, on: u32) {
    ov.push((key, if enabled { on } else { off }));
}

fn push_color_channel(
    ov: &mut Vec<(u32, u32)>,
    hard: &mut Vec<u32>,
    keys: &ColorChannelKeys,
    ch: ColorChannelInput,
) {
    push_bool_key(ov, keys.en.0, ch.en, keys.en.1, keys.en.2);
    hard.push(keys.en.0);
    if !ch.en {
        return;
    }
    ov.push((keys.uv.0, keys.uv.1[usize::from(ch.uv.min(3))]));
    push_bool_key(ov, keys.c2a.0, ch.c2a, keys.c2a.1, keys.c2a.2);
    let cop_idx = match ch.cop {
        1..=5 => ch.cop as usize,
        _ => 0,
    };
    let aop_idx = match ch.aop {
        1..=3 => ch.aop as usize,
        _ => 0,
    };
    ov.push((keys.cop.0, keys.cop.1[cop_idx]));
    if keys.hard_ops {
        hard.push(keys.cop.0);
    }
    ov.push((keys.aop.0, keys.aop.1[aop_idx]));
    if keys.hard_ops {
        hard.push(keys.aop.0);
    }
}

fn push_common_keys(
    kind: ApricotShpkKind,
    req: &ApricotSceneRequest,
    ov: &mut Vec<(u32, u32)>,
    hard: &mut Vec<u32>,
) {
    let blend_val = match req.blend_enc {
        1 => APRICOT_VAL_BLEND_PREMUL,
        2 => APRICOT_VAL_BLEND_MULT,
        _ => APRICOT_VAL_BLEND_DEFAULT,
    };
    ov.push((APRICOT_KEY_BLEND_ENC, blend_val));
    hard.push(APRICOT_KEY_BLEND_ENC);

    let c1_en = req.color1_en || req.screen_refract;
    push_bool_key(
        ov,
        APRICOT_KEY_COLOR1_EN,
        c1_en,
        APRICOT_VAL_COLOR1_OFF,
        APRICOT_VAL_COLOR1_ON,
    );
    hard.push(APRICOT_KEY_COLOR1_EN);

    push_bool_key(
        ov,
        APRICOT_KEY_LUMA_ALPHA,
        req.color1_c2a,
        APRICOT_VAL_LUMA_OFF,
        APRICOT_VAL_LUMA_ON,
    );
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
}

fn push_distortion_keys(req: &ApricotSceneRequest, ov: &mut Vec<(u32, u32)>, hard: &mut Vec<u32>) {
    let dist_en = req.dist_en && (req.dist_t1 || req.dist_t2 || req.dist_t3 || req.dist_t4);
    push_bool_key(
        ov,
        APRICOT_KEY_DIST_EN,
        dist_en,
        APRICOT_VAL_DIST_OFF,
        APRICOT_VAL_DIST_ON,
    );
    hard.push(APRICOT_KEY_DIST_EN);
    if !dist_en {
        return;
    }
    ov.push((
        APRICOT_KEY_DIST_UV,
        APRICOT_VAL_DIST_UV[usize::from(req.dist_uv.min(3))],
    ));
    for (key, flag, off, on) in [
        (
            APRICOT_KEY_DIST_T1,
            req.dist_t1,
            APRICOT_VAL_DIST_T1_OFF,
            APRICOT_VAL_DIST_T1_ON,
        ),
        (
            APRICOT_KEY_DIST_T2,
            req.dist_t2,
            APRICOT_VAL_DIST_T2_OFF,
            APRICOT_VAL_DIST_T2_ON,
        ),
        (
            APRICOT_KEY_DIST_T3,
            req.dist_t3,
            APRICOT_VAL_DIST_T2_OFF,
            APRICOT_VAL_DIST_T2_ON,
        ),
        (
            APRICOT_KEY_DIST_T4,
            req.dist_t4,
            APRICOT_VAL_DIST_T2_OFF,
            APRICOT_VAL_DIST_T2_ON,
        ),
    ] {
        push_bool_key(ov, key, flag, off, on);
    }
}

fn push_non_powder_keys(
    kind: ApricotShpkKind,
    req: &ApricotSceneRequest,
    ov: &mut Vec<(u32, u32)>,
    hard: &mut Vec<u32>,
) {
    ov.push((
        APRICOT_KEY_COLOR1_UV,
        APRICOT_VAL_COLOR1_UV[usize::from(req.color1_uv.min(3))],
    ));
    push_color_channel(
        ov,
        hard,
        &COLOR2_KEYS,
        ColorChannelInput {
            en: req.color2_en,
            uv: req.color2_uv,
            c2a: req.color2_c2a,
            cop: req.color2_cop,
            aop: req.color2_aop,
        },
    );
    // Color3 (`TC3` supported on Shape, Model, LightModel, Decal, GBufferDecal)
    push_color_channel(
        ov,
        hard,
        &COLOR3_KEYS,
        ColorChannelInput {
            en: req.color3_en,
            uv: req.color3_uv,
            c2a: req.color3_c2a,
            cop: req.color3_cop,
            aop: req.color3_aop,
        },
    );
    // Color4 & Palette (`TC4`/`TP` supported on Shape, Model, LightModel, Decal)
    if kind != ApricotShpkKind::GBufferDecal {
        push_color_channel(
            ov,
            hard,
            &COLOR4_KEYS,
            ColorChannelInput {
                en: req.color4_en,
                uv: req.color4_uv,
                c2a: req.color4_c2a,
                cop: req.color4_cop,
                aop: req.color4_aop,
            },
        );
        push_bool_key(
            ov,
            APRICOT_KEY_PALETTE_EN,
            req.palette_en,
            APRICOT_VAL_PALETTE_OFF,
            APRICOT_VAL_PALETTE_ON,
        );
        if req.palette_en {
            hard.push(APRICOT_KEY_PALETTE_EN);
        }
    }
    push_distortion_keys(req, ov, hard);
}

fn push_model_keys(req: &ApricotSceneRequest, ov: &mut Vec<(u32, u32)>, hard: &mut Vec<u32>) {
    push_bool_key(
        ov,
        APRICOT_KEY_NORMAL_EN,
        req.normal_en,
        APRICOT_VAL_NORMAL_OFF,
        APRICOT_VAL_NORMAL_ON,
    );
    if req.normal_en {
        hard.push(APRICOT_KEY_NORMAL_EN);
        ov.push((
            APRICOT_KEY_NORMAL_UV,
            APRICOT_VAL_NORMAL_UV[usize::from(req.normal_uv.min(3))],
        ));
    }
    push_bool_key(
        ov,
        APRICOT_KEY_REFL_EN,
        req.refl_en,
        APRICOT_VAL_REFL_OFF,
        APRICOT_VAL_REFL_ON,
    );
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
    push_bool_key(
        ov,
        APRICOT_KEY_MODEL_DIR_LIGHT,
        dir_on,
        APRICOT_VAL_MODEL_DIR_OFF,
        APRICOT_VAL_MODEL_DIR_ON,
    );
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

pub fn build_apricot_scene_keys(
    kind: ApricotShpkKind,
    req: &ApricotSceneRequest,
) -> (Vec<(u32, u32)>, Vec<u32>) {
    let mut ov = Vec::with_capacity(32);
    let mut hard = Vec::with_capacity(14);
    push_common_keys(kind, req, &mut ov, &mut hard);
    if kind != ApricotShpkKind::Powder {
        push_non_powder_keys(kind, req, &mut ov, &mut hard);
    }
    if !matches!(kind, ApricotShpkKind::Decal | ApricotShpkKind::GBufferDecal) {
        push_bool_key(
            &mut ov,
            APRICOT_KEY_SOFT_PARTICLE,
            req.soft_particle,
            APRICOT_VAL_SOFT_OFF,
            APRICOT_VAL_SOFT_ON,
        );
        hard.push(APRICOT_KEY_SOFT_PARTICLE);
    }
    if matches!(
        kind,
        ApricotShpkKind::Model | ApricotShpkKind::LightModel | ApricotShpkKind::Shape
    ) {
        push_bool_key(
            &mut ov,
            APRICOT_KEY_SCREEN_REFRACT,
            req.screen_refract,
            APRICOT_VAL_SCREEN_REFRACT_OFF,
            APRICOT_VAL_SCREEN_REFRACT_ON,
        );
        hard.push(APRICOT_KEY_SCREEN_REFRACT);
        if kind == ApricotShpkKind::Shape && req.screen_refract {
            ov.push((APRICOT_KEY_UV0_SCREEN, APRICOT_VAL_UV0_SCREEN_ON));
        }
    }
    if kind == ApricotShpkKind::Model {
        push_model_keys(req, &mut ov, &mut hard);
    }
    (ov, hard)
}
