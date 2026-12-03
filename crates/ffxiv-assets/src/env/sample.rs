use super::curves::{lerp, lerp_color_filter, lerp_fog, lerp3, lerp4, sample_cyclic};
use super::{
    AmbKeyframe, ColorFilterKey, FakeSpecularKey, FogKey, GlobalLightingKey, LightShaftKey,
    PrecipitationKey, ToneMapKey, WindKey, ZoneEnvironment,
};
use glam::Vec3;

const DEFAULT_GLOBAL_LIGHTING: GlobalLightingKey = GlobalLightingKey {
    time_sec: 0.0,
    sunlight_rgb: [0.55, 0.55, 0.55],
    sunlight_intensity: 0.90,
    moonlight_rgb: [0.02, 0.03, 0.05],
    moonlight_intensity: 0.01,
    ambient_scale: 1.5,
    ambient_saturation: 0.6,
    ambient_attenuation: 0.0,
    extra_ambient_rgb: [0.0, 0.0, 0.0],
    extra_ambient_intensity: 0.0,
    extra_ambient_weight: 0.5,
    extra_param: 1.0,
    param0: 50.0,
    param1: 0.01,
    hue_shift: 0.5,
};

const DEFAULT_TONEMAP: ToneMapKey = ToneMapKey {
    time_sec: 0.0,
    adaptation_rate: 2.0,
    key_lum: 0.30,
    min_exp: 1.0,
    max_exp: 3.0,
    curve_blend: 0.95,
    blend: 0.10,
};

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
        if !self.active.lighting_keys.is_empty() {
            sample_cyclic(&self.active.lighting_keys, time_sec, |a, b, t| {
                GlobalLightingKey {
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
                }
            })
        } else {
            DEFAULT_GLOBAL_LIGHTING
        }
    }

    pub(super) fn tonemap(&self, time_sec: f32) -> ToneMapKey {
        if !self.active.tonemap_keys.is_empty() {
            sample_cyclic(&self.active.tonemap_keys, time_sec, |a, b, t| ToneMapKey {
                time_sec: 0.0,
                adaptation_rate: lerp(a.adaptation_rate, b.adaptation_rate, t),
                key_lum: lerp(a.key_lum, b.key_lum, t),
                min_exp: lerp(a.min_exp, b.min_exp, t),
                max_exp: lerp(a.max_exp, b.max_exp, t),
                curve_blend: lerp(a.curve_blend, b.curve_blend, t),
                blend: lerp(a.blend, b.blend, t),
            })
        } else {
            DEFAULT_TONEMAP
        }
    }

    pub(super) fn ambient(&self, time_sec: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        if !self.active.amb_keyframes.is_empty() {
            let kf = sample_cyclic(&self.active.amb_keyframes, time_sec, |a, b, t| {
                AmbKeyframe {
                    time_sec: 0.0,
                    rgb: [
                        lerp4(a.rgb[0], b.rgb[0], t),
                        lerp4(a.rgb[1], b.rgb[1], t),
                        lerp4(a.rgb[2], b.rgb[2], t),
                    ],
                }
            });
            (kf.rgb[0], kf.rgb[1], kf.rgb[2])
        } else {
            (
                self.active.ambient_sh_r,
                self.active.ambient_sh_g,
                self.active.ambient_sh_b,
            )
        }
    }

    pub fn sample_sky_sh(&self, hour: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        if !self.active.sky_sh_samples.is_empty() {
            sample_sky_sh_from_slice(&self.active.sky_sh_samples, hour)
        } else {
            (
                self.active.sky_sh_r,
                self.active.sky_sh_g,
                self.active.sky_sh_b,
            )
        }
    }

    pub(super) fn color_filter(&self, time_sec: f32) -> ColorFilterKey {
        if !self.active.color_filter_keys.is_empty() {
            sample_cyclic(&self.active.color_filter_keys, time_sec, lerp_color_filter)
        } else {
            ColorFilterKey::default()
        }
    }

    pub(super) fn fog(&self, time_sec: f32) -> FogKey {
        if !self.active.fog_keys.is_empty() {
            sample_cyclic(&self.active.fog_keys, time_sec, lerp_fog)
        } else {
            FogKey::default()
        }
    }

    pub(super) fn wind(&self, time_sec: f32) -> (Vec3, f32, f32) {
        if !self.active.wind_keys.is_empty() {
            let wk = sample_cyclic(&self.active.wind_keys, time_sec, |a, b, t| {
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

    pub(super) fn rain(&self, time_sec: f32) -> PrecipitationKey {
        sample_precipitation(&self.active.rain_keys, time_sec)
    }

    pub(super) fn snow(&self, time_sec: f32) -> PrecipitationKey {
        sample_precipitation(&self.active.snow_keys, time_sec)
    }

    pub(super) fn lightshaft(&self, time_sec: f32) -> ([f32; 3], f32, bool) {
        if !self.active.lightshaft_keys.is_empty() {
            let ls = sample_cyclic(&self.active.lightshaft_keys, time_sec, |a, b, t| {
                LightShaftKey {
                    time_sec: 0.0,
                    color_rgb: lerp3(a.color_rgb, b.color_rgb, t),
                    radiance_rgb: lerp3(a.radiance_rgb, b.radiance_rgb, t),
                    scale: lerp(a.scale, b.scale, t),
                    param: lerp(a.param, b.param, t),
                }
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
        if !self.active.fake_specular_keys.is_empty() {
            let fk = sample_cyclic(&self.active.fake_specular_keys, time_sec, |a, b, t| {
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
