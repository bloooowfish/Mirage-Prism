use glam::{Mat4, Vec3};

// Verified Retail Patch 7.58 offsets:
pub const OFF_FRAMEWORK_CLIENT_TIME: usize = 0x1770;
pub const CLIENT_TIME_BLOCK_SIZE: usize = 0x40;
pub const OFF_CT_EORZEA_TIME_REL: usize = 0x08;
pub const OFF_CT_EORZEA_OFFSET_REL: usize = 0x18;
pub const OFF_CT_TERRITORY_FIXED_REL: usize = 0x20;
pub const OFF_CT_IS_TERRITORY_FIXED_REL: usize = 0x28;
pub const OFF_CT_OVERRIDE_REL: usize = 0x30;
pub const OFF_CT_IS_OVERRIDDEN_REL: usize = 0x38;

// EnvManager (0x460-byte read covers EnvScene* through ColorFilterOverride priority flag +0x45B):
pub const ENV_MGR_BLOCK_SIZE: usize = 0x460;
pub const OFF_ENV_SCENE_PTR: usize = 0x08;
pub const OFF_ENV_DAY_TIME_SECONDS: usize = 0x10;
pub const OFF_ENV_ACTIVE_TRANSITION_TIME: usize = 0x14;
pub const OFF_ENV_CURRENT_TRANSITION_TIME: usize = 0x18;
pub const OFF_ENV_TRANSITION_PROGRESS: usize = 0x1C;
pub const OFF_ENV_ACTIVE_WEATHER: usize = 0x27;
pub const OFF_ENV_TRANSITION_TIME: usize = 0x28;
// Critical 7.58 shift: EnvState.Rain is EnvState+0x170 => EnvManager+0x1C8 (NOT +0x184).
pub const OFF_ENV_RAIN: usize = 0x1C8;
pub const OFF_ENV_COLOR_FILTER_OVERRIDE: usize = 0x3D0;
pub const OFF_ENV_COLOR_FILTER_STRENGTH: usize = 0x428;
pub const OFF_ENV_COLOR_FILTER_ACTIVE_FLAG: usize = 0x45B;
pub const OFF_ENV_SCENE_WEATHER_IDS: usize = 0x30;
pub const ENV_SCENE_WEATHER_ID_COUNT: usize = 32;

// WeatherManager (inline struct at RVA 0x028C_4B90, size 0x6C):
pub const WEATHER_MGR_BLOCK_SIZE: usize = 0x6C;
pub const OFF_WM_SLOT0_START: usize = 0x20;
pub const OFF_WM_SLOT0_NEXT: usize = 0x20;
pub const OFF_WM_SLOT0_CURRENT: usize = 0x21;
pub const OFF_WM_SLOT0_FADE_LEFT: usize = 0x24;
pub const OFF_WM_SLOT0_FADE_LEN: usize = 0x28;
pub const OFF_WM_WEATHER_INDEX: usize = 0x60;
pub const OFF_WM_WEATHER_ID: usize = 0x64;
pub const OFF_WM_WEATHER_OVERRIDE: usize = 0x65;
pub const OFF_WM_INDIVIDUAL_WEATHER_ID: usize = 0x67;
pub const OFF_WM_INSTANT_TRANSITION_ONCE: usize = 0x69;
pub const OFF_WM_HIGH_PRECISION_TIME: usize = 0x6B;

// GraphicsConfig (pointer at RVA 0x0290_B470, 0x70-byte block covers all 18 verified fields):
pub const GRAPHICS_CONFIG_BLOCK_SIZE: usize = 0x70;
pub const OFF_GC_UPDATE_FLAGS: usize = 0x08;
pub const OFF_GC_GAMMA: usize = 0x0C;
pub const OFF_GC_PARALLAX_OCCLUSION: usize = 0x17;
pub const OFF_GC_REFLECTION_TYPE: usize = 0x20;
pub const OFF_GC_SSAO: usize = 0x23;
pub const OFF_GC_GLARE: usize = 0x24;
pub const OFF_GC_GLARE_STRONG: usize = 0x25;
pub const OFF_GC_DEPTH_OF_FIELD: usize = 0x26;
pub const OFF_GC_RADIAL_BLUR: usize = 0x28;
pub const OFF_GC_VIGNETTING: usize = 0x29;
pub const OFF_GC_ANTI_ALIASING: usize = 0x2C;
pub const OFF_GC_DYNAMIC_REZO_ENABLE: usize = 0x44;
pub const OFF_GC_DYNAMIC_REZO_ACTIVE: usize = 0x45;
pub const OFF_GC_REZO_SCALE: usize = 0x4C;
pub const OFF_GC_UPSCALE_TYPE: usize = 0x54;
pub const OFF_GC_DLSS_QUALITY: usize = 0x55;
pub const OFF_GC_HOUSING_SSAO_ENABLE: usize = 0x65;
pub const OFF_GC_IS_INDOOR: usize = 0x6A;

