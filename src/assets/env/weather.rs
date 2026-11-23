use super::lighting_keys::{GlobalLightingChannels, color_intensity_sq, color_linear};
use super::{
    ColorFilterKey, DAY_SECONDS, FakeSpecularKey, FogKey, LightShaftKey, ToneMapKey, WetnessKey,
    WindKey, ZoneEnvironment,
};
use physis::envb::Envb;
use physis::envs::EnvTimelineElement;

#[cfg(test)]
pub fn apply_envb(envb: &Envb, env: &mut ZoneEnvironment) {
    apply_envb_for_weather(envb, None, env);
}

pub fn apply_envb_for_weather(
    envb: &Envb,
    target_weather_id: Option<u16>,
    env: &mut ZoneEnvironment,
) {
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
                    EnvTimelineElement::GlobalLighting(list) => collect_global_lighting(list, env),
                    EnvTimelineElement::FakeSpecular(list) => collect_fake_specular(list, env),
                    EnvTimelineElement::ToneMapping(list) => collect_tone_mapping(list, env),
                    EnvTimelineElement::ColorFilter(list) => collect_color_filter(list, env),
                    EnvTimelineElement::VerticalFog(list) => collect_vertical_fog(list, env),
                    EnvTimelineElement::Wind(list) => collect_wind(list, env),
                    EnvTimelineElement::Wetness(list) => collect_wetness(list, env),
                    EnvTimelineElement::LightShaft(list) => collect_light_shaft(list, env),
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

fn collect_global_lighting(list: &[physis::envs::GlobalLighting], env: &mut ZoneEnvironment) {
    for gl in list {
        env.lighting_keys.push(
            GlobalLightingChannels {
                time: gl.time,
                sunlight_rgb: color_linear(&gl.sunlight_color),
                sun_raw_int: gl.sunlight_color.intensity,
                moonlight_rgb: color_linear(&gl.moonlight_color),
                moon_raw_int: gl.moonlight_color.intensity,
                ambient_light_scale: gl.ambient_light_scale,
                ambient_light_saturation: gl.ambient_light_saturation,
                ambient_attenuation: gl.ambient_attenuation,
                extra_ambient_rgb: color_linear(&gl.extra_ambient_color),
                extra_raw_int: gl.extra_ambient_color.intensity,
                extra_weight: gl.extra_ambient_color_weight,
                extra_param: gl.extra_param,
                param0: gl.param0,
                param1: gl.param1,
                is_dawntrail: gl.is_dawntrail,
                hue_shift: gl.hue_shift,
            }
            .into_key(),
        );
    }
}

fn collect_fake_specular(list: &[physis::envs::FakeSpecular], env: &mut ZoneEnvironment) {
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

fn collect_tone_mapping(list: &[physis::envs::ToneMapping], env: &mut ZoneEnvironment) {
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

fn collect_color_filter(list: &[physis::envs::ColorFilter], env: &mut ZoneEnvironment) {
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
        let (dark_sat, dark_tx, dark_ty, dark_tz, dark_rgb) = if cf.is_dawntrail {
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

fn collect_vertical_fog(list: &[physis::envs::VerticalFog], env: &mut ZoneEnvironment) {
    let sane = |v: f32, lo: f32, hi: f32, def: f32| {
        if v.is_finite() { v.clamp(lo, hi) } else { def }
    };
    for vf in list {
        let f_int = sane(vf.fog_color.intensity, 0.0, 8.0, 1.0);
        let in_col = if vf.is_dawntrail {
            let i_int = sane(vf.directional_inscattering_color.intensity, 0.0, 8.0, 1.0);
            [
                (vf.directional_inscattering_color.red as f32 / 255.0) * i_int,
                (vf.directional_inscattering_color.green as f32 / 255.0) * i_int,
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
            exp_fog_height: if vf.is_dawntrail && vf.exp_fog_height.is_finite() {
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
            exp_fog_height_2_delta: if vf.is_dawntrail && vf.exp_fog_height_2_delta.is_finite() {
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
                sane(
                    vf.directional_inscattering_start_distance,
                    0.0,
                    10000.0,
                    0.0,
                )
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

fn collect_wind(list: &[physis::envs::Wind], env: &mut ZoneEnvironment) {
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
        let wavelength =
            if w.is_dawntrail && w.layer0_wavelength.is_finite() && w.layer0_wavelength > 0.1 {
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

fn collect_wetness(list: &[physis::envs::Wetness], env: &mut ZoneEnvironment) {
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

fn collect_light_shaft(list: &[physis::envs::LightShaft], env: &mut ZoneEnvironment) {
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
