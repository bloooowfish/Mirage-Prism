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
}

impl Default for ZoneEnvironment {
    fn default() -> Self {
        // Warm interior defaults matching territory 1251 (h1i3 / evl10854176.amb)
        let ambient_sh_r = [-0.000359, -0.127460, 0.000236, 0.363627];
        let ambient_sh_g = [-0.000308, -0.112590, 0.000156, 0.276368];
        let ambient_sh_b = [-0.000214, -0.096126, 0.000086, 0.197175];
        let mut env = Self {
            envb_path: None,
            amb_path: None,
            env_map_path: None,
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
            color_filter_saturation: 1.0,
            color_filter_brightness: 0.0,
            color_filter_contrast: 1.0,
            color_filter_black_point: 0.0,
            color_filter_white_point: 1.0,
            lighting_keys: Vec::new(),
            fake_specular_keys: Vec::new(),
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
                    if aw.sky_visibility_spherical_harmonics.l0_constant.is_finite() {
                        env.sky_vis_sh_l0 = aw.sky_visibility_spherical_harmonics.l0_constant;
                    }
                    if let Some(list) = aw.entries.iter().find(|list| !list.is_empty()) {
                        for kf in list {
                            if let (Some(r), Some(g), Some(b)) = (
                                sh_to_dot_vec(&kf.ambient_light.red),
                                sh_to_dot_vec(&kf.ambient_light.green),
                                sh_to_dot_vec(&kf.ambient_light.blue),
                            ) {
                                env.amb_keyframes.push(AmbKeyframe {
                                    time_sec: kf.time_of_day.rem_euclid(DAY_SECONDS),
                                    rgb: [r, g, b],
                                });
                            }
                        }
                        env.amb_keyframes
                            .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                        if let Some(first) = env.amb_keyframes.first() {
                            env.ambient_sh_r = first.rgb[0];
                            env.ambient_sh_g = first.rgb[1];
                            env.ambient_sh_b = first.rgb[2];
                        }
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
                                    gl.ambient_light_scale.clamp(0.2, 4.0)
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
                                extra_ambient_weight: if gl.extra_ambient_color_weight.is_finite() {
                                    gl.extra_ambient_color_weight.clamp(0.0, 1.0)
                                } else {
                                    0.5
                                },
                                extra_param: if gl.extra_param.is_finite() {
                                    gl.extra_param.clamp(0.0, 4.0)
                                } else {
                                    1.0
                                },
                                param0: if gl.param0.is_finite() { gl.param0 } else { 50.0 },
                                param1: if gl.param1.is_finite() { gl.param1 } else { 0.01 },
                                hue_shift: if gl.is_dawntrail && gl.hue_shift.is_finite() {
                                    gl.hue_shift
                                } else {
                                    0.5
                                },
                            });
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
    env.fake_specular_keys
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
