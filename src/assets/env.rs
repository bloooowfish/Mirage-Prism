use glam::Vec3;
use physis::Platform;
use physis::ReadableFile;
use physis::amb::{Amb, AmbSubType, SecondOrderSphericalHarmonics};
use physis::envb::Envb;
use physis::envs::EnvTimelineElement;
use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::lvb::Lvb;

use super::{GameAssets, normalize_path};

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
}

#[derive(Clone, Copy, Debug)]
pub struct ToneMapKey {
    pub time_sec: f32,
    pub curve_blend: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ColorFilterKey {
    pub time_sec: f32,
    pub strength: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub black_point: f32,
    pub white_point: f32,
}

#[derive(Clone, Debug)]
pub struct EvaluatedEnv {
    pub sun_dir: Vec3,
    pub daylight_factor: f32,
    pub key_light_rgb: [f32; 3],
    pub key_light_intensity: f32,
    pub ambient_scale: f32,
    pub ambient_saturation: f32,
    pub ambient_attenuation: f32,
    pub extra_ambient_rgb: [f32; 3],
    pub extra_ambient_intensity: f32,
    pub reflection_intensity: f32,
    pub tonemap_curve_blend: f32,
    pub tonemap_exposure: f32,
    pub color_filter_strength: f32,
    pub color_filter_saturation: f32,
    pub color_filter_brightness: f32,
    pub color_filter_contrast: f32,
    pub color_filter_black_point: f32,
    pub color_filter_white_point: f32,
}

#[derive(Clone, Debug)]
pub struct ZoneEnvironment {
    pub envb_path: Option<String>,
    pub amb_path: Option<String>,
    pub env_map_path: Option<String>,
    /// World-space L1 SH dot vectors: `[wx, wy, wz, l0]`.
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    /// World-space sky L1 SH dot vectors: `[wx, wy, wz, l0]`.
    pub sky_sh_r: [f32; 4],
    pub sky_sh_g: [f32; 4],
    pub sky_sh_b: [f32; 4],
    pub sunlight_color_linear: [f32; 3],
    pub sunlight_intensity: f32,
    pub ambient_scale: f32,
    pub ambient_saturation: f32,
    pub reflection_intensity: f32,
    pub tonemap_curve_blend: f32,
    pub tonemap_exposure: f32,
    pub color_filter_strength: f32,
    pub color_filter_saturation: f32,
    pub color_filter_brightness: f32,
    pub color_filter_contrast: f32,
    pub color_filter_black_point: f32,
    pub color_filter_white_point: f32,
    pub lighting_keys: Vec<GlobalLightingKey>,
    pub tonemap_keys: Vec<ToneMapKey>,
    pub color_filter_keys: Vec<ColorFilterKey>,
}

impl Default for ZoneEnvironment {
    fn default() -> Self {
        // Warm interior defaults matching territory 1251 (h1i3 / evl10854176.amb)
        let ambient_sh_r = [-0.0004, 0.1275, 0.0002, 0.3636];
        let ambient_sh_g = [-0.0003, 0.1126, 0.0002, 0.2764];
        let ambient_sh_b = [-0.0002, 0.0961, 0.0001, 0.1972];
        let mut env = Self {
            envb_path: None,
            amb_path: None,
            env_map_path: None,
            ambient_sh_r,
            ambient_sh_g,
            ambient_sh_b,
            sky_sh_r: scale4(ambient_sh_r, 0.25),
            sky_sh_g: scale4(ambient_sh_g, 0.25),
            sky_sh_b: scale4(ambient_sh_b, 0.25),
            sunlight_color_linear: [0.55, 0.50, 0.44],
            sunlight_intensity: 0.90,
            ambient_scale: 1.0,
            ambient_saturation: 1.0,
            reflection_intensity: 1.0,
            tonemap_curve_blend: 0.85,
            tonemap_exposure: 1.0,
            color_filter_strength: 0.0,
            color_filter_saturation: 1.0,
            color_filter_brightness: 0.0,
            color_filter_contrast: 1.0,
            color_filter_black_point: 0.0,
            color_filter_white_point: 1.0,
            lighting_keys: Vec::new(),
            tonemap_keys: Vec::new(),
            color_filter_keys: Vec::new(),
        };
        let noon = env.evaluate(12.0);
        env.sunlight_color_linear = noon.key_light_rgb;
        env.sunlight_intensity = noon.key_light_intensity;
        env
    }
}

impl ZoneEnvironment {
    pub fn evaluate(&self, eorzea_hour: f32) -> EvaluatedEnv {
        let hour = eorzea_hour.rem_euclid(24.0);
        let time_sec = hour * 3600.0;

        // Sun/moon direction toward the light source (`to_light`):
        // peaks around 12:00 ET, lowers at dawn (06:00) / dusk (18:00), and switches to moonlight at night.
        let day_phase = ((hour - 6.0) / 12.0).clamp(0.0, 1.0);
        let is_day = (6.0..=18.0).contains(&hour);
        let elev_angle = if is_day {
            (std::f32::consts::PI * day_phase).sin() * 1.15 + 0.22
        } else {
            let night_h = if hour < 6.0 { hour + 6.0 } else { hour - 18.0 };
            let np = (night_h / 12.0).clamp(0.0, 1.0);
            (std::f32::consts::PI * np).sin() * 0.95 + 0.25
        };
        let azim = (hour / 24.0) * std::f32::consts::TAU;
        let sun_dir = Vec3::new(
            azim.cos() * elev_angle.cos() * 0.65,
            elev_angle.sin(),
            azim.sin() * elev_angle.cos() * 0.65 + 0.25,
        )
        .normalize_or(Vec3::new(0.28, 0.90, 0.32).normalize());

        let (key_rgb, key_int, amb_scale, amb_sat, amb_atten, extra_rgb, extra_int, daylight_factor) =
            if !self.lighting_keys.is_empty() {
                let k = sample_cyclic(&self.lighting_keys, time_sec, |a, b, t| GlobalLightingKey {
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
                });
                // Smooth day/night transition across 05:30..06:30 and 17:30..18:30 ET
                let sun_weight = if !(5.5..18.5).contains(&hour) {
                    0.0
                } else if hour < 6.5 {
                    (hour - 5.5).clamp(0.0, 1.0)
                } else if hour > 17.5 {
                    (18.5 - hour).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let min_extra = self
                    .lighting_keys
                    .iter()
                    .map(|g| g.extra_ambient_intensity)
                    .fold(f32::INFINITY, f32::min);
                let max_extra = self
                    .lighting_keys
                    .iter()
                    .map(|g| g.extra_ambient_intensity)
                    .fold(0.0f32, f32::max);
                let daylight = if max_extra - min_extra > 0.05 {
                    (k.extra_ambient_intensity / max_extra.max(1.4)).clamp(0.0, 1.0)
                } else if (6.0..=18.0).contains(&hour) {
                    (std::f32::consts::PI * ((hour - 6.0) / 12.0)).sin().max(0.0)
                } else {
                    0.0
                };
                let sun_tint = if max_extra - min_extra > 0.05 {
                    // Indoor ENVB with explicit extra_ambient daytime curve (e.g. genv_h1i0.envb):
                    // avoid blasting bright outdoor moonlight through ceiling slabs at night.
                    let day_col = lerp3(k.sunlight_rgb, k.extra_ambient_rgb, 0.30);
                    let night_col = [0.025, 0.032, 0.048];
                    (
                        lerp3(night_col, day_col, daylight),
                        lerp(0.22, 0.58, daylight),
                    )
                } else if self.lighting_keys.len() == 1 && k.sunlight_intensity <= 0.6 {
                    // Single static interior ENVB curve: gently warm dawn/dusk, cooler dusk/night key
                    let sunset_w = (1.0 - ((hour - 17.5).abs() / 2.0)).clamp(0.0, 1.0);
                    let warm_day = lerp3(k.sunlight_rgb, [0.45, 0.24, 0.14], sunset_w * 0.65);
                    let moon = if k.moonlight_intensity > 0.01 {
                        k.moonlight_rgb
                    } else {
                        [0.02, 0.03, 0.05]
                    };
                    (
                        lerp3(moon, warm_day, sun_weight),
                        lerp(k.moonlight_intensity.max(0.18), k.sunlight_intensity, sun_weight),
                    )
                } else {
                    (
                        lerp3(k.moonlight_rgb, k.sunlight_rgb, sun_weight),
                        lerp(k.moonlight_intensity, k.sunlight_intensity, sun_weight),
                    )
                };
                (
                    sun_tint.0,
                    sun_tint.1,
                    k.ambient_scale,
                    k.ambient_saturation,
                    k.ambient_attenuation,
                    k.extra_ambient_rgb,
                    k.extra_ambient_intensity,
                    daylight,
                )
            } else {
                let daylight = if (6.0..=18.0).contains(&hour) {
                    (std::f32::consts::PI * ((hour - 6.0) / 12.0)).sin().max(0.0)
                } else {
                    0.0
                };
                (
                    self.sunlight_color_linear,
                    self.sunlight_intensity,
                    self.ambient_scale,
                    self.ambient_saturation,
                    0.0,
                    [0.0, 0.0, 0.0],
                    0.0,
                    daylight,
                )
            };

        let tm_blend = if !self.tonemap_keys.is_empty() {
            sample_cyclic(&self.tonemap_keys, time_sec, |a, b, t| ToneMapKey {
                time_sec: 0.0,
                curve_blend: lerp(a.curve_blend, b.curve_blend, t),
            })
            .curve_blend
        } else {
            self.tonemap_curve_blend
        };

        let cf = if !self.color_filter_keys.is_empty() {
            sample_cyclic(&self.color_filter_keys, time_sec, |a, b, t| ColorFilterKey {
                time_sec: 0.0,
                strength: lerp(a.strength, b.strength, t),
                saturation: lerp(a.saturation, b.saturation, t),
                brightness: lerp(a.brightness, b.brightness, t),
                contrast: lerp(a.contrast, b.contrast, t),
                black_point: lerp(a.black_point, b.black_point, t),
                white_point: lerp(a.white_point, b.white_point, t),
            })
        } else {
            ColorFilterKey {
                time_sec: 0.0,
                strength: self.color_filter_strength,
                saturation: self.color_filter_saturation,
                brightness: self.color_filter_brightness,
                contrast: self.color_filter_contrast,
                black_point: self.color_filter_black_point,
                white_point: self.color_filter_white_point,
            }
        };

        EvaluatedEnv {
            sun_dir,
            daylight_factor,
            key_light_rgb: key_rgb,
            key_light_intensity: key_int,
            ambient_scale: amb_scale,
            ambient_saturation: amb_sat,
            ambient_attenuation: amb_atten,
            extra_ambient_rgb: extra_rgb,
            extra_ambient_intensity: extra_int,
            reflection_intensity: self.reflection_intensity,
            tonemap_curve_blend: tm_blend,
            tonemap_exposure: 1.0,
            color_filter_strength: cf.strength,
            color_filter_saturation: cf.saturation,
            color_filter_brightness: cf.brightness,
            color_filter_contrast: cf.contrast,
            color_filter_black_point: cf.black_point,
            color_filter_white_point: cf.white_point,
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

trait TimedKey {
    fn time_sec(&self) -> f32;
}

impl TimedKey for GlobalLightingKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for ToneMapKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

impl TimedKey for ColorFilterKey {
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

fn scale4(v: [f32; 4], s: f32) -> [f32; 4] {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

fn sh_to_dot_vec(sh: &SecondOrderSphericalHarmonics) -> Option<[f32; 4]> {
    // Condon-Shortley sign on L1 X/Y matches evl10854176.amb (negative l1_y => +Y upward brighten).
    let v = [-sh.l1_x, -sh.l1_y, sh.l1_z, sh.l0_constant];
    if v.iter().all(|f| f.is_finite()) {
        Some(v)
    } else {
        None
    }
}

/// Loads territory `.lvb` -> `.envb` and `.lgb` `EnvLocation` (`.amb` + cubemap `.tex`).
pub fn load_zone_environment(
    assets: &mut GameAssets,
    bg_name: &str,
    lgb: &Lgb,
) -> ZoneEnvironment {
    let mut env = ZoneEnvironment::default();

    // 1. Derive .lvb path from TerritoryType.Bg (e.g. "ffxiv/hou_xx/ind/h1i3/level/h1i3")
    let trimmed = normalize_path(bg_name);
    let base = trimmed.strip_suffix(".lvb").unwrap_or(&trimmed);
    let lvb_path = format!("bg/{base}.lvb");
    if let Some(lvb_bytes) = assets.try_read_bytes(&lvb_path) {
        match Lvb::from_existing(Platform::Win32, &lvb_bytes) {
            Ok(lvb) => {
                'outer: for sec in &lvb.sections {
                    for sp in &sec.general.env_spaces {
                        let p = normalize_path(&sp.envb_path.value);
                        if !p.is_empty() {
                            env.envb_path = Some(p);
                            break 'outer;
                        }
                    }
                }
            }
            Err(err) => {
                eprintln!("[env] warning: failed parsing LVB {lvb_path}: {err:?}");
            }
        }
    }

    // 2. Scan ALL LGB layers (including BG_018!) for EnvLocation (.amb & cubemap .tex)
    'envloc: for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            for obj in &layer.objects {
                if let LayerEntryData::EnvLocation(loc) = &obj.data {
                    let amb_p = normalize_path(&loc.ambient_light_asset_path.value);
                    let map_p = normalize_path(&loc.env_map_asset_path.value);
                    if !amb_p.is_empty() && env.amb_path.is_none() {
                        env.amb_path = Some(amb_p);
                    }
                    if !map_p.is_empty() && env.env_map_path.is_none() {
                        env.env_map_path = Some(map_p);
                    }
                    if env.amb_path.is_some() && env.env_map_path.is_some() {
                        break 'envloc;
                    }
                }
            }
        }
    }

    // 3. Parse baked .amb spherical harmonics
    if let Some(amb_path) = env.amb_path.clone()
        && let Some(amb_bytes) = assets.try_read_bytes(&amb_path)
    {
        match Amb::from_existing(Platform::Win32, &amb_bytes) {
            Ok(amb) => match &amb.data {
                AmbSubType::AmbientWeather(aw) => {
                    if let Some(kf) = aw.entries.iter().find_map(|list| list.first()) {
                        if let Some(r) = sh_to_dot_vec(&kf.ambient_light.red) {
                            env.ambient_sh_r = r;
                        }
                        if let Some(g) = sh_to_dot_vec(&kf.ambient_light.green) {
                            env.ambient_sh_g = g;
                        }
                        if let Some(b) = sh_to_dot_vec(&kf.ambient_light.blue) {
                            env.ambient_sh_b = b;
                        }
                        env.sky_sh_r = scale4(env.ambient_sh_r, 0.25);
                        env.sky_sh_g = scale4(env.ambient_sh_g, 0.25);
                        env.sky_sh_b = scale4(env.ambient_sh_b, 0.25);
                    }
                }
                AmbSubType::SkylightSkySetDatabase(db) => {
                    if let Some(sample) = db.samples.first() {
                        if let Some(r) = sh_to_dot_vec(&sample.ambient_light.red) {
                            env.ambient_sh_r = r;
                        }
                        if let Some(g) = sh_to_dot_vec(&sample.ambient_light.green) {
                            env.ambient_sh_g = g;
                        }
                        if let Some(b) = sh_to_dot_vec(&sample.ambient_light.blue) {
                            env.ambient_sh_b = b;
                        }
                        env.sky_sh_r = scale4(env.ambient_sh_r, 0.25);
                        env.sky_sh_g = scale4(env.ambient_sh_g, 0.25);
                        env.sky_sh_b = scale4(env.ambient_sh_b, 0.25);
                    }
                }
            },
            Err(err) => {
                eprintln!("[env] warning: failed parsing AMB {amb_path}: {err:?}");
            }
        }
    }

    // 4. Parse global .envb timelines & apply noon snapshot
    if let Some(envb_path) = env.envb_path.clone()
        && let Some(envb_bytes) = assets.try_read_bytes(&envb_path)
    {
        match Envb::from_existing(Platform::Win32, &envb_bytes) {
            Ok(envb) => apply_envb(&envb, &mut env),
            Err(err) => {
                eprintln!("[env] warning: failed parsing ENVB {envb_path}: {err:?}");
            }
        }
    }

    env
}

fn color_linear(c: &physis::ColorIntensity) -> [f32; 3] {
    [
        (c.red as f32 / 255.0).powi(2),
        (c.green as f32 / 255.0).powi(2),
        (c.blue as f32 / 255.0).powi(2),
    ]
}

pub fn apply_envb(envb: &Envb, env: &mut ZoneEnvironment) {
    for envs in &envb.envs {
        for sec in &envs.sections {
            for tl in &sec.timelines {
                match &tl.data {
                    EnvTimelineElement::GlobalLighting(list) => {
                        for gl in list {
                            let sun_int = if gl.sunlight_color.intensity.is_finite() {
                                gl.sunlight_color.intensity.clamp(0.0, 10.0)
                            } else {
                                0.5
                            };
                            let moon_int = if gl.moonlight_color.intensity.is_finite() {
                                gl.moonlight_color.intensity.clamp(0.0, 10.0)
                            } else {
                                0.2
                            };
                            let amb_scale =
                                if gl.ambient_light_scale.is_finite() && gl.ambient_light_scale > 0.0
                                {
                                    gl.ambient_light_scale.clamp(0.2, 2.5)
                                } else {
                                    1.0
                                };
                            let amb_sat = if gl.ambient_light_saturation.is_finite() {
                                gl.ambient_light_saturation.clamp(0.0, 2.0)
                            } else {
                                1.0
                            };
                            let amb_atten = if gl.ambient_attenuation.is_finite() {
                                gl.ambient_attenuation.clamp(0.0, 10.0)
                            } else {
                                0.0
                            };
                            let extra_int = if gl.extra_ambient_color.intensity.is_finite() {
                                gl.extra_ambient_color.intensity.clamp(0.0, 10.0)
                            } else {
                                0.0
                            };
                            env.lighting_keys.push(GlobalLightingKey {
                                time_sec: gl.time.rem_euclid(DAY_SECONDS),
                                sunlight_rgb: color_linear(&gl.sunlight_color),
                                sunlight_intensity: sun_int,
                                moonlight_rgb: color_linear(&gl.moonlight_color),
                                moonlight_intensity: moon_int,
                                ambient_scale: amb_scale,
                                ambient_saturation: amb_sat,
                                ambient_attenuation: amb_atten,
                                extra_ambient_rgb: color_linear(&gl.extra_ambient_color),
                                extra_ambient_intensity: extra_int,
                            });
                        }
                    }
                    EnvTimelineElement::ToneMapping(list) => {
                        for tm in list {
                            if tm.tone_map_parameter_y.is_finite()
                                && tm.tone_map_parameter_y >= 0.0
                            {
                                env.tonemap_keys.push(ToneMapKey {
                                    time_sec: tm.time.rem_euclid(DAY_SECONDS),
                                    curve_blend: tm.tone_map_parameter_y.clamp(0.0, 1.0),
                                });
                            }
                        }
                    }
                    EnvTimelineElement::ColorFilter(list) => {
                        for cf in list {
                            let bp = if cf.lut_input_black_point.is_finite() {
                                cf.lut_input_black_point.clamp(0.0, 0.5)
                            } else {
                                0.0
                            };
                            let wp = if cf.lut_input_white_point.is_finite()
                                && cf.lut_input_white_point > bp + 0.05
                            {
                                cf.lut_input_white_point.clamp(0.5, 1.0)
                            } else {
                                1.0
                            };
                            env.color_filter_keys.push(ColorFilterKey {
                                time_sec: cf.time.rem_euclid(DAY_SECONDS),
                                strength: if cf.filter_intensity.is_finite() {
                                    cf.filter_intensity.clamp(0.0, 1.0)
                                } else {
                                    0.0
                                },
                                saturation: if cf.saturation.is_finite() {
                                    cf.saturation.clamp(0.0, 2.0)
                                } else {
                                    1.0
                                },
                                brightness: if cf.brightness.is_finite() {
                                    cf.brightness.clamp(-1.0, 1.0)
                                } else {
                                    0.0
                                },
                                contrast: if cf.contrast.is_finite() {
                                    cf.contrast.clamp(0.1, 3.0)
                                } else {
                                    1.0
                                },
                                black_point: bp,
                                white_point: wp,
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
    env.tonemap_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.color_filter_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    let eval = env.evaluate(12.0);
    env.sunlight_color_linear = eval.key_light_rgb;
    env.sunlight_intensity = eval.key_light_intensity;
    env.ambient_scale = eval.ambient_scale;
    env.ambient_saturation = eval.ambient_saturation;
    env.tonemap_curve_blend = eval.tonemap_curve_blend;
    env.tonemap_exposure = 1.0;
    env.color_filter_strength = eval.color_filter_strength;
    env.color_filter_saturation = eval.color_filter_saturation;
    env.color_filter_brightness = eval.color_filter_brightness;
    env.color_filter_contrast = eval.color_filter_contrast;
    env.color_filter_black_point = eval.color_filter_black_point;
    env.color_filter_white_point = eval.color_filter_white_point;
}
