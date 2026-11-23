use super::{DAY_SECONDS, GlobalLightingKey, ZoneEnvironment};
use crate::assets::{read_f32, read_i32, read_u32};

pub(super) fn color_linear_bytes(rgb: &[u8]) -> [f32; 3] {
    [
        (rgb[0] as f32 / 255.0).powi(2),
        (rgb[1] as f32 / 255.0).powi(2),
        (rgb[2] as f32 / 255.0).powi(2),
    ]
}

pub(super) fn color_linear(c: &physis::ColorIntensity) -> [f32; 3] {
    color_linear_bytes(&[c.red, c.green, c.blue])
}

pub(super) struct GlobalLightingChannels {
    pub(super) time: f32,
    pub(super) sunlight_rgb: [f32; 3],
    pub(super) sun_raw_int: f32,
    pub(super) moonlight_rgb: [f32; 3],
    pub(super) moon_raw_int: f32,
    pub(super) ambient_light_scale: f32,
    pub(super) ambient_light_saturation: f32,
    pub(super) ambient_attenuation: f32,
    pub(super) extra_ambient_rgb: [f32; 3],
    pub(super) extra_raw_int: f32,
    pub(super) extra_weight: f32,
    pub(super) extra_param: f32,
    pub(super) param0: f32,
    pub(super) param1: f32,
    pub(super) is_dawntrail: bool,
    pub(super) hue_shift: f32,
}

impl GlobalLightingChannels {
    pub(super) fn into_key(self) -> GlobalLightingKey {
        let Self {
            time,
            sunlight_rgb,
            sun_raw_int,
            moonlight_rgb,
            moon_raw_int,
            ambient_light_scale,
            ambient_light_saturation,
            ambient_attenuation,
            extra_ambient_rgb,
            extra_raw_int,
            extra_weight,
            extra_param,
            param0,
            param1,
            is_dawntrail,
            hue_shift,
        } = self;
        let clamp_finite = |v: f32, lo: f32, hi: f32, def: f32| -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { def }
        };
        let amb_scale = if ambient_light_scale.is_finite() && ambient_light_scale > 0.0 {
            ambient_light_scale.clamp(0.2, 4.0)
        } else {
            1.0
        };
        GlobalLightingKey {
            time_sec: if time.is_finite() {
                time.rem_euclid(DAY_SECONDS)
            } else {
                0.0
            },
            sunlight_rgb,
            sunlight_intensity: clamp_finite(sun_raw_int, 0.0, 10.0, 0.5),
            moonlight_rgb,
            moonlight_intensity: clamp_finite(moon_raw_int, 0.0, 10.0, 0.2),
            ambient_scale: amb_scale,
            ambient_saturation: clamp_finite(ambient_light_saturation, 0.0, 2.0, 1.0),
            ambient_attenuation: clamp_finite(ambient_attenuation, 0.0, 10.0, 0.0),
            extra_ambient_rgb,
            extra_ambient_intensity: clamp_finite(extra_raw_int, 0.0, 10.0, 0.0),
            extra_ambient_weight: clamp_finite(extra_weight, 0.0, 1.0, 0.5),
            extra_param: clamp_finite(extra_param, 0.0, 4.0, 1.0),
            param0: if param0.is_finite() { param0 } else { 50.0 },
            param1: if param1.is_finite() { param1 } else { 0.01 },
            hue_shift: if is_dawntrail && hue_shift.is_finite() {
                hue_shift
            } else {
                0.5
            },
        }
    }
}

fn read_color_intensity_raw(data: &[u8], base: usize, rel_off: i32) -> Option<([f32; 3], f32)> {
    let pos = base.checked_add_signed(rel_off as isize)?;
    let slice = data.get(pos..pos + 8)?;
    let intensity = read_f32(slice, 4).ok()?;
    Some((color_linear_bytes(&slice[0..3]), intensity))
}

