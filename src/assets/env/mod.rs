mod curves;
mod evaluate;
mod glare;
pub(crate) mod layout;
mod lighting_keys;
mod parse;
mod sample;
mod weather;

use std::collections::BTreeMap;

pub use evaluate::compute_retail_sun_moon_dir;
use glam::Vec3;
use glare::GlareTimeline;
pub(crate) use glare::{glare_merge_weight_x, normalized_glare};
pub use layout::LvbEnvironment;
#[cfg(test)]
pub use layout::extract_lvb_weather_ids_u16;
pub use lighting_keys::parse_envb_global_lighting_raw;
pub use parse::load_zone_environment;
pub use weather::apply_envb_for_weather;
#[cfg(test)]
pub use weather::{apply_envb, collect_zone_weather_candidates};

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

#[derive(Clone, Copy, Debug, Default)]
pub struct PrecipitationKey {
    pub time_sec: f32,
    pub density: f32,
    pub oscillation_spread: f32,
    pub oscillation_frequency: f32,
    pub color_rgb: [f32; 3],
    pub color_intensity: f32,
}

#[derive(Clone, Debug)]
pub struct EvaluatedEnv {
    pub sun_dir: Vec3,
    pub celestial_light_ray: Vec3,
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
    pub sky_sh_r: [f32; 4],
    pub sky_sh_g: [f32; 4],
    pub sky_sh_b: [f32; 4],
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
    #[expect(
        dead_code,
        reason = "preserves the sampled ENVB wavelength alongside wind direction and strength"
    )]
    pub wind_wavelength: f32,
    pub glare_inputs: [f32; 5],
    pub wetness_0: f32,
    pub wetness_1: f32,
    pub lightshaft_color: [f32; 3],
    #[cfg(test)]
    pub lightshaft_scale: f32,
    pub lightshaft_present: bool,
    pub rain_density: f32,
    pub rain_color: [f32; 3],
    pub snow_density: f32,
    pub snow_color: [f32; 3],
    pub snow_sway_spread: f32,
    pub snow_sway_freq: f32,
}

#[derive(Clone, Debug, Default)]
pub struct AmbSlotData {
    pub amb_keyframes: Vec<AmbKeyframe>,
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
}

impl AmbSlotData {
    pub fn has_data(&self) -> bool {
        !self.amb_keyframes.is_empty()
            || self.ambient_sh_r != [0.0; 4]
            || self.ambient_sh_g != [0.0; 4]
            || self.ambient_sh_b != [0.0; 4]
    }
}