// HousingManager -> IndoorTerritory:
pub const OFF_HOUSING_INDOOR_TERRITORY: usize = 0x10;
pub const OFF_INDOOR_BRIGHTNESS: usize = 0x128D0;
pub const INDOOR_STATE_BLOCK_SIZE: usize = 0x18;
pub const OFF_INDOOR_CUR_REL: usize = 0x04;
pub const OFF_INDOOR_TARGET_REL: usize = 0x08;
pub const OFF_INDOOR_TRANSITIONING_REL: usize = 0x10;
pub const OFF_INDOOR_SSAO_REL: usize = 0x14;

// GameMain (inline struct at RVA 0x02AA_9BE8):
pub const OFF_GAME_MAIN_TERRITORY_START: usize = 0x4100;
pub const GAME_MAIN_TERRITORY_BLOCK_SIZE: usize = 0x14;
pub const OFF_GM_LOAD_STATE_REL: usize = 0x00;
pub const OFF_GM_TERRITORY_ID_REL: usize = 0x08;
pub const OFF_GM_INTENDED_USE_REL: usize = 0x0C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientTimeSample {
    pub eorzea_time: i64,
    pub eorzea_time_offset: i64,
    pub territory_fixed_time: i64,
    pub is_territory_time_fixed: bool,
    pub eorzea_time_override: i64,
    pub is_eorzea_time_overridden: bool,
    pub raw_override_9b: [u8; 9],
}

impl ClientTimeSample {
    /// Non-negative base Eorzea epoch seconds (`EorzeaTime + EorzeaTimeOffset`).
    pub fn base_eorzea_sec(&self) -> i64 {
        self.eorzea_time
            .wrapping_add(self.eorzea_time_offset)
            .max(0)
    }