/// Parses timeline `index == 0` (`GlobalLighting`) directly from raw `.envb` bytes using the
/// retail 44-byte header size (`0x2C`), bypassing upstream `physis` where `GlobalLighting::SIZE`
/// (`52`) shifts all three `ColorIntensity` seek targets backward by 8 bytes.
pub fn parse_envb_global_lighting_raw(
    envb_bytes: &[u8],
    target_weather_id: Option<u16>,
) -> Vec<GlobalLightingKey> {
    if envb_bytes.len() < 12 || envb_bytes.get(0..4) != Some(b"ENVB") {
        return Vec::new();
    }
    let Ok(envs_count) = read_u32(envb_bytes, 8) else {
        return Vec::new();
    };
    let mut sections: Vec<(usize, u32)> = Vec::new();
    let mut pos = 12usize;
    for _ in 0..envs_count {
        if envb_bytes.get(pos..pos + 4) != Some(b"ENVS") {
            break;
        }
        let Ok(off_sec) = read_i32(envb_bytes, pos + 12) else {
            break;
        };
        let Ok(cnt_sec) = read_u32(envb_bytes, pos + 16) else {
            break;
        };
        let Some(sec_start) = (pos + 8).checked_add_signed(off_sec as isize) else {
            break;
        };
        for s in 0..cnt_sec as usize {
            let sec_pos = sec_start + s * 16;
            let Ok(owner_id) = read_u32(envb_bytes, sec_pos + 8) else {
                break;
            };
            sections.push((sec_pos, owner_id));
        }
        pos += 28;
    }

    let has_matching = target_weather_id.is_some_and(|wid| {
        wid != 0
            && sections
                .iter()
                .any(|&(_, owner_id)| owner_id == u32::from(wid))
    });

    let mut out = Vec::new();
    for &(sec_pos, owner_id) in &sections {
        if has_matching && Some(owner_id) != target_weather_id.map(u32::from) {
            continue;
        }
        let Ok(tl_off) = read_u32(envb_bytes, sec_pos) else {
            continue;
        };
        let Ok(tl_cnt) = read_u32(envb_bytes, sec_pos + 4) else {
            continue;
        };
        let tl_base = sec_pos + tl_off as usize;
        for ti in 0..tl_cnt as usize {
            let tl_pos = tl_base + ti * 12;
            let (Ok(data_off), Ok(entry_cnt), Ok(index)) = (
                read_i32(envb_bytes, tl_pos),
                read_u32(envb_bytes, tl_pos + 4),
                read_u32(envb_bytes, tl_pos + 8),
            ) else {
                continue;
            };
            if index != 0 {
                continue;
            }
            let Some(offsets_pos) = tl_pos.checked_add_signed(data_off as isize) else {
                continue;
            };
            for ki in 0..entry_cnt as usize {
                let Ok(entry_off) = read_i32(envb_bytes, offsets_pos + ki * 4) else {
                    continue;
                };
                let Some(kp) = offsets_pos.checked_add_signed(entry_off as isize) else {
                    continue;
                };
                if kp + 0x2C > envb_bytes.len() {
                    continue;
                }
                let (
                    Ok(time),
                    Ok(sun_off),
                    Ok(amb_scale),
                    Ok(amb_sat),
                    Ok(amb_atten),
                    Ok(extra_off),
                    Ok(moon_off),
                    Ok(extra_weight),
                    Ok(extra_param),
                    Ok(param0),
                    Ok(param1),
                ) = (
                    read_f32(envb_bytes, kp),
                    read_i32(envb_bytes, kp + 0x04),
                    read_f32(envb_bytes, kp + 0x08),
                    read_f32(envb_bytes, kp + 0x0C),
                    read_f32(envb_bytes, kp + 0x10),
                    read_i32(envb_bytes, kp + 0x14),
                    read_i32(envb_bytes, kp + 0x18),
                    read_f32(envb_bytes, kp + 0x1C),
                    read_f32(envb_bytes, kp + 0x20),
                    read_f32(envb_bytes, kp + 0x24),
                    read_f32(envb_bytes, kp + 0x28),
                )
                else {
                    continue;
                };
                let Some((sun_rgb, sun_int)) = read_color_intensity_raw(envb_bytes, kp, sun_off)
                else {
                    continue;
                };
                let Some((extra_rgb, extra_int)) =
                    read_color_intensity_raw(envb_bytes, kp, extra_off)
                else {
                    continue;
                };
                let Some((moon_rgb, moon_int)) = read_color_intensity_raw(envb_bytes, kp, moon_off)
                else {
                    continue;
                };
                let is_dawntrail = envb_bytes.get(kp + 0x2C..kp + 0x30) == Some(b"007V");
                let hue_shift = if is_dawntrail {
                    read_f32(envb_bytes, kp + 0x30).unwrap_or(0.5)
                } else {
                    0.5
                };
                out.push(
                    GlobalLightingChannels {
                        time,
                        sunlight_rgb: sun_rgb,
                        sun_raw_int: sun_int,
                        moonlight_rgb: moon_rgb,
                        moon_raw_int: moon_int,
                        ambient_light_scale: amb_scale,
                        ambient_light_saturation: amb_sat,
                        ambient_attenuation: amb_atten,
                        extra_ambient_rgb: extra_rgb,
                        extra_raw_int: extra_int,
                        extra_weight,
                        extra_param,
                        param0,
                        param1,
                        is_dawntrail,
                        hue_shift,
                    }
                    .into_key(),
                );
            }
        }
    }
    out
}

pub(super) fn patch_global_lighting_from_envb_bytes(
    bytes: &[u8],
    target_weather_id: Option<u16>,
    env: &mut ZoneEnvironment,
) {
    let mut raw_keys = super::parse_envb_global_lighting_raw(bytes, target_weather_id);
    if raw_keys.is_empty() {
        return;
    }
    raw_keys.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.lighting_keys = raw_keys;
    let eval = env.evaluate(12.0);
    env.sunlight_color_linear = eval.key_light_rgb;
    env.sunlight_intensity = eval.key_light_intensity;
    env.ambient_scale = eval.ambient_scale;
    env.ambient_saturation = eval.ambient_saturation;
}

pub(super) fn color_intensity_sq(c: &physis::ColorIntensity) -> [f32; 3] {
    let i = if c.intensity.is_finite() {
        c.intensity.max(0.0)
    } else {
        0.0
    };
    [
        ((c.red as f32 / 255.0) * i).powi(2),
        ((c.green as f32 / 255.0) * i).powi(2),
        ((c.blue as f32 / 255.0) * i).powi(2),
    ]
}
