use crate::xiv_crc;

pub const PASS_SHADOW: u32 = 0xE412A2D4;
pub const PASS_G_OPAQUE: u32 = 0x03AC862E;
pub const PASS_G_SEMITRANSPARENCY: u32 = 0x6006067F;
pub const PASS_WATER: u32 = 0x8EF40D56;
pub const PASS_LIGHTING_SEMITRANSPARENCY: u32 = 0x1F197698;
pub const PASS_SEMITRANSPARENCY: u32 = 0x2D0C1A37;
pub const PASS_BG_GLASS: u32 = 0xC885BBD3;
pub const PASS_COMPOSITE: u32 = 0x955C0B73;
pub const WATER_KEY_GET_RLR: u32 = 0x11433F2D;
pub const WATER_VAL_RLR_OFF: u32 = 0x6B2E2D05;
pub const WATER_VAL_RLR_ON: u32 = 0x4BA77904;

// Retail `BGInstancingRenderer` (`0x1402895E0`, `0x1402E14DA`) scene key IDs & values
pub const BG_KEY_GET_NORMAL_MAP: u32 = 0xCBDFD5EC;
pub const BG_VAL_NORMAL_MAP_OFF: u32 = 0xA66B15A1;
pub const BG_VAL_NORMAL_MAP_ON: u32 = 0xD9994EF1;
pub const BG_VAL_NORMAL_MAP_PARALLAX: u32 = 0xD9FD8A1C;
pub const BG_KEY_APPLY_DETAIL_MAP: u32 = 0x6313FD87;
pub const BG_VAL_DETAIL_MAP_DISABLE: u32 = 0x9615E0AB;
pub const BG_VAL_DETAIL_MAP_ENABLE: u32 = 0x7A3D9EFD;
pub const BG_KEY_APPLY_WAVING_ANIM: u32 = 0x105C6A52;
pub const BG_VAL_WAVING_ANIM_OFF: u32 = 0x7E47A68D;
pub const BG_VAL_WAVING_ANIM_ON: u32 = 0xF801B859;
pub const BG_KEY_APPLY_DITHER_CLIP: u32 = 0x8B036665;
pub const BG_VAL_DITHER_CLIP_OFF: u32 = 0x0802566A;
pub const BG_VAL_DITHER_CLIP_ON: u32 = 0x61B0CF19;
pub const BG_KEY_GET_VELOCITY: u32 = 0x477E3A17;
pub const BG_VAL_VELOCITY_STATIC: u32 = 0x3DD9525E;
pub const BG_VAL_VELOCITY_MOVABLE: u32 = 0xD10C3AAC;

/// Builds retail `BGInstancingRenderer` scene key overrides (`0x1402E14DA..0x1402E167A`) from `.mtrl` `AdditionalData[0]` (`data_flags`).
pub fn build_bg_scene_overrides(
    data_flags: u32,
    enable_parallax: bool,
    enable_dither: bool,
    movable: bool,
) -> Vec<(u32, u32)> {
    let mut out = Vec::with_capacity(6);
    if (data_flags & 0x01) != 0 {
        let normal_val = if (data_flags & 0x02) == 0 && enable_parallax {
            BG_VAL_NORMAL_MAP_PARALLAX
        } else {
            BG_VAL_NORMAL_MAP_ON
        };
        out.push((BG_KEY_GET_NORMAL_MAP, normal_val));
    }
    let detail_val = if (data_flags & 0x20000) == 0 {
        BG_VAL_DETAIL_MAP_ENABLE
    } else {
        BG_VAL_DETAIL_MAP_DISABLE
    };
    out.push((BG_KEY_APPLY_DETAIL_MAP, detail_val));
    if (data_flags & 0x0C) != 0 {
        out.push((BG_KEY_APPLY_WAVING_ANIM, BG_VAL_WAVING_ANIM_ON));
    }
    if (data_flags & 0x80000) != 0 {
        out.push((xiv_crc("ApplyDynamicWave"), xiv_crc("ApplyDynamicWaveOn")));
    }
    if enable_dither {
        out.push((BG_KEY_APPLY_DITHER_CLIP, BG_VAL_DITHER_CLIP_ON));
    }
    if movable {
        out.push((BG_KEY_GET_VELOCITY, BG_VAL_VELOCITY_MOVABLE));
    }
    out
}