#[derive(Clone, Debug, Default)]
pub struct ZoneWeatherPreset {
    pub slot: usize,
    pub weather_id: u16,
    pub sky_set_id: u16,
    pub has_amb: bool,
    pub sky_vis_sh_l0: f32,
    pub amb_keyframes: Vec<AmbKeyframe>,
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    pub sky_sh_samples: Vec<[[f32; 4]; 3]>,
    pub sky_sh_r: [f32; 4],
    pub sky_sh_g: [f32; 4],
    pub sky_sh_b: [f32; 4],
    pub lighting_keys: Vec<GlobalLightingKey>,
    pub fake_specular_keys: Vec<FakeSpecularKey>,
    pub tonemap_keys: Vec<ToneMapKey>,
    pub color_filter_keys: Vec<ColorFilterKey>,
    pub fog_keys: Vec<FogKey>,
    pub wind_keys: Vec<WindKey>,
    pub(crate) glare: GlareTimeline,
    pub wetness_keys: Vec<WetnessKey>,
    pub lightshaft_keys: Vec<LightShaftKey>,
    pub rain_keys: Vec<PrecipitationKey>,
    pub snow_keys: Vec<PrecipitationKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeatherOption {
    pub id: u16,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeatherCatalog {
    pub zone_weathers: Vec<WeatherOption>,
    pub all_names: BTreeMap<u16, String>,
}

impl WeatherCatalog {
    pub fn from_env_and_names(env: &ZoneEnvironment, names: &BTreeMap<u16, String>) -> Self {
        let zone_weathers = env
            .available_weather_ids()
            .into_iter()
            .map(|id| WeatherOption {
                id,
                name: names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| format!("Weather #{id}")),
            })
            .collect();
        Self {
            zone_weathers,
            all_names: names.clone(),
        }
    }

    pub fn name_or_fallback(&self, weather_id: u16) -> String {
        if weather_id == 0 {
            return "Default".to_string();
        }
        self.all_names
            .get(&weather_id)
            .cloned()
            .unwrap_or_else(|| format!("Weather #{weather_id}"))
    }

    pub fn label(&self, weather_id: u16) -> String {
        if weather_id == 0 {
            return "0: Default".to_string();
        }
        format!("{weather_id}: {}", self.name_or_fallback(weather_id))
    }

    pub fn supports(&self, weather_id: u16) -> bool {
        self.zone_weathers.iter().any(|w| w.id == weather_id)
    }
}

#[derive(Clone, Debug)]
pub struct ZoneEnvSpace {
    pub envb_path: String,
    #[expect(
        dead_code,
        reason = "preserves the source EnvSpace index from the layer entry"
    )]
    pub index: i32,
    pub env_location_instance_id: i32,
    pub priority: u8,
    pub effective_range: f32,
    pub ssao_mask: f32,
    pub center: Vec3,
    pub rotation: [f32; 3],
    pub half_extents: Vec3,
    /// `0` = global fallback, `1` = Ellipsoid, `2` = Cuboid, `3` = Cylinder (`physis::layer::EnvSetShape`).
    pub shape: i32,
    pub amb_keyframes: Vec<AmbKeyframe>,
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    pub amb_slots: Vec<AmbSlotData>,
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
            ssao_mask: 1.0,
            center: Vec3::ZERO,
            rotation: [0.0; 3],
            half_extents: Vec3::splat(1.0),
            shape: 2,
            amb_keyframes: Vec::new(),
            ambient_sh_r: [0.0; 4],
            ambient_sh_g: [0.0; 4],
            ambient_sh_b: [0.0; 4],
            amb_slots: Vec::new(),
            sky_vis_sh_l0: 0.0,
            env_map_slice: 0,
            has_baked_amb: false,
            envb_override: None,
        }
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
    pub light_clip_path: Option<String>,
    pub amb_path: Option<String>,
    pub env_map_path: Option<String>,
    pub lvb_weather_ids: [u16; 32],
    pub active_weather_slot: usize,
    pub active_weather_id: u16,
    pub lvb_environment: Option<LvbEnvironment>,
    pub env_spaces: Vec<ZoneEnvSpace>,
    pub env_locations: Vec<ZoneEnvLocation>,
    /// World-space L1 SH dot vectors: `[l1_x, l1_y, l1_z, l0]` (retail positive L1 convention).
    pub ambient_sh_r: [f32; 4],
    pub ambient_sh_g: [f32; 4],
    pub ambient_sh_b: [f32; 4],
    /// World-space sky L1 SH dot vectors: `[l1_x, l1_y, l1_z, l0]`.
    pub sky_set_id: u16,
    pub sky_sh_samples: Vec<[[f32; 4]; 3]>,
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
    pub(crate) glare: GlareTimeline,
    pub wetness_keys: Vec<WetnessKey>,
    pub lightshaft_keys: Vec<LightShaftKey>,
    pub rain_keys: Vec<PrecipitationKey>,
    pub snow_keys: Vec<PrecipitationKey>,
    pub weather_presets: Vec<ZoneWeatherPreset>,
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
            light_clip_path: None,
            amb_path: None,
            env_map_path: None,
            lvb_weather_ids: [0; 32],
            active_weather_slot: 0,
            active_weather_id: 2,
            lvb_environment: None,
            env_spaces: Vec::new(),
            env_locations: Vec::new(),
            ambient_sh_r,
            ambient_sh_g,
            ambient_sh_b,
            sky_set_id: 0,
            sky_sh_samples: Vec::new(),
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
            glare: GlareTimeline::default(),
            wetness_keys: Vec::new(),
            lightshaft_keys: Vec::new(),
            rain_keys: Vec::new(),
            snow_keys: Vec::new(),
            weather_presets: Vec::new(),
        };
        let noon = env.evaluate(12.0);
        env.sunlight_color_linear = noon.key_light_rgb;
        env.sunlight_intensity = noon.key_light_intensity;
        env
    }
}
