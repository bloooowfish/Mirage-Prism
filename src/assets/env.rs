use std::collections::HashMap;

use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::Platform;
use physis::ReadableFile;
use physis::amb::{Amb, AmbSubType, SecondOrderSphericalHarmonics};
use physis::envb::Envb;
use physis::envs::EnvTimelineElement;
use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::lvb::Lvb;

use super::{GameAssets, normalize_path, read_f32, read_i32, read_u16, read_u32};

const DAY_SECONDS: f32 = 86_400.0;

#[derive(Clone, Copy, Debug)]
pub struct GlobalLightingKey {
    pub time_sec: f32,
    pub sunlight_rgb: [f32; 3],
    pub sunlight_intensity: f32,
    pub moonlight_rgb: [f32; 3],
    pub moonlight_intensity: f32,
    pub ambient_scale: f32,
    pub ambient_saturation: f32,
    pub ambient_attenuation: f32,
    pub extra_ambient_rgb: [f32; 3],
    pub extra_ambient_intensity: f32,
    pub extra_ambient_weight: f32,
    pub extra_param: f32,
    pub param0: f32,
    pub param1: f32,
    pub hue_shift: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct FakeSpecularKey {
    pub time_sec: f32,
    pub rotation_deg: f32,
    pub elevation_deg: [f32; 3],
    /// Already gamma-2 squared with intensity: `((u8/255) * intensity)^2`.
    pub colors_sq: [[f32; 3]; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct ToneMapKey {
    pub time_sec: f32,
    pub adaptation_rate: f32,
    pub key_lum: f32,
    pub min_exp: f32,
    pub max_exp: f32,
    pub curve_blend: f32,
    pub blend: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct AmbKeyframe {
    pub time_sec: f32,
    pub rgb: [[f32; 4]; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct ColorFilterKey {
    pub time_sec: f32,
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub tint_rgb: [f32; 3],
    pub strength: f32,
    pub sepia: f32,
    pub grayscale: f32,
    pub negative: f32,
    pub black_point: f32,
    pub white_point: f32,
    pub curve_mid: f32,
    pub curve_s: f32,
    pub dark_saturation: f32,
    pub dark_threshold: f32,
    pub dark_range: f32,
    pub dark_tint_strength: f32,
    pub dark_tint_rgb: [f32; 3],
}

impl Default for ColorFilterKey {
    fn default() -> Self {
        Self {
            time_sec: 0.0,
            hue: 0.0,
            saturation: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            tint_rgb: [0.0; 3],
            strength: 0.0,
            sepia: 0.0,
            grayscale: 0.0,
            negative: 0.0,
            black_point: 0.0,
            white_point: 1.0,
            curve_mid: 0.0,
            curve_s: 0.0,
            dark_saturation: 0.0,
            dark_threshold: 0.0,
            dark_range: 0.0,
            dark_tint_strength: 0.0,
            dark_tint_rgb: [0.0; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FogKey {
    pub time_sec: f32,
    pub fog_color: [f32; 3],
    pub fog_start_distance: f32,
    pub fog_intensity_0: f32,
    pub fog_fade_distance: f32,
    pub fog_intensity_1: f32,
    pub fog_blend: f32,
    pub is_dawntrail: bool,
    pub fog_density: f32,
    pub exp_fog_height: f32,
    pub fog_height_falloff: f32,
    pub start_distance: f32,
    pub fog_min_opacity: f32,
    pub fog_density_2: f32,
    pub exp_fog_height_2_delta: f32,
    pub fog_height_falloff_2: f32,
    pub inscatter_start: f32,
    pub inscatter_intensity: f32,
    pub inscatter_exponent: f32,
    pub inscatter_color: [f32; 3],
    pub use_height_fog_update: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct WindKey {
    pub time_sec: f32,
    pub azimuth_deg: f32,
    pub min_strength: f32,
    pub max_strength: f32,
    pub wavelength: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct WetnessKey {
    pub time_sec: f32,
    pub world_wetness_0: f32,
    pub world_wetness_1: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct LightShaftKey {
    pub time_sec: f32,
    pub color_rgb: [f32; 3],
    pub radiance_rgb: [f32; 3],
    pub scale: f32,
    pub param: f32,
}

#[derive(Clone, Debug)]
pub struct EvaluatedEnv {
    pub sun_dir: Vec3,
    pub is_day: bool,
    pub daylight_factor: f32,
    pub key_light_rgb: [f32; 3],
    pub key_light_intensity: f32,
    pub dir_light_color_sq: [f32; 3],
    pub ambient_scale: f32,
    pub ambient_saturation: f32,
    pub ambient_attenuation: f32,
    pub ambient_atten_param0: f32,
    pub ambient_atten_param1: f32,
    pub ambient_hue_shift: f32,
    pub extra_ambient_rgb: [f32; 3],
    pub extra_ambient_intensity: f32,
    pub extra_ambient_weight: f32,
    pub local_specular_gain_sq: f32,
    pub fake_specular_dirs_world: [[f32; 3]; 3],
    pub fake_specular_colors: [[f32; 3]; 3],
    pub fake_specular_count: usize,
    pub reflection_intensity: f32,
    pub tonemap_curve_blend: f32,
    pub tonemap_blend: f32,
    pub tonemap_adapt_rate: f32,
    pub tonemap_key_lum: f32,
    pub tonemap_min_exp: f32,
    pub tonemap_max_exp: f32,
    pub tonemap_exposure: f32,
    pub amb_sh_r: [f32; 4],
    pub amb_sh_g: [f32; 4],
    pub amb_sh_b: [f32; 4],
    pub color_filter: ColorFilterKey,
    pub color_filter_strength: f32,
    pub color_filter_saturation: f32,
    pub color_filter_brightness: f32,
    pub color_filter_contrast: f32,
    pub color_filter_black_point: f32,
    pub color_filter_white_point: f32,
    pub fog: FogKey,
    pub fog_enabled: bool,
    pub wind_dir_world: Vec3,
    pub wind_strength: f32,
    #[expect(dead_code, reason = "preserves the sampled ENVB wavelength alongside wind direction and strength")]
    pub wind_wavelength: f32,
    pub wetness_0: f32,
    pub wetness_1: f32,
    pub lightshaft_color: [f32; 3],
    pub lightshaft_scale: f32,
    pub lightshaft_present: bool,
}

#[derive(Clone, Debug)]
pub struct ZoneEnvSpace {
    pub envb_path: String,
    #[expect(dead_code, reason = "preserves the source EnvSpace index from the layer entry")]
    pub index: i32,
    pub env_location_instance_id: i32,
    pub priority: u8,
    pub effective_range: f32,
    pub center: Vec3,
    pub rotation: [f32; 3],
    pub half_extents: Vec3,
    /// `0` = global fallback, `1` = Ellipsoid, `2` = Cuboid, `3` = Cylinder (`physis::layer::EnvSetShape`).
    pub shape: i32,
    pub amb_keyframes: Vec<AmbKeyframe>,
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    pub sky_vis_sh_l0: f32,
    pub env_map_slice: u32,
    pub has_baked_amb: bool,
    pub envb_override: Option<Box<ZoneEnvironment>>,
}

impl Default for ZoneEnvSpace {
    fn default() -> Self {
        Self {
            envb_path: String::new(),
            index: -1,
            env_location_instance_id: -1,
            priority: 0,
            effective_range: 0.0,
            center: Vec3::ZERO,
            rotation: [0.0; 3],
            half_extents: Vec3::splat(1.0),
            shape: 2,
            amb_keyframes: Vec::new(),
            ambient_sh_r: [0.0; 4],
            ambient_sh_g: [0.0; 4],
            ambient_sh_b: [0.0; 4],
            sky_vis_sh_l0: 0.0,
            env_map_slice: 0,
            has_baked_amb: false,
            envb_override: None,
        }
    }
}

impl ZoneEnvSpace {
    /// Returns the OBB world matrix mapping unit local `[-1, +1]^3` into world space,
    /// matching `physis::layer::Transformation` (`EulerRot::XYZ`) and FFXIV half-extents.
    pub fn obb_world_matrix(&self) -> Mat4 {
        let he = if self.half_extents.is_finite() {
            self.half_extents.abs().max(Vec3::splat(1e-3))
        } else {
            Vec3::splat(1.0)
        };
        let rot = Quat::from_euler(
            EulerRot::XYZ,
            self.rotation[0],
            self.rotation[1],
            self.rotation[2],
        );
        Mat4::from_scale_rotation_translation(he, rot, self.center)
    }

    pub fn is_finite_volume(&self) -> bool {
        self.shape != 0 && self.half_extents.is_finite() && self.half_extents.min_element() > 1e-3
    }

    /// Retail priority (`bg_composite.shpk PS[0]`): `priority = u8 + 1 / (8 * hx * hy * hz)` so smaller
    /// enclosed volumes win at equal integer priority.
    pub fn sort_priority(&self) -> f32 {
        let vol = (8.0 * self.half_extents.x * self.half_extents.y * self.half_extents.z)
            .abs()
            .max(1e-4);
        f32::from(self.priority) + 1.0 / vol
    }

    pub fn sample_amb_sh(&self, day_time_sec: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        if !self.amb_keyframes.is_empty() {
            let kf = sample_cyclic(&self.amb_keyframes, day_time_sec, |a, b, t| AmbKeyframe {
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

    /// Computes normalized blend weight in `[0.0, 1.0]` for world-space `pos` inside this volume.
    pub fn containment_weight(&self, pos: Vec3) -> f32 {
        if !self.is_finite_volume() {
            return 0.0;
        }
        let local = self.obb_world_matrix().inverse().transform_point3(pos);
        let d = match self.shape {
            1 => local.length(),
            3 => local.x.hypot(local.z).max(local.y.abs()),
            _ => local.abs().max_element(),
        };
        if d >= 1.0 {
            return 0.0;
        }
        let max_he = self.half_extents.max_element().max(1e-3);
        let fade_frac = if self.effective_range > 0.0 {
            (self.effective_range / max_he).clamp(0.02, 0.95)
        } else {
            0.15
        };
        ((1.0 - d) / fade_frac).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
pub struct ZoneEnvLocation {
    pub instance_id: u32,
    pub amb_path: String,
    pub env_map_path: String,
}

#[derive(Clone, Debug)]
pub struct ZoneEnvironment {
    pub is_indoor_housing: bool,
    pub envb_path: Option<String>,
    pub amb_path: Option<String>,
    pub env_map_path: Option<String>,
    pub lvb_weather_ids: [u16; 32],
    pub active_weather_slot: usize,
    pub active_weather_id: u16,
    pub orbit_latitude_deg: f32,
    pub env_spaces: Vec<ZoneEnvSpace>,
    pub env_locations: Vec<ZoneEnvLocation>,
    /// World-space L1 SH dot vectors: `[l1_x, l1_y, l1_z, l0]` (retail positive L1 convention).
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    /// World-space sky L1 SH dot vectors: `[l1_x, l1_y, l1_z, l0]`.
    pub sky_sh_r: [f32; 4],
    pub sky_sh_g: [f32; 4],
    pub sky_sh_b: [f32; 4],
    pub sky_vis_sh_l0: f32,
    pub amb_keyframes: Vec<AmbKeyframe>,
    pub sunlight_color_linear: [f32; 3],
    pub sunlight_intensity: f32,
    pub ambient_scale: f32,
    pub ambient_saturation: f32,
    pub reflection_intensity: f32,
    pub tonemap_curve_blend: f32,
    pub tonemap_blend: f32,
    pub tonemap_adapt_rate: f32,
    pub tonemap_key_lum: f32,
    pub tonemap_min_exp: f32,
    pub tonemap_max_exp: f32,
    pub tonemap_exposure: f32,
    pub color_filter_strength: f32,
    pub color_filter_saturation: f32,
    pub color_filter_brightness: f32,
    pub color_filter_contrast: f32,
    pub color_filter_black_point: f32,
    pub color_filter_white_point: f32,
    pub lighting_keys: Vec<GlobalLightingKey>,
    pub fake_specular_keys: Vec<FakeSpecularKey>,
    pub tonemap_keys: Vec<ToneMapKey>,
    pub color_filter_keys: Vec<ColorFilterKey>,
    pub fog_keys: Vec<FogKey>,
    pub wind_keys: Vec<WindKey>,
    pub wetness_keys: Vec<WetnessKey>,
    pub lightshaft_keys: Vec<LightShaftKey>,
}

impl Default for ZoneEnvironment {
    fn default() -> Self {
        // Warm interior defaults matching territory 1251 (h1i3 / evl10854176.amb)
        let ambient_sh_r = [-0.000359, -0.127460, 0.000236, 0.363627];
        let ambient_sh_g = [-0.000308, -0.112590, 0.000156, 0.276368];
        let ambient_sh_b = [-0.000214, -0.096126, 0.000086, 0.197175];
        let mut env = Self {
            is_indoor_housing: true,
            envb_path: None,
            amb_path: None,
            env_map_path: None,
            lvb_weather_ids: [0; 32],
            active_weather_slot: 0,
            active_weather_id: 2,
            orbit_latitude_deg: 35.683,
            env_spaces: Vec::new(),
            env_locations: Vec::new(),
            ambient_sh_r,
            ambient_sh_g,
            ambient_sh_b,
            sky_sh_r: [0.0; 4],
            sky_sh_g: [0.0; 4],
            sky_sh_b: [0.0; 4],
            sky_vis_sh_l0: 0.0,
            amb_keyframes: Vec::new(),
            sunlight_color_linear: [0.55, 0.50, 0.44],
            sunlight_intensity: 0.90,
            ambient_scale: 1.5,
            ambient_saturation: 0.6,
            reflection_intensity: 1.0,
            tonemap_curve_blend: 0.95,
            tonemap_blend: 0.10,
            tonemap_adapt_rate: 2.0,
            tonemap_key_lum: 0.30,
            tonemap_min_exp: 1.0,
            tonemap_max_exp: 3.0,
            tonemap_exposure: 1.0,
            color_filter_strength: 0.0,
            color_filter_saturation: 0.0,
            color_filter_brightness: 0.0,
            color_filter_contrast: 0.0,
            color_filter_black_point: 0.0,
            color_filter_white_point: 1.0,
            lighting_keys: Vec::new(),
            fake_specular_keys: Vec::new(),
            tonemap_keys: Vec::new(),
            color_filter_keys: Vec::new(),
            fog_keys: Vec::new(),
            wind_keys: Vec::new(),
            wetness_keys: Vec::new(),
            lightshaft_keys: Vec::new(),
        };
        let noon = env.evaluate(12.0);
        env.sunlight_color_linear = noon.key_light_rgb;
        env.sunlight_intensity = noon.key_light_intensity;
        env
    }
}

/// Retail `EnvSimulator::Update` (`0x140070A4A..0x140071005`) sun/moon light direction.
/// Returns `(dir_toward_light, is_day)`.
pub fn compute_retail_sun_moon_dir(
    day_time_sec: f32,
    latitude_deg: f32,
    power: f32,
    lat_offset_deg: f32,
    min_elev_deg: f32,
    elev_pow: f32,
) -> (Vec3, bool) {
    let t_sec = day_time_sec.rem_euclid(DAY_SECONDS);
    let is_day = (21_600.0..=64_800.0).contains(&t_sec);
    let t = t_sec * 4.0 / DAY_SECONDS;
    let u = if is_day {
        t - 2.0
    } else if t > 1.0 {
        t - 4.0
    } else {
        t
    };

    let angle = u.signum()
        * u.abs().powf(power)
        * (1.0 - lat_offset_deg / 90.0)
        * std::f32::consts::FRAC_PI_2;
    let (sin_a, cos_a) = angle.sin_cos();
    let v0 = Vec3::new(sin_a, -cos_a, 0.0);

    let lat = latitude_deg.to_radians();
    let (sin_lat, cos_lat_raw) = lat.sin_cos();
    let v1 = Vec3::new(
        v0.x,
        v0.y * cos_lat_raw - v0.z * sin_lat,
        v0.y * sin_lat + v0.z * cos_lat_raw,
    );

    let cos_lat = cos_lat_raw.max(0.001);
    let sin_min = min_elev_deg.to_radians().sin();
    let p = (v1.y / cos_lat + 1.0).max(0.0).powf(elev_pow);
    let new_y = -((1.0 - p) * cos_lat * (1.0 - sin_min) + sin_min).clamp(0.0, 1.0);
    let xz_len_sq = v1.x * v1.x + v1.z * v1.z;
    let target_xz = (1.0 - new_y * new_y).max(0.0).sqrt();
    let scale_xz = if xz_len_sq > 1e-8 {
        target_xz / xz_len_sq.sqrt()
    } else {
        0.0
    };
    let light_ray = Vec3::new(v1.x * scale_xz, new_y, v1.z * scale_xz);
    ((-light_ray).normalize_or(Vec3::Y), is_day)
}

/// Extracts `u16[32]` weather IDs from raw `.lvb` `ScnGeneralSection.weather_ids_offset`.
pub fn extract_lvb_weather_ids_u16(lvb_bytes: &[u8]) -> [u16; 32] {
    let mut ids = [0u16; 32];
    if lvb_bytes.len() < 0x54
        || lvb_bytes.get(0..4) != Some(b"LVB1")
        || lvb_bytes.get(12..16) != Some(b"SCN1")
    {
        return ids;
    }
    let Ok(off_gen) = read_i32(lvb_bytes, 12 + 16) else {
        return ids;
    };
    let Some(gen_pos) = (12 + 8usize).checked_add_signed(off_gen as isize) else {
        return ids;
    };
    let Ok(w_off) = read_i32(lvb_bytes, gen_pos + 64) else {
        return ids;
    };
    let Some(w_pos) = gen_pos.checked_add_signed(w_off as isize) else {
        return ids;
    };
    for (i, slot) in ids.iter_mut().enumerate() {
        if let Ok(v) = read_u16(lvb_bytes, w_pos + i * 2) {
            *slot = v;
        } else {
            break;
        }
    }
    ids
}

impl ZoneEnvironment {
    #[expect(clippy::too_many_lines, reason = "remediation: split evaluation of environment channels in C16")]
    pub fn evaluate(&self, eorzea_hour: f32) -> EvaluatedEnv {
        let hour = eorzea_hour.rem_euclid(24.0);
        let time_sec = hour * 3600.0;

        let (sun_dir, is_day) = compute_retail_sun_moon_dir(
            time_sec,
            self.orbit_latitude_deg,
            1.0,
            0.0,
            10.0,
            2.0,
        );

        let gl = if !self.lighting_keys.is_empty() {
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
                extra_ambient_intensity: lerp(a.extra_ambient_intensity, b.extra_ambient_intensity, t),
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
        };

        let daylight_factor = if is_day {
            (std::f32::consts::PI * ((hour - 6.0) / 12.0))
                .sin()
                .max(0.0)
        } else {
            0.0
        };
        let (key_rgb, key_int) = if is_day {
            (gl.sunlight_rgb, gl.sunlight_intensity)
        } else {
            (gl.moonlight_rgb, gl.moonlight_intensity)
        };
        let dir_light_color_sq = [
            key_rgb[0] * key_int * key_int,
            key_rgb[1] * key_int * key_int,
            key_rgb[2] * key_int * key_int,
        ];

        let mut fake_specular_dirs_world = [[0.0f32; 3]; 3];
        let mut fake_specular_colors = [[0.0f32; 3]; 3];
        let mut fake_specular_count = 0usize;
        if !self.fake_specular_keys.is_empty() {
            let fk = sample_cyclic(&self.fake_specular_keys, time_sec, |a, b, t| FakeSpecularKey {
                time_sec: 0.0,
                rotation_deg: lerp(a.rotation_deg, b.rotation_deg, t),
                elevation_deg: lerp3(a.elevation_deg, b.elevation_deg, t),
                colors_sq: [
                    lerp3(a.colors_sq[0], b.colors_sq[0], t),
                    lerp3(a.colors_sq[1], b.colors_sq[1], t),
                    lerp3(a.colors_sq[2], b.colors_sq[2], t),
                ],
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

        let tm = if !self.tonemap_keys.is_empty() {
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
        };

        let (amb_sh_r, amb_sh_g, amb_sh_b) = if !self.amb_keyframes.is_empty() {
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
        };

        let cf = if !self.color_filter_keys.is_empty() {
            sample_cyclic(&self.color_filter_keys, time_sec, |a, b, t| ColorFilterKey {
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
        };

        let fog = if !self.fog_keys.is_empty() {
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
        };
        let fog_enabled = !self.fog_keys.is_empty()
            && (fog.fog_intensity_0 > 1e-4
                || fog.fog_density > 1e-6
                || fog.fog_density_2 > 1e-6);

        let (wind_dir_world, wind_strength, wind_wavelength) = if !self.wind_keys.is_empty() {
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
            (
                Vec3::new(0.866, 0.0, 0.5).normalize_or(Vec3::X),
                0.35,
                10.0,
            )
        };

        let (wetness_0, wetness_1) = if !self.wetness_keys.is_empty() {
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
        };

        let (lightshaft_color, lightshaft_scale, lightshaft_present) =
            if !self.lightshaft_keys.is_empty() {
                let ls = sample_cyclic(&self.lightshaft_keys, time_sec, |a, b, t| LightShaftKey {
                    time_sec: 0.0,
                    color_rgb: lerp3(a.color_rgb, b.color_rgb, t),
                    radiance_rgb: lerp3(a.radiance_rgb, b.radiance_rgb, t),
                    scale: lerp(a.scale, b.scale, t),
                    param: lerp(a.param, b.param, t),
                });
                let max_ch = ls.color_rgb[0]
                    .max(ls.color_rgb[1])
                    .max(ls.color_rgb[2]);
                (ls.color_rgb, ls.scale.clamp(0.0, 4.0), max_ch > 1e-3)
            } else {
                ([1.0, 1.0, 1.0], 1.0, false)
            };

        EvaluatedEnv {
            sun_dir,
            is_day,
            daylight_factor,
            key_light_rgb: key_rgb,
            key_light_intensity: key_int,
            dir_light_color_sq,
            ambient_scale: gl.ambient_scale,
            ambient_saturation: gl.ambient_saturation,
            ambient_attenuation: gl.ambient_attenuation,
            ambient_atten_param0: gl.param0,
            ambient_atten_param1: gl.param1,
            ambient_hue_shift: gl.hue_shift,
            extra_ambient_rgb: gl.extra_ambient_rgb,
            extra_ambient_intensity: gl.extra_ambient_intensity,
            extra_ambient_weight: gl.extra_ambient_weight,
            local_specular_gain_sq: gl.extra_param * gl.extra_param,
            fake_specular_dirs_world,
            fake_specular_colors,
            fake_specular_count,
            reflection_intensity: self.reflection_intensity,
            tonemap_curve_blend: tm.curve_blend,
            tonemap_blend: tm.blend,
            tonemap_adapt_rate: tm.adaptation_rate,
            tonemap_key_lum: tm.key_lum,
            tonemap_min_exp: tm.min_exp,
            tonemap_max_exp: tm.max_exp,
            tonemap_exposure: 1.0,
            amb_sh_r,
            amb_sh_g,
            amb_sh_b,
            color_filter: cf,
            color_filter_strength: cf.strength,
            color_filter_saturation: cf.saturation,
            color_filter_brightness: cf.brightness,
            color_filter_contrast: cf.contrast,
            color_filter_black_point: cf.black_point,
            color_filter_white_point: cf.white_point,
            fog,
            fog_enabled,
            wind_dir_world,
            wind_strength,
            wind_wavelength,
            wetness_0,
            wetness_1,
            lightshaft_color,
            lightshaft_scale,
            lightshaft_present,
        }
    }

    pub fn unique_env_map_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(primary) = &self.env_map_path
            && !primary.is_empty()
        {
            out.push(primary.clone());
        }
        for loc in &self.env_locations {
            if !loc.env_map_path.is_empty() && !out.iter().any(|p| p == &loc.env_map_path) {
                out.push(loc.env_map_path.clone());
            }
        }
        out
    }

    pub fn select_env_location_slice(&self, cam_pos: Vec3) -> usize {
        let paths = self.unique_env_map_paths();
        if paths.len() <= 1 {
            return 0;
        }
        let mut best_priority = f32::NEG_INFINITY;
        let mut best_loc_id: Option<u32> = None;
        for sp in &self.env_spaces {
            if sp.env_location_instance_id <= 0 {
                continue;
            }
            let inside_range =
                sp.effective_range > 0.0 && cam_pos.distance(sp.center) <= sp.effective_range;
            if sp.containment_weight(cam_pos) > 0.0 || inside_range {
                let prio = sp.sort_priority();
                if prio >= best_priority {
                    best_priority = prio;
                    best_loc_id = Some(sp.env_location_instance_id as u32);
                }
            }
        }
        let Some(loc_id) = best_loc_id else {
            return 0;
        };
        let Some(loc) = self
            .env_locations
            .iter()
            .find(|l| l.instance_id == loc_id && !l.env_map_path.is_empty())
        else {
            return 0;
        };
        paths.iter().position(|p| p == &loc.env_map_path).unwrap_or(0)
    }

    /// Evaluates the zone environment at `(eorzea_hour, cam_pos)`, blending active `EnvSpace`
    /// `.envb` overrides in ascending priority order by normalized volume containment weight.
    pub fn evaluate_at(&self, eorzea_hour: f32, cam_pos: Vec3) -> EvaluatedEnv {
        let mut out = self.evaluate(eorzea_hour);
        let mut active: Vec<(f32, f32, &ZoneEnvironment)> = Vec::new();
        for sp in &self.env_spaces {
            if let Some(sub_env) = sp.envb_override.as_deref() {
                let w = sp.containment_weight(cam_pos);
                if w > 0.0 {
                    active.push((sp.sort_priority(), w, sub_env));
                }
            }
        }
        active.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, w, sub_env) in active {
            let ov = sub_env.evaluate(eorzea_hour);
            blend_evaluated_env(&mut out, &ov, w);
        }
        out
    }
}

fn blend_evaluated_env(dst: &mut EvaluatedEnv, src: &EvaluatedEnv, t: f32) {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return;
    }
    dst.key_light_rgb = lerp3(dst.key_light_rgb, src.key_light_rgb, t);
    dst.key_light_intensity = lerp(dst.key_light_intensity, src.key_light_intensity, t);
    dst.dir_light_color_sq = lerp3(dst.dir_light_color_sq, src.dir_light_color_sq, t);
    dst.ambient_scale = lerp(dst.ambient_scale, src.ambient_scale, t);
    dst.ambient_saturation = lerp(dst.ambient_saturation, src.ambient_saturation, t);
    dst.ambient_attenuation = lerp(dst.ambient_attenuation, src.ambient_attenuation, t);
    dst.ambient_atten_param0 = lerp(dst.ambient_atten_param0, src.ambient_atten_param0, t);
    dst.ambient_atten_param1 = lerp(dst.ambient_atten_param1, src.ambient_atten_param1, t);
    dst.ambient_hue_shift = lerp(dst.ambient_hue_shift, src.ambient_hue_shift, t);
    dst.extra_ambient_rgb = lerp3(dst.extra_ambient_rgb, src.extra_ambient_rgb, t);
    dst.extra_ambient_intensity = lerp(dst.extra_ambient_intensity, src.extra_ambient_intensity, t);
    dst.extra_ambient_weight = lerp(dst.extra_ambient_weight, src.extra_ambient_weight, t);
    dst.local_specular_gain_sq = lerp(dst.local_specular_gain_sq, src.local_specular_gain_sq, t);
    dst.reflection_intensity = lerp(dst.reflection_intensity, src.reflection_intensity, t);
    dst.tonemap_curve_blend = lerp(dst.tonemap_curve_blend, src.tonemap_curve_blend, t);
    dst.tonemap_blend = lerp(dst.tonemap_blend, src.tonemap_blend, t);
    dst.tonemap_adapt_rate = lerp(dst.tonemap_adapt_rate, src.tonemap_adapt_rate, t);
    dst.tonemap_key_lum = lerp(dst.tonemap_key_lum, src.tonemap_key_lum, t);
    dst.tonemap_min_exp = lerp(dst.tonemap_min_exp, src.tonemap_min_exp, t);
    dst.tonemap_max_exp = lerp(dst.tonemap_max_exp, src.tonemap_max_exp, t);
    dst.color_filter_strength = lerp(dst.color_filter_strength, src.color_filter_strength, t);
    dst.color_filter_saturation = lerp(dst.color_filter_saturation, src.color_filter_saturation, t);
    dst.color_filter_brightness = lerp(dst.color_filter_brightness, src.color_filter_brightness, t);
    dst.color_filter_contrast = lerp(dst.color_filter_contrast, src.color_filter_contrast, t);
    dst.color_filter_black_point =
        lerp(dst.color_filter_black_point, src.color_filter_black_point, t);
    dst.color_filter_white_point =
        lerp(dst.color_filter_white_point, src.color_filter_white_point, t);
    dst.color_filter.strength = dst.color_filter_strength;
    dst.color_filter.saturation = dst.color_filter_saturation;
    dst.color_filter.brightness = dst.color_filter_brightness;
    dst.color_filter.contrast = dst.color_filter_contrast;
    dst.color_filter.black_point = dst.color_filter_black_point;
    dst.color_filter.white_point = dst.color_filter_white_point;
    dst.color_filter.hue = lerp(dst.color_filter.hue, src.color_filter.hue, t);
    dst.color_filter.tint_rgb = lerp3(dst.color_filter.tint_rgb, src.color_filter.tint_rgb, t);
    dst.fog.fog_color = lerp3(dst.fog.fog_color, src.fog.fog_color, t);
    dst.fog.fog_start_distance = lerp(dst.fog.fog_start_distance, src.fog.fog_start_distance, t);
    dst.fog.fog_intensity_0 = lerp(dst.fog.fog_intensity_0, src.fog.fog_intensity_0, t);
    dst.fog.fog_fade_distance = lerp(dst.fog.fog_fade_distance, src.fog.fog_fade_distance, t);
    dst.fog.fog_intensity_1 = lerp(dst.fog.fog_intensity_1, src.fog.fog_intensity_1, t);
    dst.fog.fog_blend = lerp(dst.fog.fog_blend, src.fog.fog_blend, t);
    dst.fog.fog_density = lerp(dst.fog.fog_density, src.fog.fog_density, t);
    dst.fog_enabled = dst.fog_enabled || (src.fog_enabled && t > 0.01);
    dst.wind_strength = lerp(dst.wind_strength, src.wind_strength, t);
    dst.wetness_0 = lerp(dst.wetness_0, src.wetness_0, t);
    dst.wetness_1 = lerp(dst.wetness_1, src.wetness_1, t);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}

trait TimedKey {
    fn time_sec(&self) -> f32;
}

impl TimedKey for GlobalLightingKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for FakeSpecularKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for ToneMapKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for AmbKeyframe {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for ColorFilterKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for FogKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for WindKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for WetnessKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for LightShaftKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

fn sample_cyclic<T: Copy + TimedKey, F: Fn(T, T, f32) -> T>(keys: &[T], t: f32, mix: F) -> T {
    if keys.len() == 1 {
        return keys[0];
    }
    let idx = keys.partition_point(|k| k.time_sec() <= t);
    let (a, b, span, dt) = if idx == 0 {
        let last = keys[keys.len() - 1];
        let first = keys[0];
        let span = (DAY_SECONDS - last.time_sec() + first.time_sec()).max(1.0);
        let dt = (DAY_SECONDS - last.time_sec()) + t;
        (last, first, span, dt)
    } else if idx >= keys.len() {
        let last = keys[keys.len() - 1];
        let first = keys[0];
        let span = (DAY_SECONDS - last.time_sec() + first.time_sec()).max(1.0);
        let dt = t - last.time_sec();
        (last, first, span, dt)
    } else {
        let prev = keys[idx - 1];
        let next = keys[idx];
        let span = (next.time_sec() - prev.time_sec()).max(1.0);
        let dt = t - prev.time_sec();
        (prev, next, span, dt)
    };
    mix(a, b, (dt / span).clamp(0.0, 1.0))
}

fn sh_to_dot_vec(sh: &SecondOrderSphericalHarmonics) -> Option<[f32; 4]> {
    // Retail FFXIV `SH_Project` (`0x1400862C0`) & `g_AmbientParamArray` (`0x14026ED9D`)
    // use positive (+1.0233279) L1 components without Condon-Shortley negation.
    let v = [sh.l1_x, sh.l1_y, sh.l1_z, sh.l0_constant];
    if v.iter().all(|f| f.is_finite()) {
        Some(v)
    } else {
        None
    }
}

#[derive(Clone)]
struct ParsedAmb {
    amb_keyframes: Vec<AmbKeyframe>,
    ambient_sh_r: [f32; 4],
    ambient_sh_g: [f32; 4],
    ambient_sh_b: [f32; 4],
    sky_vis_sh_l0: f32,
}

fn parse_amb_bytes(amb_path: &str, amb_bytes: &[u8], active_weather_slot: usize) -> Option<ParsedAmb> {
    let amb = match Amb::from_existing(Platform::Win32, amb_bytes) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("[env] warning: failed parsing AMB {amb_path}: {err:?}");
            return None;
        }
    };
    let mut out = ParsedAmb {
        amb_keyframes: Vec::new(),
        ambient_sh_r: [0.0; 4],
        ambient_sh_g: [0.0; 4],
        ambient_sh_b: [0.0; 4],
        sky_vis_sh_l0: 0.0,
    };
    match &amb.data {
        AmbSubType::AmbientWeather(aw) => {
            if aw.sky_visibility_spherical_harmonics.l0_constant.is_finite() {
                out.sky_vis_sh_l0 = aw.sky_visibility_spherical_harmonics.l0_constant;
            }
            let chosen = aw
                .entries
                .get(active_weather_slot)
                .filter(|list| !list.is_empty())
                .or_else(|| aw.entries.iter().find(|list| !list.is_empty()));
            if let Some(list) = chosen {
                for kf in list {
                    if let (Some(r), Some(g), Some(b)) = (
                        sh_to_dot_vec(&kf.ambient_light.red),
                        sh_to_dot_vec(&kf.ambient_light.green),
                        sh_to_dot_vec(&kf.ambient_light.blue),
                    ) {
                        out.amb_keyframes.push(AmbKeyframe {
                            time_sec: kf.time_of_day.rem_euclid(DAY_SECONDS),
                            rgb: [r, g, b],
                        });
                    }
                }
                out.amb_keyframes
                    .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                if let Some(first) = out.amb_keyframes.first() {
                    out.ambient_sh_r = first.rgb[0];
                    out.ambient_sh_g = first.rgb[1];
                    out.ambient_sh_b = first.rgb[2];
                }
            }
        }
        AmbSubType::SkylightSkySetDatabase(db) => {
            if let Some(sample) = db.samples.first() {
                if let Some(r) = sh_to_dot_vec(&sample.ambient_light.red) {
                    out.ambient_sh_r = r;
                }
                if let Some(g) = sh_to_dot_vec(&sample.ambient_light.green) {
                    out.ambient_sh_g = g;
                }
                if let Some(b) = sh_to_dot_vec(&sample.ambient_light.blue) {
                    out.ambient_sh_b = b;
                }
            }
        }
    }
    Some(out)
}

fn load_amb_cached(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmb>>,
    path: &str,
    active_slot: usize,
) -> Option<ParsedAmb> {
    if let Some(cached) = amb_cache.get(path) {
        return cached.clone();
    }
    let parsed = assets
        .try_read_bytes(path)
        .and_then(|bytes| parse_amb_bytes(path, &bytes, active_slot));
    amb_cache.insert(path.to_string(), parsed.clone());
    parsed
}

/// Loads territory `.lvb` -> `.envb` and `.lgb` `EnvLocation` (`.amb` + cubemap `.tex`).
#[expect(clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: separate LGB discovery and environment resource loading in C16")]
pub fn load_zone_environment(
    assets: &mut GameAssets,
    bg_name: &str,
    lgb: &Lgb,
) -> ZoneEnvironment {
    let mut env = ZoneEnvironment::default();

    // 1. Derive .lvb path from TerritoryType.Bg (e.g. "ffxiv/hou_xx/ind/h1i3/level/h1i3")
    let trimmed = normalize_path(bg_name);
    env.is_indoor_housing = trimmed.contains("/hou_xx/ind/");
    let base = trimmed.strip_suffix(".lvb").unwrap_or(&trimmed);
    let lvb_path = format!("bg/{base}.lvb");
    if let Some(lvb_bytes) = assets.try_read_bytes(&lvb_path) {
        env.lvb_weather_ids = extract_lvb_weather_ids_u16(&lvb_bytes);
        if let Some(slot) = env.lvb_weather_ids.iter().position(|&w| w == 2) {
            env.active_weather_slot = slot;
            env.active_weather_id = 2;
        } else if let Some(slot) = env.lvb_weather_ids.iter().position(|&w| w != 0) {
            env.active_weather_slot = slot;
            env.active_weather_id = env.lvb_weather_ids[slot];
        }
        match Lvb::from_existing(Platform::Win32, &lvb_bytes) {
            Ok(lvb) => {
                for sec in &lvb.sections {
                    for sp in &sec.general.env_spaces {
                        let p = normalize_path(&sp.envb_path.value);
                        if !p.is_empty() {
                            if env.envb_path.is_none() {
                                env.envb_path = Some(p.clone());
                            }
                            env.env_spaces.push(ZoneEnvSpace {
                                envb_path: p,
                                index: sp.index,
                                env_location_instance_id: sp.env_location_instance_id,
                                half_extents: Vec3::splat(f32::INFINITY),
                                shape: 0,
                                ..ZoneEnvSpace::default()
                            });
                        }
                    }
                }
            }
            Err(err) => {
                eprintln!("[env] warning: failed parsing LVB {lvb_path}: {err:?}");
            }
        }
    }

    // 2. Scan ALL LGB layers (including BG_018!) for ALL EnvSpace & EnvLocation entries
    for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            for obj in &layer.objects {
                match &obj.data {
                    LayerEntryData::EnvSpace(sp) => {
                        let p = normalize_path(&sp.asset_path.value);
                        if !p.is_empty() {
                            if env.envb_path.is_none() && p.ends_with(".envb") {
                                env.envb_path = Some(p.clone());
                            }
                            let center = Vec3::from(obj.transform.translation);
                            let half_extents = Vec3::new(
                                obj.transform.scale[0].abs() * 0.5,
                                obj.transform.scale[1].abs() * 0.5,
                                obj.transform.scale[2].abs() * 0.5,
                            );
                            env.env_spaces.push(ZoneEnvSpace {
                                envb_path: p,
                                index: -1,
                                env_location_instance_id: sp.bound_instance_id as i32,
                                priority: sp.priority,
                                effective_range: sp.effective_range,
                                center,
                                rotation: obj.transform.rotation,
                                half_extents,
                                shape: sp.shape as i32,
                                ..ZoneEnvSpace::default()
                            });
                        }
                    }
                    LayerEntryData::EnvLocation(loc) => {
                        let amb_p = normalize_path(&loc.ambient_light_asset_path.value);
                        let map_p = normalize_path(&loc.env_map_asset_path.value);
                        env.env_locations.push(ZoneEnvLocation {
                            instance_id: obj.instance_id,
                            amb_path: amb_p.clone(),
                            env_map_path: map_p.clone(),
                        });
                        if !amb_p.is_empty() && env.amb_path.is_none() {
                            env.amb_path = Some(amb_p);
                        }
                        if !map_p.is_empty() && env.env_map_path.is_none() {
                            env.env_map_path = Some(map_p);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(primary_loc_id) = env
        .env_spaces
        .first()
        .map(|s| s.env_location_instance_id)
        .filter(|&id| id > 0)
        && let Some(loc) = env
            .env_locations
            .iter()
            .find(|l| l.instance_id == primary_loc_id as u32)
    {
        if !loc.amb_path.is_empty() {
            env.amb_path = Some(loc.amb_path.clone());
        }
        if !loc.env_map_path.is_empty() {
            env.env_map_path = Some(loc.env_map_path.clone());
        }
    }

    // 3. Parse baked .amb spherical harmonics for active LVB weather slot (deduplicated per path)
    let mut amb_cache: HashMap<String, Option<ParsedAmb>> = HashMap::new();
    let active_slot = env.active_weather_slot;
    if let Some(amb_path) = env.amb_path.clone()
        && let Some(parsed) = load_amb_cached(assets, &mut amb_cache, &amb_path, active_slot)
    {
        env.sky_vis_sh_l0 = parsed.sky_vis_sh_l0;
        if !parsed.amb_keyframes.is_empty() {
            env.amb_keyframes = parsed.amb_keyframes;
            env.ambient_sh_r = parsed.ambient_sh_r;
            env.ambient_sh_g = parsed.ambient_sh_g;
            env.ambient_sh_b = parsed.ambient_sh_b;
        } else if parsed.ambient_sh_r != [0.0; 4]
            || parsed.ambient_sh_g != [0.0; 4]
            || parsed.ambient_sh_b != [0.0; 4]
        {
            env.ambient_sh_r = parsed.ambient_sh_r;
            env.ambient_sh_g = parsed.ambient_sh_g;
            env.ambient_sh_b = parsed.ambient_sh_b;
        }
    }

    // 4. Parse global .envb timelines filtered by active LVB weather ID
    let target_w = (env.active_weather_id != 0).then_some(env.active_weather_id);
    if let Some(envb_path) = env.envb_path.clone()
        && let Some(envb_bytes) = assets.try_read_bytes(&envb_path)
    {
        match Envb::from_existing(Platform::Win32, &envb_bytes) {
            Ok(envb) => {
                apply_envb_for_weather(&envb, target_w, &mut env);
                patch_global_lighting_from_envb_bytes(&envb_bytes, target_w, &mut env);
            }
            Err(err) => {
                eprintln!("[env] warning: failed parsing ENVB {envb_path}: {err:?}");
            }
        }
    }

    // 5. Resolve per-EnvSpace linked EnvLocation (.amb + reflection slice) & optional .envb override
    let unique_maps = env.unique_env_map_paths();
    let mut sub_envb_cache: HashMap<String, Option<ZoneEnvironment>> = HashMap::new();
    for sp in &mut env.env_spaces {
        if sp.env_location_instance_id > 0
            && let Some(loc) = env
                .env_locations
                .iter()
                .find(|l| l.instance_id == sp.env_location_instance_id as u32)
        {
            if !loc.env_map_path.is_empty()
                && let Some(idx) = unique_maps.iter().position(|p| p == &loc.env_map_path)
            {
                sp.env_map_slice = idx as u32;
            }
            if !loc.amb_path.is_empty()
                && let Some(parsed) =
                    load_amb_cached(assets, &mut amb_cache, &loc.amb_path, active_slot)
            {
                sp.ambient_sh_r = parsed.ambient_sh_r;
                sp.ambient_sh_g = parsed.ambient_sh_g;
                sp.ambient_sh_b = parsed.ambient_sh_b;
                sp.amb_keyframes = parsed.amb_keyframes;
                sp.sky_vis_sh_l0 = parsed.sky_vis_sh_l0;
                sp.has_baked_amb = !sp.amb_keyframes.is_empty()
                    || sp.ambient_sh_r != [0.0; 4]
                    || sp.ambient_sh_g != [0.0; 4]
                    || sp.ambient_sh_b != [0.0; 4];
            }
        }
        if !sp.envb_path.is_empty()
            && Some(&sp.envb_path) != env.envb_path.as_ref()
            && sp.envb_path.ends_with(".envb")
        {
            if !sub_envb_cache.contains_key(&sp.envb_path) {
                let loaded = assets.try_read_bytes(&sp.envb_path).and_then(|bytes| {
                    match Envb::from_existing(Platform::Win32, &bytes) {
                        Ok(envb) => {
                            let mut sub = ZoneEnvironment::default();
                            apply_envb_for_weather(&envb, target_w, &mut sub);
                            patch_global_lighting_from_envb_bytes(&bytes, target_w, &mut sub);
                            Some(sub)
                        }
                        Err(err) => {
                            eprintln!(
                                "[env] warning: failed parsing sub-ENVB {}: {err:?}",
                                sp.envb_path
                            );
                            None
                        }
                    }
                });
                sub_envb_cache.insert(sp.envb_path.clone(), loaded);
            }
            if let Some(sub) = sub_envb_cache.get(&sp.envb_path).and_then(|v| v.as_ref()) {
                sp.envb_override = Some(Box::new(sub.clone()));
            }
        }
    }

    env
}

fn color_linear_bytes(rgb: &[u8]) -> [f32; 3] {
    [
        (rgb[0] as f32 / 255.0).powi(2),
        (rgb[1] as f32 / 255.0).powi(2),
        (rgb[2] as f32 / 255.0).powi(2),
    ]
}

fn color_linear(c: &physis::ColorIntensity) -> [f32; 3] {
    color_linear_bytes(&[c.red, c.green, c.blue])
}

#[expect(clippy::too_many_arguments, reason = "remediation: the global lighting key decoder passes individual ENVB channels")]
fn build_global_lighting_key(
    time: f32,
    sunlight_rgb: [f32; 3],
    sun_raw_int: f32,
    moonlight_rgb: [f32; 3],
    moon_raw_int: f32,
    ambient_light_scale: f32,
    ambient_light_saturation: f32,
    ambient_attenuation: f32,
    extra_ambient_rgb: [f32; 3],
    extra_raw_int: f32,
    extra_weight: f32,
    extra_param: f32,
    param0: f32,
    param1: f32,
    is_dawntrail: bool,
    hue_shift: f32,
) -> GlobalLightingKey {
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
        wid != 0 && sections.iter().any(|&(_, owner_id)| owner_id == u32::from(wid))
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
                ) else {
                    continue;
                };
                let Some((sun_rgb, sun_int)) = read_color_intensity_raw(envb_bytes, kp, sun_off) else {
                    continue;
                };
                let Some((extra_rgb, extra_int)) =
                    read_color_intensity_raw(envb_bytes, kp, extra_off)
                else {
                    continue;
                };
                let Some((moon_rgb, moon_int)) =
                    read_color_intensity_raw(envb_bytes, kp, moon_off)
                else {
                    continue;
                };
                let is_dawntrail = envb_bytes.get(kp + 0x2C..kp + 0x30) == Some(b"007V");
                let hue_shift = if is_dawntrail {
                    read_f32(envb_bytes, kp + 0x30).unwrap_or(0.5)
                } else {
                    0.5
                };
                out.push(build_global_lighting_key(
                    time,
                    sun_rgb,
                    sun_int,
                    moon_rgb,
                    moon_int,
                    amb_scale,
                    amb_sat,
                    amb_atten,
                    extra_rgb,
                    extra_int,
                    extra_weight,
                    extra_param,
                    param0,
                    param1,
                    is_dawntrail,
                    hue_shift,
                ));
            }
        }
    }
    out
}

fn patch_global_lighting_from_envb_bytes(
    bytes: &[u8],
    target_weather_id: Option<u16>,
    env: &mut ZoneEnvironment,
) {
    let mut raw_keys = parse_envb_global_lighting_raw(bytes, target_weather_id);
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

fn color_intensity_sq(c: &physis::ColorIntensity) -> [f32; 3] {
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

#[cfg(test)]
pub fn apply_envb(envb: &Envb, env: &mut ZoneEnvironment) {
    apply_envb_for_weather(envb, None, env);
}

#[expect(clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: separate weather selection and individual ENVB section decoders in C16")]
pub fn apply_envb_for_weather(envb: &Envb, target_weather_id: Option<u16>, env: &mut ZoneEnvironment) {
    let has_matching = target_weather_id.is_some_and(|wid| {
        wid != 0
            && envb
                .envs
                .iter()
                .any(|e| e.sections.iter().any(|s| s.owner_id == u32::from(wid)))
    });
    for envs in &envb.envs {
        for sec in &envs.sections {
            if has_matching && Some(sec.owner_id) != target_weather_id.map(u32::from) {
                continue;
            }
            for tl in &sec.timelines {
                match &tl.data {
                    EnvTimelineElement::GlobalLighting(list) => {
                        for gl in list {
                            env.lighting_keys.push(build_global_lighting_key(
                                gl.time,
                                color_linear(&gl.sunlight_color),
                                gl.sunlight_color.intensity,
                                color_linear(&gl.moonlight_color),
                                gl.moonlight_color.intensity,
                                gl.ambient_light_scale,
                                gl.ambient_light_saturation,
                                gl.ambient_attenuation,
                                color_linear(&gl.extra_ambient_color),
                                gl.extra_ambient_color.intensity,
                                gl.extra_ambient_color_weight,
                                gl.extra_param,
                                gl.param0,
                                gl.param1,
                                gl.is_dawntrail,
                                gl.hue_shift,
                            ));
                        }
                    }
                    EnvTimelineElement::FakeSpecular(list) => {
                        for fs in list {
                            env.fake_specular_keys.push(FakeSpecularKey {
                                time_sec: fs.time.rem_euclid(DAY_SECONDS),
                                rotation_deg: if fs.rotation.is_finite() {
                                    fs.rotation
                                } else {
                                    0.0
                                },
                                elevation_deg: [fs.elevation0, fs.elevation1, fs.elevation2],
                                colors_sq: [
                                    color_intensity_sq(&fs.color0),
                                    color_intensity_sq(&fs.color1),
                                    color_intensity_sq(&fs.color2),
                                ],
                            });
                        }
                    }
                    EnvTimelineElement::ToneMapping(list) => {
                        for tm in list {
                            env.tonemap_keys.push(ToneMapKey {
                                time_sec: tm.time.rem_euclid(DAY_SECONDS),
                                adaptation_rate: if tm.adaptation_rate.is_finite() {
                                    tm.adaptation_rate.clamp(0.1, 10.0)
                                } else {
                                    2.0
                                },
                                key_lum: if tm.adapted_luminance_parameter_w.is_finite() {
                                    tm.adapted_luminance_parameter_w.clamp(0.01, 4.0)
                                } else {
                                    0.30
                                },
                                min_exp: if tm.adapted_luminance_parameter_x.is_finite() {
                                    tm.adapted_luminance_parameter_x.clamp(0.05, 16.0)
                                } else {
                                    1.0
                                },
                                max_exp: if tm.adapted_luminance_parameter_y.is_finite() {
                                    tm.adapted_luminance_parameter_y.clamp(0.05, 16.0)
                                } else {
                                    3.0
                                },
                                curve_blend: if tm.tone_map_parameter_y.is_finite() {
                                    tm.tone_map_parameter_y.clamp(0.0, 1.0)
                                } else {
                                    0.95
                                },
                                blend: if tm.tone_map_parameter_x.is_finite() {
                                    tm.tone_map_parameter_x.clamp(0.0, 1.0)
                                } else {
                                    0.10
                                },
                            });
                        }
                    }
                    EnvTimelineElement::ColorFilter(list) => {
                        let sane = |v: f32, lo: f32, hi: f32, def: f32| {
                            if v.is_finite() { v.clamp(lo, hi) } else { def }
                        };
                        for cf in list {
                            let bp = sane(cf.lut_input_black_point, 0.0, 0.99, 0.0);
                            let wp = if cf.lut_input_white_point.is_finite() {
                                cf.lut_input_white_point.clamp(bp + 0.01, 1.0)
                            } else {
                                1.0
                            };
                            let tint_int = sane(cf.filter_color.intensity, 0.0, 4.0, 1.0);
                            let tint_rgb = [
                                (cf.filter_color.red as f32 / 255.0) * tint_int,
                                (cf.filter_color.green as f32 / 255.0) * tint_int,
                                (cf.filter_color.blue as f32 / 255.0) * tint_int,
                            ];
                            let (dark_sat, dark_tx, dark_ty, dark_tz, dark_rgb) = if cf.is_dawntrail
                            {
                                let d_int = sane(cf.dark_filter_tint_color.intensity, 0.0, 4.0, 1.0);
                                (
                                    sane(cf.dark_filter_saturation, -1.0, 1.0, 0.0),
                                    sane(cf.dark_filter_parameter_x, 0.0, 1.0, 0.0),
                                    sane(cf.dark_filter_parameter_y, 0.0, 2.0, 0.0),
                                    sane(cf.dark_filter_tint_amount_and_parameter_z, 0.0, 1.0, 0.0),
                                    [
                                        (cf.dark_filter_tint_color.red as f32 / 255.0) * d_int,
                                        (cf.dark_filter_tint_color.green as f32 / 255.0) * d_int,
                                        (cf.dark_filter_tint_color.blue as f32 / 255.0) * d_int,
                                    ],
                                )
                            } else {
                                (0.0, 0.0, 0.0, 0.0, [0.0; 3])
                            };
                            env.color_filter_keys.push(ColorFilterKey {
                                time_sec: cf.time.rem_euclid(DAY_SECONDS),
                                hue: sane(cf.hue, -180.0, 180.0, 0.0),
                                saturation: sane(cf.saturation, -1.0, 1.0, 0.0),
                                brightness: sane(cf.brightness, -1.0, 1.0, 0.0),
                                contrast: sane(cf.contrast, -1.0, 1.0, 0.0),
                                tint_rgb,
                                strength: sane(cf.filter_intensity, 0.0, 1.0, 0.0),
                                sepia: sane(cf.sepia, 0.0, 1.0, 0.0),
                                grayscale: sane(cf.grayscale, 0.0, 1.0, 0.0),
                                negative: sane(cf.negative, 0.0, 1.0, 0.0),
                                black_point: bp,
                                white_point: wp,
                                curve_mid: 0.0,
                                curve_s: 0.0,
                                dark_saturation: dark_sat,
                                dark_threshold: dark_tx,
                                dark_range: dark_ty,
                                dark_tint_strength: dark_tz,
                                dark_tint_rgb: dark_rgb,
                            });
                        }
                    }
                    EnvTimelineElement::VerticalFog(list) => {
                        let sane = |v: f32, lo: f32, hi: f32, def: f32| {
                            if v.is_finite() { v.clamp(lo, hi) } else { def }
                        };
                        for vf in list {
                            let f_int = sane(vf.fog_color.intensity, 0.0, 8.0, 1.0);
                            let in_col = if vf.is_dawntrail {
                                let i_int =
                                    sane(vf.directional_inscattering_color.intensity, 0.0, 8.0, 1.0);
                                [
                                    (vf.directional_inscattering_color.red as f32 / 255.0) * i_int,
                                    (vf.directional_inscattering_color.green as f32 / 255.0)
                                        * i_int,
                                    (vf.directional_inscattering_color.blue as f32 / 255.0) * i_int,
                                ]
                            } else {
                                [0.0; 3]
                            };
                            env.fog_keys.push(FogKey {
                                time_sec: vf.time.rem_euclid(DAY_SECONDS),
                                fog_color: [
                                    (vf.fog_color.red as f32 / 255.0) * f_int,
                                    (vf.fog_color.green as f32 / 255.0) * f_int,
                                    (vf.fog_color.blue as f32 / 255.0) * f_int,
                                ],
                                fog_start_distance: sane(vf.fog_start_distance, 0.0, 10000.0, 0.0),
                                fog_intensity_0: sane(vf.fog_intensity_0, 0.0, 1.0, 0.0),
                                fog_fade_distance: sane(vf.fog_fade_distance, 1.0, 50000.0, 500.0),
                                fog_intensity_1: sane(vf.fog_intensity_1, 0.0, 1.0, 0.0),
                                fog_blend: sane(vf.fog_blend, 0.0, 1.0, 0.0),
                                is_dawntrail: vf.is_dawntrail,
                                fog_density: if vf.is_dawntrail {
                                    sane(vf.fog_density, 0.0, 100.0, 0.0) * 0.01
                                } else {
                                    0.0
                                },
                                exp_fog_height: if vf.is_dawntrail && vf.exp_fog_height.is_finite()
                                {
                                    vf.exp_fog_height
                                } else {
                                    0.0
                                },
                                fog_height_falloff: if vf.is_dawntrail {
                                    sane(vf.fog_height_falloff, 0.0, 100.0, 0.2) * 0.05
                                } else {
                                    0.01
                                },
                                start_distance: if vf.is_dawntrail {
                                    sane(vf.start_distance, 0.0, 10000.0, 0.0)
                                } else {
                                    0.0
                                },
                                fog_min_opacity: if vf.is_dawntrail {
                                    sane(vf.fog_min_opacity, 0.0, 1.0, 0.0)
                                } else {
                                    0.0
                                },
                                fog_density_2: if vf.is_dawntrail {
                                    sane(vf.fog_density_2_percent, 0.0, 100.0, 0.0) * 0.01
                                } else {
                                    0.0
                                },
                                exp_fog_height_2_delta: if vf.is_dawntrail
                                    && vf.exp_fog_height_2_delta.is_finite()
                                {
                                    vf.exp_fog_height_2_delta
                                } else {
                                    0.0
                                },
                                fog_height_falloff_2: if vf.is_dawntrail {
                                    sane(vf.fog_height_falloff_2, 0.0, 100.0, 0.2) * 0.05
                                } else {
                                    0.01
                                },
                                inscatter_start: if vf.is_dawntrail {
                                    sane(vf.directional_inscattering_start_distance, 0.0, 10000.0, 0.0)
                                } else {
                                    0.0
                                },
                                inscatter_intensity: if vf.is_dawntrail {
                                    sane(vf.directional_inscattering_color_intensity, 0.0, 10.0, 0.0)
                                } else {
                                    0.0
                                },
                                inscatter_exponent: if vf.is_dawntrail {
                                    sane(vf.directional_inscattering_exponent, 1.0, 64.0, 4.0)
                                } else {
                                    4.0
                                },
                                inscatter_color: in_col,
                                use_height_fog_update: vf.is_dawntrail && vf.use_height_fog_update,
                            });
                        }
                    }
                    EnvTimelineElement::Wind(list) => {
                        for w in list {
                            let az = if w.layer0_azimuth.is_finite() {
                                w.layer0_azimuth
                            } else {
                                0.0
                            };
                            let max_s = if w.layer0_max_strength.is_finite() {
                                w.layer0_max_strength.clamp(0.0, 5.0)
                            } else {
                                0.35
                            };
                            let min_s = if w.is_dawntrail && w.layer0_min_strength.is_finite() {
                                w.layer0_min_strength.clamp(0.0, max_s)
                            } else {
                                max_s * 0.6
                            };
                            let wavelength = if w.is_dawntrail
                                && w.layer0_wavelength.is_finite()
                                && w.layer0_wavelength > 0.1
                            {
                                w.layer0_wavelength
                            } else {
                                10.0
                            };
                            env.wind_keys.push(WindKey {
                                time_sec: w.time.rem_euclid(DAY_SECONDS),
                                azimuth_deg: az,
                                min_strength: min_s,
                                max_strength: max_s,
                                wavelength,
                            });
                        }
                    }
                    EnvTimelineElement::Wetness(list) => {
                        for wt in list {
                            let w0 = if wt.world_wetness_parameter0.is_finite() {
                                wt.world_wetness_parameter0.clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let w1 = if wt.world_wetness_parameter1.is_finite() {
                                wt.world_wetness_parameter1.clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            env.wetness_keys.push(WetnessKey {
                                time_sec: wt.time.rem_euclid(DAY_SECONDS),
                                world_wetness_0: w0,
                                world_wetness_1: w1,
                            });
                        }
                    }
                    EnvTimelineElement::LightShaft(list) => {
                        for ls in list {
                            env.lightshaft_keys.push(LightShaftKey {
                                time_sec: ls.time.rem_euclid(DAY_SECONDS),
                                color_rgb: color_linear(&ls.color),
                                radiance_rgb: color_linear(&ls.radiance_color),
                                scale: if ls.scale.is_finite() {
                                    ls.scale.clamp(0.0, 4.0)
                                } else {
                                    1.0
                                },
                                param: if ls.param.is_finite() {
                                    ls.param.clamp(0.0, 4.0)
                                } else {
                                    1.0
                                },
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    env.lighting_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.fake_specular_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.tonemap_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.color_filter_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.fog_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.wind_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.wetness_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.lightshaft_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    let eval = env.evaluate(12.0);
    env.sunlight_color_linear = eval.key_light_rgb;
    env.sunlight_intensity = eval.key_light_intensity;
    env.ambient_scale = eval.ambient_scale;
    env.ambient_saturation = eval.ambient_saturation;
    env.tonemap_curve_blend = eval.tonemap_curve_blend;
    env.tonemap_blend = eval.tonemap_blend;
    env.tonemap_adapt_rate = eval.tonemap_adapt_rate;
    env.tonemap_key_lum = eval.tonemap_key_lum;
    env.tonemap_min_exp = eval.tonemap_min_exp;
    env.tonemap_max_exp = eval.tonemap_max_exp;
    env.tonemap_exposure = 1.0;
    env.color_filter_strength = eval.color_filter_strength;
    env.color_filter_saturation = eval.color_filter_saturation;
    env.color_filter_brightness = eval.color_filter_brightness;
    env.color_filter_contrast = eval.color_filter_contrast;
    env.color_filter_black_point = eval.color_filter_black_point;
    env.color_filter_white_point = eval.color_filter_white_point;
}