    /// Exact 3-layer evaluation matching Retail 7.58 `WeatherManager::UpdateTime` (`0x140e147c9..0x140e148d7`).
    pub fn effective_eorzea_hour(&self, high_precision_time: bool) -> f32 {
        let mut r9 = self.eorzea_time.wrapping_add(self.eorzea_time_offset);
        if self.is_territory_time_fixed {
            r9 = self.territory_fixed_time;
        } else if self.territory_fixed_time != 0 {
            r9 = r9.wrapping_add(self.territory_fixed_time);
        }
        if self.is_eorzea_time_overridden {
            r9 = self.eorzea_time_override;
        } else if self.eorzea_time_override != 0 {
            r9 = r9.wrapping_add(self.eorzea_time_override);
        }
        let mut frac = 0.0f32;
        let mut u = r9 as u64;
        if high_precision_time && !self.is_eorzea_time_overridden {
            frac = ((u & 31) as f32) * 0.03125;
            u >>= 5;
        }
        let sec_of_day = (u % 86_400) as f32 + frac;
        (sec_of_day / 3600.0).rem_euclid(24.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientEnvSample {
    pub day_time_seconds: f32,
    pub active_transition_time: f32,
    pub current_transition_time: f32,
    pub transition_progress: f32,
    pub active_weather: u8,
    pub transition_time: f32,
    pub rain: f32,
    pub color_filter_override_strength: f32,
    pub color_filter_override_flag: u8,
    pub color_filter_override_active: bool,
    pub zone_weather_ids: [u8; ENV_SCENE_WEATHER_ID_COUNT],
}

impl ClientEnvSample {
    pub fn has_zone_weather_table(&self) -> bool {
        self.zone_weather_ids.iter().any(|&w| w != 0)
    }

    pub fn supports_weather(&self, weather_id: u8) -> bool {
        weather_id != 0 && self.zone_weather_ids.contains(&weather_id)
    }

    pub fn is_weather_transitioning(&self) -> bool {
        self.active_transition_time > 0.0 && self.transition_progress < 0.999
    }

    pub fn day_time_hour(&self) -> Option<f32> {
        if self.day_time_seconds.is_finite() && (0.0..=86_400.0).contains(&self.day_time_seconds) {
            Some((self.day_time_seconds / 3600.0).rem_euclid(24.0))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientWeatherSample {
    pub slot0_next: u8,
    pub slot0_current: u8,
    pub slot0_fade_left: f32,
    pub slot0_fade_len: f32,
    pub slot0_raw_12b: [u8; 12],
    pub weather_index: i32,
    pub weather_id: u8,
    pub weather_override: u8,
    pub individual_weather_id: u8,
    pub high_precision_time: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientUpscalerInfo {
    pub dynamic_rezo_enable: u8,
    pub dynamic_rezo_active: bool,
    pub graphics_rezo_scale: f32,
    pub upscale_type: u8,
    pub dlss_quality: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientGraphicsSample {
    pub update_flags: u32,
    pub gamma_raw: u8,
    pub parallax_occlusion: bool,
    pub reflection_type: u8,
    pub ssao: u8,
    pub glare: u8,
    pub glare_strong: bool,
    pub depth_of_field: bool,
    pub radial_blur: bool,
    pub vignetting: bool,
    pub anti_aliasing: u32,
    pub housing_ssao_enable: bool,
    pub is_indoor: bool,
    pub upscaler: ClientUpscalerInfo,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientIndoorSample {
    pub inverted_brightness: u8,
    pub brightness_current: f32,
    pub brightness_target: f32,
    pub is_brightness_transitioning: bool,
    pub housing_ssao_enable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientTerritorySample {
    pub load_state: u32,
    pub territory_type_id: Option<u16>,
    pub intended_use_id: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct SyncedCameraSample {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_rad: f32,
    pub aspect: f32,
    pub roll_deg: f32,
    pub camera_index: i32,
    #[expect(
        dead_code,
        reason = "remediation: retain clip distances in the captured camera sample for projection comparisons"
    )]
    pub near_plane: f32,
    #[expect(
        dead_code,
        reason = "remediation: retain clip distances in the captured camera sample for projection comparisons"
    )]
    pub far_plane: f32,
    pub eorzea_hour: Option<f32>,
    pub weather_id: Option<u16>,
    pub light_level: Option<u8>,
    pub housing_ssao: Option<bool>,
    pub client_time: Option<ClientTimeSample>,
    pub env: Option<ClientEnvSample>,
    pub weather: Option<ClientWeatherSample>,
    pub graphics: Option<ClientGraphicsSample>,
    pub indoor: Option<ClientIndoorSample>,
    pub territory: Option<ClientTerritorySample>,
}

#[cfg(test)]
pub fn decode_client_time_eorzea_hour(
    eorzea_sec: i64,
    override_sec: i64,
    is_overridden: bool,
) -> f32 {
    let effective = if is_overridden {
        override_sec
    } else {
        eorzea_sec
    };
    (effective.rem_euclid(86_400) as f32) / 3600.0
}

pub fn decode_client_time_block(block: &[u8]) -> Option<ClientTimeSample> {
    if block.len() < CLIENT_TIME_BLOCK_SIZE {
        return None;
    }
    let raw_override_9b: [u8; 9] = block
        .get(OFF_CT_OVERRIDE_REL..OFF_CT_OVERRIDE_REL + 9)?
        .try_into()
        .ok()?;
    Some(ClientTimeSample {
        eorzea_time: read_i64_le(block, OFF_CT_EORZEA_TIME_REL)?,
        eorzea_time_offset: read_i64_le(block, OFF_CT_EORZEA_OFFSET_REL)?,
        territory_fixed_time: read_i64_le(block, OFF_CT_TERRITORY_FIXED_REL)?,
        is_territory_time_fixed: block[OFF_CT_IS_TERRITORY_FIXED_REL] != 0,
        eorzea_time_override: read_i64_le(block, OFF_CT_OVERRIDE_REL)?,
        is_eorzea_time_overridden: block[OFF_CT_IS_OVERRIDDEN_REL] != 0,
        raw_override_9b,
    })
}

/// Retail 7.58 `EnvColorFilterParameters::IsActive` (`0x140086d50`):
/// active iff `Strength (+0x58) > 0.0` AND at least one parameter differs from identity.
pub fn is_env_color_filter_active(params: &[u8]) -> bool {
    let Some(strength) = read_f32_le(params, 0x58) else {
        return false;
    };
    if !strength.is_finite() || strength <= 0.0 {
        return false;
    }
    let curve_y_default = read_f32_le(params, 0x04).unwrap_or(1.0);
    if !curve_y_default.is_finite() || curve_y_default != 1.0 {
        return true;
    }
    const ZERO_OFFSETS: [usize; 15] = [
        0x00, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x2C, 0x30, 0x34, 0x38, 0x3C, 0x4C, 0x50, 0x54,
    ];
    ZERO_OFFSETS
        .iter()
        .any(|&off| read_f32_le(params, off).is_none_or(|v| !v.is_finite() || v != 0.0))
}

pub fn decode_env_manager_block(block: &[u8]) -> Option<(ClientEnvSample, u64)> {
    if block.len() < ENV_MGR_BLOCK_SIZE {
        return None;
    }
    let env_scene_va = read_u64_le(block, OFF_ENV_SCENE_PTR)?;
    // Preserve raw day_time_seconds so invalid/NaN values trigger ClientEnvSample::day_time_hour() -> None fallback.
    let day_time_seconds = read_f32_le(block, OFF_ENV_DAY_TIME_SECONDS)?;
    let active_transition_time =
        sanitize_non_neg(read_f32_le(block, OFF_ENV_ACTIVE_TRANSITION_TIME)?);
    let current_transition_time =
        sanitize_non_neg(read_f32_le(block, OFF_ENV_CURRENT_TRANSITION_TIME)?);
    let transition_progress = sanitize_finite_range(
        read_f32_le(block, OFF_ENV_TRANSITION_PROGRESS)?,
        0.0,
        1.0,
        0.0,
    );
    let active_weather = block[OFF_ENV_ACTIVE_WEATHER];
    let transition_time = sanitize_non_neg(read_f32_le(block, OFF_ENV_TRANSITION_TIME)?);
    let rain = sanitize_finite_range(read_f32_le(block, OFF_ENV_RAIN)?, 0.0, 10.0, 0.0);
    let cf_strength = sanitize_finite_range(
        read_f32_le(block, OFF_ENV_COLOR_FILTER_STRENGTH)?,
        0.0,
        10.0,
        0.0,
    );
    let cf_flag = block[OFF_ENV_COLOR_FILTER_ACTIVE_FLAG];
    let cf_slice =
        block.get(OFF_ENV_COLOR_FILTER_OVERRIDE..OFF_ENV_COLOR_FILTER_OVERRIDE + 0x5C)?;
    let cf_active = cf_flag != 0 && is_env_color_filter_active(cf_slice);

    let sample = ClientEnvSample {
        day_time_seconds,
        active_transition_time,
        current_transition_time,
        transition_progress,
        active_weather,
        transition_time,
        rain,
        color_filter_override_strength: cf_strength,
        color_filter_override_flag: cf_flag,
        color_filter_override_active: cf_active,
        zone_weather_ids: [0; ENV_SCENE_WEATHER_ID_COUNT],
    };
    Some((sample, env_scene_va))
}

pub fn decode_weather_manager_block(block: &[u8]) -> Option<ClientWeatherSample> {
    if block.len() < WEATHER_MGR_BLOCK_SIZE {
        return None;
    }
    let slot0_raw_12b: [u8; 12] = block
        .get(OFF_WM_SLOT0_START..OFF_WM_SLOT0_START + 12)?
        .try_into()
        .ok()?;
    Some(ClientWeatherSample {
        slot0_next: block[OFF_WM_SLOT0_NEXT],
        slot0_current: block[OFF_WM_SLOT0_CURRENT],
        slot0_fade_left: sanitize_non_neg(read_f32_le(block, OFF_WM_SLOT0_FADE_LEFT)?),
        slot0_fade_len: sanitize_non_neg(read_f32_le(block, OFF_WM_SLOT0_FADE_LEN)?),
        slot0_raw_12b,
        weather_index: read_i32_le(block, OFF_WM_WEATHER_INDEX)?,
        weather_id: block[OFF_WM_WEATHER_ID],
        weather_override: block[OFF_WM_WEATHER_OVERRIDE],
        individual_weather_id: block[OFF_WM_INDIVIDUAL_WEATHER_ID],
        high_precision_time: block[OFF_WM_HIGH_PRECISION_TIME] != 0,
    })
}

pub fn decode_graphics_config_block(block: &[u8]) -> Option<ClientGraphicsSample> {
    if block.len() < GRAPHICS_CONFIG_BLOCK_SIZE {
        return None;
    }
    let rezo_scale = sanitize_finite_range(read_f32_le(block, OFF_GC_REZO_SCALE)?, 0.25, 2.0, 1.0);
    Some(ClientGraphicsSample {
        update_flags: read_u32_le(block, OFF_GC_UPDATE_FLAGS)?,
        gamma_raw: block[OFF_GC_GAMMA].min(100),
        parallax_occlusion: block[OFF_GC_PARALLAX_OCCLUSION] != 0,
        reflection_type: block[OFF_GC_REFLECTION_TYPE],
        ssao: block[OFF_GC_SSAO],
        glare: block[OFF_GC_GLARE],
        glare_strong: block[OFF_GC_GLARE_STRONG] != 0,
        depth_of_field: block[OFF_GC_DEPTH_OF_FIELD] != 0,
        radial_blur: block[OFF_GC_RADIAL_BLUR] != 0,
        vignetting: block[OFF_GC_VIGNETTING] != 0,
        anti_aliasing: read_u32_le(block, OFF_GC_ANTI_ALIASING)?,
        housing_ssao_enable: block[OFF_GC_HOUSING_SSAO_ENABLE] != 0,
        is_indoor: block[OFF_GC_IS_INDOOR] != 0,
        upscaler: ClientUpscalerInfo {
            dynamic_rezo_enable: block[OFF_GC_DYNAMIC_REZO_ENABLE],
            dynamic_rezo_active: block[OFF_GC_DYNAMIC_REZO_ACTIVE] != 0,
            graphics_rezo_scale: rezo_scale,
            upscale_type: block[OFF_GC_UPSCALE_TYPE],
            dlss_quality: block[OFF_GC_DLSS_QUALITY],
        },
    })
}

pub fn decode_indoor_territory_block(block: &[u8]) -> Option<ClientIndoorSample> {
    if block.len() < INDOOR_STATE_BLOCK_SIZE {
        return None;
    }
    let inverted_brightness = block[0];
    if inverted_brightness > 5 {
        return None;
    }
    let brightness_current =
        sanitize_finite_range(read_f32_le(block, OFF_INDOOR_CUR_REL)?, 0.0, 1.0, 0.0);
    let brightness_target =
        sanitize_finite_range(read_f32_le(block, OFF_INDOOR_TARGET_REL)?, 0.0, 1.0, 0.0);
    Some(ClientIndoorSample {
        inverted_brightness,
        brightness_current,
        brightness_target,
        is_brightness_transitioning: block[OFF_INDOOR_TRANSITIONING_REL] != 0,
        housing_ssao_enable: block[OFF_INDOOR_SSAO_REL] != 0,
    })
}

pub fn decode_game_main_territory_block(block: &[u8]) -> Option<ClientTerritorySample> {
    if block.len() < GAME_MAIN_TERRITORY_BLOCK_SIZE {
        return None;
    }
    let load_state = read_u32_le(block, OFF_GM_LOAD_STATE_REL)?;
    let raw_id = read_u32_le(block, OFF_GM_TERRITORY_ID_REL)?;
    let territory_type_id = (load_state == 2 && raw_id != 0)
        .then(|| u16::try_from(raw_id).ok())
        .flatten();
    Some(ClientTerritorySample {
        load_state,
        territory_type_id,
        intended_use_id: block[OFF_GM_INTENDED_USE_REL],
    })
}

pub fn extract_camera_from_ffxiv_matrices(
    view_raw: [f32; 16],
    proj_raw: [f32; 16],
    aspect_field: f32,
    near_plane: f32,
    far_plane: f32,
    camera_index: i32,
) -> Option<SyncedCameraSample> {
    if !view_raw.iter().all(|v| v.is_finite()) || !proj_raw.iter().all(|v| v.is_finite()) {
        return None;
    }

    let mut affine_view = view_raw;
    affine_view[3] = 0.0;
    affine_view[7] = 0.0;
    affine_view[11] = 0.0;
    affine_view[15] = 1.0;

    let view = Mat4::from_cols_array(&affine_view);
    if view.determinant().abs() < 1e-4 {
        return None;
    }
    let pos = view.inverse().w_axis.truncate();
    if !pos.is_finite() {
        return None;
    }

    let forward_raw = if proj_raw[11] < -0.5 {
        Vec3::new(-view_raw[2], -view_raw[6], -view_raw[10])
    } else if proj_raw[11] > 0.5 {
        Vec3::new(view_raw[2], view_raw[6], view_raw[10])
    } else {
        return None;
    };
    if forward_raw.length_squared() < 1e-6 {
        return None;
    }
    let forward = forward_raw.normalize();

    let fy = proj_raw[5].abs();
    if !(0.1..=100.0).contains(&fy) || !fy.is_finite() {
        return None;
    }
    let fov_y_rad = (2.0 * (1.0 / fy).atan()).clamp(10.0f32.to_radians(), 140.0f32.to_radians());

    let aspect = if proj_raw[0].abs() > 1e-4 {
        (proj_raw[5] / proj_raw[0]).abs()
    } else if aspect_field.is_finite() && aspect_field > 0.1 {
        aspect_field
    } else {
        16.0 / 9.0
    };

    let pitch = forward.y.clamp(-0.9999, 0.9999).asin();
    let yaw = forward.x.atan2(-forward.z);

    let right = Vec3::new(view_raw[0], view_raw[4], view_raw[8]);
    let up = Vec3::new(view_raw[1], view_raw[5], view_raw[9]);
    let roll_deg = if forward.y.abs() < 0.98 && right.is_finite() && up.is_finite() {
        right.y.atan2(up.y).to_degrees()
    } else {
        0.0
    };

    Some(SyncedCameraSample {
        pos,
        yaw,
        pitch,
        fov_y_rad,
        aspect,
        roll_deg,
        camera_index,
        near_plane,
        far_plane,
        eorzea_hour: None,
        weather_id: None,
        light_level: None,
        housing_ssao: None,
        client_time: None,
        env: None,
        weather: None,
        graphics: None,
        indoor: None,
        territory: None,
    })
}

fn sanitize_finite_range(val: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        fallback
    }
}

fn sanitize_non_neg(val: f32) -> f32 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        0.0
    }
}

pub(super) fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub(super) fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let s: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(s))
}

pub(super) fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(s))
}

pub(super) fn read_i32_le(bytes: &[u8], off: usize) -> Option<i32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(s))
}

pub(super) fn read_i64_le(bytes: &[u8], off: usize) -> Option<i64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(i64::from_le_bytes(s))
}

pub(super) fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(s))
}

pub(super) fn read_f32_le(bytes: &[u8], off: usize) -> Option<f32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(s))
}

pub(super) fn read_mat4_f32(bytes: &[u8]) -> Result<[f32; 16], String> {
    if bytes.len() < 64 {
        return Err("행렬 버퍼 크기 부족".to_string());
    }
    let mut out = [0.0f32; 16];
    for (i, dst) in out.iter_mut().enumerate() {
        let s: [u8; 4] = bytes[i * 4..(i + 1) * 4]
            .try_into()
            .map_err(|_| "행렬 디코드 실패".to_string())?;
        *dst = f32::from_le_bytes(s);
    }
    Ok(out)
}
