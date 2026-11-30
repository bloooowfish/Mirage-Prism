use anyhow::{Result, bail};
use bytemuck::{Pod, Zeroable};

use crate::assets::read_f32;

pub const HUMAN_CMP_MIN_SIZE: usize = 0x2_D980;
const SCALING_BASE_OFFSET: usize = 0x2_C800;
const SCALING_ROW_STRIDE: usize = 0x38;
const RACE_COLOR_BASE_OFFSET: usize = 0x4800;
const RACE_GROUP_STRIDE: usize = 0x1400;
const HAIR_MAIN_BASE_OFFSET: usize = 0x4C00;

const EYE_PALETTE_OFFSET: usize = 0x0000;
const HIGHLIGHT_PALETTE_OFFSET: usize = 0x0400;
const LIP_PALETTE_OFFSET: usize = 0x0800;
const OPTION_PALETTE_OFFSET: usize = 0x0C00;
const DECAL_PALETTE_OFFSET: usize = 0x1000;

/// GPU constant buffer `g_CustomizeParameter` (112 bytes), verified against
/// `CharacterUtility::UpdateCustomizeParameter` (`0x14042aec0..0x14042b49c`) and
/// `skin.shpk` / `hair.shpk` / `iris.shpk` / `charactertattoo.shpk` RDEF.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct CustomizeParameterBytes {
    pub skin_color: [f32; 4],
    pub lip_color: [f32; 4],
    pub main_color: [f32; 4],
    pub mesh_color: [f32; 4],
    pub left_color: [f32; 4],
    pub right_color: [f32; 4],
    pub option_color0: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<CustomizeParameterBytes>() == 112);

/// Parsed `chara/xls/charamake/human.cmp` (`186,752 B` in Global 7.58).
#[derive(Clone, Debug)]
pub struct HumanCmp {
    data: Vec<u8>,
}

