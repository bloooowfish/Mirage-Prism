use super::curves::{lerp, lerp3, lerp4, sample_cyclic};
use super::{
    AmbKeyframe, ColorFilterKey, FakeSpecularKey, FogKey, GlobalLightingKey, LightShaftKey,
    PrecipitationKey, ToneMapKey, WetnessKey, WindKey, ZoneEnvironment,
};
use glam::Vec3;

pub(super) fn sample_sky_sh_from_slice(
    samples: &[[[f32; 4]; 3]],
    hour: f32,
) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let n = samples.len();
    if n == 0 {
        return ([0.0; 4], [0.0; 4], [0.0; 4]);
    }
    if n == 1 {
        return (samples[0][0], samples[0][1], samples[0][2]);
    }
    let pos = (hour.rem_euclid(24.0) / 24.0) * (n as f32);
    let i0 = (pos.floor() as usize) % n;
    let i1 = (i0 + 1) % n;
    let t = pos.fract();
    (
        lerp4(samples[i0][0], samples[i1][0], t),
        lerp4(samples[i0][1], samples[i1][1], t),
        lerp4(samples[i0][2], samples[i1][2], t),
    )
}

impl ZoneEnvironment {
    pub(super) fn lighting(&self, time_sec: f32) -> GlobalLightingKey {
        if !self.lighting_keys.is_empty() {
            sample_cyclic(&self.lighting_keys, time_sec, |a, b, t| GlobalLightingKey {
                time_sec: 0.0,
                sunlight_rgb: lerp3(a.sunlight_rgb, b.sunlight_rgb, t),
                sunlight_intensity: lerp(a.sunlight_intensity, b.sunlight_intensity, t),
                moonlight_rgb: lerp3(a.moonlight_rgb, b.moonlight_rgb, t),
                moonlight_intensity: lerp(a.moonlight_intensity, b.moonlight_intensity, t),
                ambient_scale: lerp(a.ambient_scale, b.ambient_scale, t),
                ambient_saturation: lerp(a.ambient_saturation, b.ambient_saturation, t),
                ambient_attenuation: lerp(a.ambient_attenuation, b.ambient_attenuation, t),
                extra_ambient_rgb: lerp3(a.extra_ambient_rgb, b.extra_ambient_rgb, t),
                extra_ambient_intensity: lerp(
                    a.extra_ambient_intensity,
                    b.extra_ambient_intensity,
                    t,
                ),
                extra_ambient_weight: lerp(a.extra_ambient_weight, b.extra_ambient_weight, t),
                extra_param: lerp(a.extra_param, b.extra_param, t),
                param0: lerp(a.param0, b.param0, t),
                param1: lerp(a.param1, b.param1, t),
                hue_shift: lerp(a.hue_shift, b.hue_shift, t),
            })
        } else {
            GlobalLightingKey {
                time_sec: 0.0,
                sunlight_rgb: self.sunlight_color_linear,
                sunlight_intensity: self.sunlight_intensity,
                moonlight_rgb: [0.02, 0.03, 0.05],
                moonlight_intensity: 0.01,
                ambient_scale: self.ambient_scale,
                ambient_saturation: self.ambient_saturation,
                ambient_attenuation: 0.0,
                extra_ambient_rgb: [0.0, 0.0, 0.0],
                extra_ambient_intensity: 0.0,
                extra_ambient_weight: 0.5,
                extra_param: 1.0,
                param0: 50.0,
                param1: 0.01,
                hue_shift: 0.5,
            }
        }
    }

    pub(super) fn tonemap(&self, time_sec: f32) -> ToneMapKey {
        if !self.tonemap_keys.is_empty() {
            sample_cyclic(&self.tonemap_keys, time_sec, |a, b, t| ToneMapKey {
                time_sec: 0.0,
                adaptation_rate: lerp(a.adaptation_rate, b.adaptation_rate, t),
                key_lum: lerp(a.key_lum, b.key_lum, t),
                min_exp: lerp(a.min_exp, b.min_exp, t),
                max_exp: lerp(a.max_exp, b.max_exp, t),
                curve_blend: lerp(a.curve_blend, b.curve_blend, t),
                blend: lerp(a.blend, b.blend, t),
            })
        } else {
            ToneMapKey {
                time_sec: 0.0,
                adaptation_rate: self.tonemap_adapt_rate,
                key_lum: self.tonemap_key_lum,
                min_exp: self.tonemap_min_exp,
                max_exp: self.tonemap_max_exp,
                curve_blend: self.tonemap_curve_blend,
                blend: self.tonemap_blend,
            }
        }
    }

    pub(super) fn ambient(&self, time_sec: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        if !self.amb_keyframes.is_empty() {
            let kf = sample_cyclic(&self.amb_keyframes, time_sec, |a, b, t| AmbKeyframe {
                time_sec: 0.0,
                rgb: [
                    lerp4(a.rgb[0], b.rgb[0], t),
                    lerp4(a.rgb[1], b.rgb[1], t),
                    lerp4(a.rgb[2], b.rgb[2], t),
                ],
            });
            (kf.rgb[0], kf.rgb[1], kf.rgb[2])
        } else {
            (self.ambient_sh_r, self.ambient_sh_g, self.ambient_sh_b)
        }
    }

