use super::{
    AmbKeyframe, ColorFilterKey, DAY_SECONDS, EvaluatedEnv, FakeSpecularKey, FogKey,
    GlobalLightingKey, LightShaftKey, PrecipitationKey, ToneMapKey, WindKey,
};

pub(super) fn lerp_color_filter(a: ColorFilterKey, b: ColorFilterKey, t: f32) -> ColorFilterKey {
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
}

pub(super) fn lerp_fog(a: FogKey, b: FogKey, t: f32) -> FogKey {
    FogKey {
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
    }
}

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
    dst.color_filter = lerp_color_filter(dst.color_filter, src.color_filter, t);
    dst.fog = lerp_fog(dst.fog, src.fog, t);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::ZoneEnvironment;

    #[test]
    fn blend_evaluated_env_interpolates_all_color_filter_and_dawntrail_fog_fields() {
        let mut dst = ZoneEnvironment::default().evaluate(12.0);
        dst.color_filter = ColorFilterKey {
            time_sec: 100.0,
            hue: -20.0,
            saturation: 0.1,
            brightness: -0.2,
            contrast: 0.2,
            tint_rgb: [0.2, 0.4, 0.6],
            strength: 0.2,
            sepia: 0.1,
            grayscale: 0.0,
            negative: 0.2,
            black_point: 0.05,
            white_point: 0.95,
            curve_mid: 0.1,
            curve_s: -0.2,
            dark_saturation: 0.2,
            dark_threshold: 0.1,
            dark_range: 0.4,
            dark_tint_strength: 0.3,
            dark_tint_rgb: [0.1, 0.2, 0.3],
        };
        dst.fog = FogKey {
            time_sec: 200.0,
            fog_color: [0.1, 0.2, 0.3],
            fog_start_distance: 10.0,
            fog_intensity_0: 0.2,
            fog_fade_distance: 100.0,
            fog_intensity_1: 0.4,
            fog_blend: 0.1,
            is_dawntrail: false,
            fog_density: 0.02,
            exp_fog_height: 5.0,
            fog_height_falloff: 0.1,
            start_distance: 2.0,
            fog_min_opacity: 0.1,
            fog_density_2: 0.04,
            exp_fog_height_2_delta: 10.0,
            fog_height_falloff_2: 0.2,
            inscatter_start: 15.0,
            inscatter_intensity: 0.5,
            inscatter_exponent: 4.0,
            inscatter_color: [0.2, 0.3, 0.4],
            use_height_fog_update: false,
        };

        let mut src = dst.clone();
        src.color_filter = ColorFilterKey {
            time_sec: 500.0,
            hue: 60.0,
            saturation: 0.9,
            brightness: 0.6,
            contrast: -0.6,
            tint_rgb: [1.0, 0.8, 0.2],
            strength: 1.0,
            sepia: 0.9,
            grayscale: 0.8,
            negative: 0.6,
            black_point: 0.25,
            white_point: 0.55,
            curve_mid: 0.5,
            curve_s: 0.6,
            dark_saturation: -0.6,
            dark_threshold: 0.5,
            dark_range: 1.2,
            dark_tint_strength: 0.7,
            dark_tint_rgb: [0.9, 0.6, 0.7],
        };
        src.fog = FogKey {
            time_sec: 900.0,
            fog_color: [0.5, 0.6, 0.7],
            fog_start_distance: 50.0,
            fog_intensity_0: 1.0,
            fog_fade_distance: 500.0,
            fog_intensity_1: 0.8,
            fog_blend: 0.9,
            is_dawntrail: true,
            fog_density: 0.10,
            exp_fog_height: 25.0,
            fog_height_falloff: 0.5,
            start_distance: 22.0,
            fog_min_opacity: 0.5,
            fog_density_2: 0.12,
            exp_fog_height_2_delta: 30.0,
            fog_height_falloff_2: 0.6,
            inscatter_start: 55.0,
            inscatter_intensity: 2.5,
            inscatter_exponent: 12.0,
            inscatter_color: [0.6, 0.7, 0.8],
            use_height_fog_update: true,
        };
        src.fog_enabled = true;

        blend_evaluated_env(&mut dst, &src, 0.25);

        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} != {b}");
        near(dst.color_filter.hue, 0.0);
        near(dst.color_filter.saturation, 0.3);
        near(dst.color_filter.brightness, 0.0);
        near(dst.color_filter.contrast, 0.0);
        near(dst.color_filter.tint_rgb[0], 0.4);
        near(dst.color_filter.tint_rgb[1], 0.5);
        near(dst.color_filter.tint_rgb[2], 0.5);
        near(dst.color_filter.strength, 0.4);
        near(dst.color_filter.sepia, 0.3);
        near(dst.color_filter.grayscale, 0.2);
        near(dst.color_filter.negative, 0.3);
        near(dst.color_filter.black_point, 0.1);
        near(dst.color_filter.white_point, 0.85);
        near(dst.color_filter.curve_mid, 0.2);
        near(dst.color_filter.curve_s, 0.0);
        near(dst.color_filter.dark_saturation, 0.0);
        near(dst.color_filter.dark_threshold, 0.2);
        near(dst.color_filter.dark_range, 0.6);
        near(dst.color_filter.dark_tint_strength, 0.4);
        near(dst.color_filter.dark_tint_rgb[0], 0.3);
        near(dst.color_filter.dark_tint_rgb[1], 0.3);
        near(dst.color_filter.dark_tint_rgb[2], 0.4);

        assert!(dst.fog_enabled);
        assert!(dst.fog.is_dawntrail);
        assert!(dst.fog.use_height_fog_update);
        near(dst.fog.fog_color[0], 0.2);
        near(dst.fog.fog_color[1], 0.3);
        near(dst.fog.fog_color[2], 0.4);
        near(dst.fog.fog_start_distance, 20.0);
        near(dst.fog.fog_intensity_0, 0.4);
        near(dst.fog.fog_fade_distance, 200.0);
        near(dst.fog.fog_intensity_1, 0.5);
        near(dst.fog.fog_blend, 0.3);
        near(dst.fog.fog_density, 0.04);
        near(dst.fog.exp_fog_height, 10.0);
        near(dst.fog.fog_height_falloff, 0.2);
        near(dst.fog.start_distance, 7.0);
        near(dst.fog.fog_min_opacity, 0.2);
        near(dst.fog.fog_density_2, 0.06);
        near(dst.fog.exp_fog_height_2_delta, 15.0);
        near(dst.fog.fog_height_falloff_2, 0.3);
        near(dst.fog.inscatter_start, 25.0);
        near(dst.fog.inscatter_intensity, 1.0);
        near(dst.fog.inscatter_exponent, 6.0);
        near(dst.fog.inscatter_color[0], 0.3);
        near(dst.fog.inscatter_color[1], 0.4);
        near(dst.fog.inscatter_color[2], 0.5);
    }
}