impl HumanCmp {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < HUMAN_CMP_MIN_SIZE {
            bail!(
                "human.cmp too small: {} bytes (expected at least {})",
                data.len(),
                HUMAN_CMP_MIN_SIZE
            );
        }
        Ok(Self {
            data: data.to_vec(),
        })
    }

    /// Retail gamma 2.0 RGB decode (`(c / 255.0)^2`), exact match to `0x14042b04d`.
    #[must_use]
    pub fn srgb_u8_to_linear_f32(c: u8) -> f32 {
        let v = f32::from(c) / 255.0;
        v * v
    }

    /// Converts an RGBA8 palette entry to linear RGB (gamma 2.0) + linear alpha.
    #[must_use]
    pub fn rgba8_to_linear_f32(rgba: [u8; 4]) -> [f32; 4] {
        [
            Self::srgb_u8_to_linear_f32(rgba[0]),
            Self::srgb_u8_to_linear_f32(rgba[1]),
            Self::srgb_u8_to_linear_f32(rgba[2]),
            f32::from(rgba[3]) / 255.0,
        ]
    }

    /// Computes the `0..31` tribe/gender palette group index (`0x14042aedd..0x14042b011`).
    #[must_use]
    pub fn group_index(race: u8, tribe: u8, gender: u8) -> usize {
        let race_idx = if race.wrapping_sub(1) < 8 {
            usize::from(race - 1)
        } else {
            0
        };
        let tribe_bit = usize::from(tribe.wrapping_sub(1) & 1);
        let sex_bit = if gender < 2 { usize::from(gender) } else { 0 };
        ((race_idx * 2 + tribe_bit) * 2 + sex_bit).min(31)
    }

    fn read_rgba8(&self, byte_off: usize) -> [u8; 4] {
        if byte_off + 4 <= self.data.len() {
            [
                self.data[byte_off],
                self.data[byte_off + 1],
                self.data[byte_off + 2],
                self.data[byte_off + 3],
            ]
        } else {
            [0, 0, 0, 255]
        }
    }

    fn scaling_row(race_idx: usize, tribe_bit: usize, body_type: u8) -> usize {
        let clamped_race = if race_idx < 8 { race_idx } else { 0 };
        let bt = if body_type.wrapping_sub(1) < 5 {
            usize::from(body_type)
        } else {
            1
        };
        clamped_race * 10 + (bt - 1) * 2 + (tribe_bit & 1)
    }

    /// Racial height scale (`0x14046c5a0`). Returns `1.0` when `height == 0xFF`.
    #[must_use]
    pub fn height_scale(&self, tribe: u8, gender: u8, body_type: u8, height: u8) -> f32 {
        if height == 0xFF {
            return 1.0;
        }
        let h = if height <= 100 { height } else { 0 };
        let t0 = tribe.wrapping_sub(1);
        let race_idx = usize::from(t0 >> 1);
        let tribe_bit = usize::from(t0 & 1);
        let row = Self::scaling_row(race_idx, tribe_bit, body_type);
        let base = if (gender & 1) != 0 {
            SCALING_BASE_OFFSET + 0x10
        } else {
            SCALING_BASE_OFFSET
        };
        let off = base + row * SCALING_ROW_STRIDE;
        let min_v = read_f32(&self.data, off).unwrap_or(1.0);
        let max_v = read_f32(&self.data, off + 4).unwrap_or(1.0);
        min_v + (max_v - min_v) * (f32::from(h) / 100.0)
    }

    /// Muscle tone (`m_SkinColor.w`, `0x14046c470`). Non-Hyur/Roegadyn races return `1.0`.
    #[must_use]
    pub fn muscle_tone(&self, race: u8, tribe: u8, gender: u8, body_type: u8, muscle: u8) -> f32 {
        if race != 1 && race != 5 {
            return 1.0;
        }
        let m = if muscle <= 100 { muscle } else { 0 };
        let race_idx = usize::from(race - 1);
        let tribe_bit = usize::from(tribe.wrapping_sub(1) & 1);
        let row = Self::scaling_row(race_idx, tribe_bit, body_type);
        let base = if (gender & 1) != 0 {
            SCALING_BASE_OFFSET + 0x18
        } else {
            SCALING_BASE_OFFSET + 0x08
        };
        let off = base + row * SCALING_ROW_STRIDE;
        let min_v = read_f32(&self.data, off).unwrap_or(1.0);
        let max_v = read_f32(&self.data, off + 4).unwrap_or(1.0);
        min_v + (max_v - min_v) * (f32::from(m) / 100.0)
    }

    /// Packs the 112-byte `g_CustomizeParameter` CB from a 26-byte `CustomizeData` array.
    #[must_use]
    pub fn build_customize_parameter(&self, customize: &[u8; 26]) -> CustomizeParameterBytes {
        let race = customize[0x00];
        let gender = customize[0x01];
        let body_type = customize[0x02];
        let tribe = customize[0x04];
        let group = Self::group_index(race, tribe, gender);

        let skin_off =
            RACE_COLOR_BASE_OFFSET + group * RACE_GROUP_STRIDE + usize::from(customize[0x08]) * 4;
        let mut skin_color = Self::rgba8_to_linear_f32(self.read_rgba8(skin_off));
        skin_color[3] = self.muscle_tone(race, tribe, gender, body_type, customize[0x15]);

        let lip_color = if (customize[0x13] & 0x80) != 0 {
            let off = LIP_PALETTE_OFFSET + usize::from(customize[0x14]) * 4;
            Self::rgba8_to_linear_f32(self.read_rgba8(off))
        } else {
            [0.0; 4]
        };

        // Hair main color uses stride 8 (`0x14042b1df`: `[base + (group*5*128 + hair_idx)*8 + 0x4C00]`).
        let hair_off =
            HAIR_MAIN_BASE_OFFSET + group * RACE_GROUP_STRIDE + usize::from(customize[0x0A]) * 8;
        let mut main_color = Self::rgba8_to_linear_f32(self.read_rgba8(hair_off));

        let mut mesh_color = if (customize[0x07] & 0x80) != 0 {
            let off = HIGHLIGHT_PALETTE_OFFSET + usize::from(customize[0x0B]) * 4;
            Self::rgba8_to_linear_f32(self.read_rgba8(off))
        } else {
            main_color
        };

        let facepaint_flipped = (customize[0x18] & 0x80) != 0;
        main_color[3] = if facepaint_flipped { -1.0 } else { 1.0 };
        mesh_color[3] = if facepaint_flipped { 1.0 } else { 0.0 };

        let left_off = EYE_PALETTE_OFFSET + usize::from(customize[0x0F]) * 4;
        let mut left_color = Self::rgba8_to_linear_f32(self.read_rgba8(left_off));
        let right_off = EYE_PALETTE_OFFSET + usize::from(customize[0x09]) * 4;
        let mut right_color = Self::rgba8_to_linear_f32(self.read_rgba8(right_off));

        if race == 6 {
            left_color[3] = if (customize[0x0C] & 0x40) != 0 {
                1.0
            } else {
                0.0
            };
            right_color[3] = if (customize[0x0C] & 0x20) != 0 {
                1.0
            } else {
                0.0
            };
        } else {
            left_color[3] = 0.0;
            right_color[3] = 0.0;
        }

        let opt_off = OPTION_PALETTE_OFFSET + usize::from(customize[0x0D]) * 4;
        let option_color0 = Self::rgba8_to_linear_f32(self.read_rgba8(opt_off));

        CustomizeParameterBytes {
            skin_color,
            lip_color,
            main_color,
            mesh_color,
            left_color,
            right_color,
            option_color0,
        }
    }

    /// Packs the 16-byte `g_DecalColor` CB from `human.cmp` offset `0x1000` (`0x14042b525`).
    #[must_use]
    pub fn build_decal_color(&self, customize: &[u8; 26]) -> [f32; 4] {
        let off = DECAL_PALETTE_OFFSET + usize::from(customize[0x19]) * 4;
        let rgba = self.read_rgba8(off);
        // Retail quantizes squared RGB through u8 truncation (`cvttss2si` + `/255.0`) at 0x14042b568..640.
        let quant = |c: u8| -> f32 {
            let lin = Self::srgb_u8_to_linear_f32(c);
            let q = ((lin * 255.0) as i32).clamp(0, 255) as u8;
            f32::from(q) / 255.0
        };
        [
            quant(rgba[0]),
            quant(rgba[1]),
            quant(rgba[2]),
            f32::from(rgba[3]) / 255.0,
        ]
    }
}