    pub fn sample_sky_sh(&self, hour: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        if !self.sky_sh_samples.is_empty() {
            sample_sky_sh_from_slice(&self.sky_sh_samples, hour)
        } else {
            (self.sky_sh_r, self.sky_sh_g, self.sky_sh_b)
        }
    }

    pub(super) fn color_filter(&self, time_sec: f32) -> ColorFilterKey {
        if !self.color_filter_keys.is_empty() {
            sample_cyclic(&self.color_filter_keys, time_sec, |a, b, t| {
                ColorFilterKey {
                    time_sec: 0.0,
                    hue: lerp(a.hue, b.hue, t),
                    saturation: lerp(a.saturation, b.saturation, t),
                    brightness: lerp(a.brightness, b.brightness, t),
                    contrast: lerp(a.contrast, b.contrast, t),
                    tint_rgb: lerp3(a.tint_rgb, b.tint_rgb, t),
                    strength: lerp(a.strength, b.strength, t),
                    sepia: lerp(a.sepia, b.sepia, t),
                    grayscale: lerp(a.grayscale, b.grayscale, t),
                    negative: lerp(a.negative, b.negative, t),
                    black_point: lerp(a.black_point, b.black_point, t),
                    white_point: lerp(a.white_point, b.white_point, t),
                    curve_mid: lerp(a.curve_mid, b.curve_mid, t),
                    curve_s: lerp(a.curve_s, b.curve_s, t),
                    dark_saturation: lerp(a.dark_saturation, b.dark_saturation, t),
                    dark_threshold: lerp(a.dark_threshold, b.dark_threshold, t),
                    dark_range: lerp(a.dark_range, b.dark_range, t),
                    dark_tint_strength: lerp(a.dark_tint_strength, b.dark_tint_strength, t),
                    dark_tint_rgb: lerp3(a.dark_tint_rgb, b.dark_tint_rgb, t),
                }
            })
        } else {
            ColorFilterKey {
                saturation: self.color_filter_saturation,
                brightness: self.color_filter_brightness,
                contrast: self.color_filter_contrast,
                strength: self.color_filter_strength,
                black_point: self.color_filter_black_point,
                white_point: self.color_filter_white_point,
                ..ColorFilterKey::default()
            }
        }
    }

    pub(super) fn fog(&self, time_sec: f32) -> FogKey {
        if !self.fog_keys.is_empty() {
            sample_cyclic(&self.fog_keys, time_sec, |a, b, t| FogKey {
                time_sec: 0.0,
                fog_color: lerp3(a.fog_color, b.fog_color, t),
                fog_start_distance: lerp(a.fog_start_distance, b.fog_start_distance, t),
                fog_intensity_0: lerp(a.fog_intensity_0, b.fog_intensity_0, t),
                fog_fade_distance: lerp(a.fog_fade_distance, b.fog_fade_distance, t),
                fog_intensity_1: lerp(a.fog_intensity_1, b.fog_intensity_1, t),
                fog_blend: lerp(a.fog_blend, b.fog_blend, t),
                is_dawntrail: a.is_dawntrail || b.is_dawntrail,
                fog_density: lerp(a.fog_density, b.fog_density, t),
                exp_fog_height: lerp(a.exp_fog_height, b.exp_fog_height, t),
                fog_height_falloff: lerp(a.fog_height_falloff, b.fog_height_falloff, t),
                start_distance: lerp(a.start_distance, b.start_distance, t),
                fog_min_opacity: lerp(a.fog_min_opacity, b.fog_min_opacity, t),
                fog_density_2: lerp(a.fog_density_2, b.fog_density_2, t),
                exp_fog_height_2_delta: lerp(a.exp_fog_height_2_delta, b.exp_fog_height_2_delta, t),
                fog_height_falloff_2: lerp(a.fog_height_falloff_2, b.fog_height_falloff_2, t),
                inscatter_start: lerp(a.inscatter_start, b.inscatter_start, t),
                inscatter_intensity: lerp(a.inscatter_intensity, b.inscatter_intensity, t),
                inscatter_exponent: lerp(a.inscatter_exponent, b.inscatter_exponent, t),
                inscatter_color: lerp3(a.inscatter_color, b.inscatter_color, t),
                use_height_fog_update: a.use_height_fog_update || b.use_height_fog_update,
            })
        } else {
            FogKey::default()
        }
    }

