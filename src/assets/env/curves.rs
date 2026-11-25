use super::{
    AmbKeyframe, ColorFilterKey, DAY_SECONDS, EvaluatedEnv, FakeSpecularKey, FogKey,
    GlobalLightingKey, LightShaftKey, PrecipitationKey, ToneMapKey, WetnessKey, WindKey,
};

pub(super) fn blend_evaluated_env(dst: &mut EvaluatedEnv, src: &EvaluatedEnv, t: f32) {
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
    dst.color_filter_black_point = lerp(
        dst.color_filter_black_point,
        src.color_filter_black_point,
        t,
    );
    dst.color_filter_white_point = lerp(
        dst.color_filter_white_point,
        src.color_filter_white_point,
        t,
    );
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
    dst.sky_sh_r = lerp4(dst.sky_sh_r, src.sky_sh_r, t);
    dst.sky_sh_g = lerp4(dst.sky_sh_g, src.sky_sh_g, t);
    dst.sky_sh_b = lerp4(dst.sky_sh_b, src.sky_sh_b, t);
    dst.glare_inputs = std::array::from_fn(|i| lerp(dst.glare_inputs[i], src.glare_inputs[i], t));
    dst.wetness_0 = lerp(dst.wetness_0, src.wetness_0, t);
    dst.wetness_1 = lerp(dst.wetness_1, src.wetness_1, t);
    dst.rain_density = lerp(dst.rain_density, src.rain_density, t);
    dst.rain_color = lerp3(dst.rain_color, src.rain_color, t);
    dst.snow_density = lerp(dst.snow_density, src.snow_density, t);
    dst.snow_color = lerp3(dst.snow_color, src.snow_color, t);
    dst.snow_sway_spread = lerp(dst.snow_sway_spread, src.snow_sway_spread, t);
    dst.snow_sway_freq = lerp(dst.snow_sway_freq, src.snow_sway_freq, t);
}

pub(super) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(super) fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

pub(super) fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}
pub(super) trait TimedKey {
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

impl TimedKey for PrecipitationKey {
    fn time_sec(&self) -> f32 {
        self.time_sec
    }
}

pub(super) fn sample_cyclic<T: Copy + TimedKey, F: Fn(T, T, f32) -> T>(
    keys: &[T],
    t: f32,
    mix: F,
) -> T {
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