    pub(super) fn wind(&self, time_sec: f32) -> (Vec3, f32, f32) {
        if !self.wind_keys.is_empty() {
            let wk = sample_cyclic(&self.wind_keys, time_sec, |a, b, t| {
                let diff = (b.azimuth_deg - a.azimuth_deg + 540.0).rem_euclid(360.0) - 180.0;
                WindKey {
                    time_sec: 0.0,
                    azimuth_deg: a.azimuth_deg + diff * t,
                    min_strength: lerp(a.min_strength, b.min_strength, t),
                    max_strength: lerp(a.max_strength, b.max_strength, t),
                    wavelength: lerp(a.wavelength, b.wavelength, t),
                }
            });
            let rad = wk.azimuth_deg.to_radians();
            let dir = Vec3::new(rad.sin(), 0.0, rad.cos()).normalize_or(Vec3::X);
            let strength = (0.5 * (wk.min_strength + wk.max_strength)).clamp(0.0, 3.0);
            let wavelength = if wk.wavelength.is_finite() && wk.wavelength > 0.1 {
                wk.wavelength
            } else {
                10.0
            };
            (dir, strength, wavelength)
        } else {
            (Vec3::new(0.866, 0.0, 0.5).normalize_or(Vec3::X), 0.35, 10.0)
        }
    }

    pub(super) fn wetness(&self, time_sec: f32) -> (f32, f32) {
        if !self.wetness_keys.is_empty() {
            let wt = sample_cyclic(&self.wetness_keys, time_sec, |a, b, t| WetnessKey {
                time_sec: 0.0,
                world_wetness_0: lerp(a.world_wetness_0, b.world_wetness_0, t),
                world_wetness_1: lerp(a.world_wetness_1, b.world_wetness_1, t),
            });
            (
                wt.world_wetness_0.clamp(0.0, 1.0),
                wt.world_wetness_1.clamp(0.0, 1.0),
            )
        } else {
            (0.0, 0.0)
        }
    }

    pub(super) fn rain(&self, time_sec: f32) -> PrecipitationKey {
        sample_precipitation(&self.rain_keys, time_sec)
    }

    pub(super) fn snow(&self, time_sec: f32) -> PrecipitationKey {
        sample_precipitation(&self.snow_keys, time_sec)
    }

    pub(super) fn lightshaft(&self, time_sec: f32) -> ([f32; 3], f32, bool) {
        if !self.lightshaft_keys.is_empty() {
            let ls = sample_cyclic(&self.lightshaft_keys, time_sec, |a, b, t| LightShaftKey {
                time_sec: 0.0,
                color_rgb: lerp3(a.color_rgb, b.color_rgb, t),
                radiance_rgb: lerp3(a.radiance_rgb, b.radiance_rgb, t),
                scale: lerp(a.scale, b.scale, t),
                param: lerp(a.param, b.param, t),
            });
            let max_ch = ls.color_rgb[0].max(ls.color_rgb[1]).max(ls.color_rgb[2]);
            (ls.color_rgb, ls.scale.clamp(0.0, 4.0), max_ch > 1e-3)
        } else {
            ([1.0, 1.0, 1.0], 1.0, false)
        }
    }

    pub(super) fn fake_specular(&self, time_sec: f32) -> ([[f32; 3]; 3], [[f32; 3]; 3], usize) {
        let mut fake_specular_dirs_world = [[0.0f32; 3]; 3];
        let mut fake_specular_colors = [[0.0f32; 3]; 3];
        let mut fake_specular_count = 0usize;
        if !self.fake_specular_keys.is_empty() {
            let fk = sample_cyclic(&self.fake_specular_keys, time_sec, |a, b, t| {
                FakeSpecularKey {
                    time_sec: 0.0,
                    rotation_deg: lerp(a.rotation_deg, b.rotation_deg, t),
                    elevation_deg: lerp3(a.elevation_deg, b.elevation_deg, t),
                    colors_sq: [
                        lerp3(a.colors_sq[0], b.colors_sq[0], t),
                        lerp3(a.colors_sq[1], b.colors_sq[1], t),
                        lerp3(a.colors_sq[2], b.colors_sq[2], t),
                    ],
                }
            });
            const AZ_OFFSETS: [f32; 3] = [-240.0, -120.0, 0.0];
            for (i, &az_off) in AZ_OFFSETS.iter().enumerate() {
                let col = fk.colors_sq[i];
                if col[0] + col[1] + col[2] > 0.0 {
                    let az = (fk.rotation_deg + az_off).to_radians();
                    let el = (-fk.elevation_deg[i]).to_radians();
                    let w = Vec3::new(el.cos() * az.sin(), el.sin(), -el.cos() * az.cos())
                        .normalize_or(Vec3::Y);
                    fake_specular_dirs_world[fake_specular_count] = w.to_array();
                    fake_specular_colors[fake_specular_count] = col;
                    fake_specular_count += 1;
                }
            }
        }
        (
            fake_specular_dirs_world,
            fake_specular_colors,
            fake_specular_count,
        )
    }
}

fn sample_precipitation(keys: &[PrecipitationKey], time_sec: f32) -> PrecipitationKey {
    if keys.is_empty() {
        return PrecipitationKey::default();
    }
    sample_cyclic(keys, time_sec, |a, b, t| PrecipitationKey {
        time_sec: 0.0,
        density: lerp(a.density, b.density, t),
        oscillation_spread: lerp(a.oscillation_spread, b.oscillation_spread, t),
        oscillation_frequency: lerp(a.oscillation_frequency, b.oscillation_frequency, t),
        color_rgb: lerp3(a.color_rgb, b.color_rgb, t),
        color_intensity: lerp(a.color_intensity, b.color_intensity, t),
    })
}
