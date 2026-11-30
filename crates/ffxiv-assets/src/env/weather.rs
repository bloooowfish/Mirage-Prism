use super::lighting_keys::{
    GlobalLightingChannels, color_intensity_sq, color_linear, parse_envb_global_lighting_for_owner,
};
use super::{
    AmbSlotData, ColorFilterKey, DAY_SECONDS, FakeSpecularKey, FogKey, GlobalLightingKey,
    LightShaftKey, PrecipitationKey, ToneMapKey, WetnessKey, WindKey, ZoneEnvironment,
    ZoneWeatherPreset,
};
use physis::envb::Envb;
use physis::envs::EnvTimelineElement;

#[cfg(any(test, feature = "test-hooks"))]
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
    let mut collected = ZoneWeatherPreset::default();
    for envs in &envb.envs {
        for sec in &envs.sections {
            if has_matching && Some(sec.owner_id) != target_weather_id.map(u32::from) {
                continue;
            }
            for tl in &sec.timelines {
                collect_timeline_element(&tl.data, &mut collected);
            }
        }
    }
    env.lighting_keys.extend(collected.lighting_keys);
    env.fake_specular_keys.extend(collected.fake_specular_keys);
    env.tonemap_keys.extend(collected.tonemap_keys);
    env.color_filter_keys.extend(collected.color_filter_keys);
    env.fog_keys.extend(collected.fog_keys);
    env.wind_keys.extend(collected.wind_keys);
    env.glare.extend(collected.glare);
    env.wetness_keys.extend(collected.wetness_keys);
    env.lightshaft_keys.extend(collected.lightshaft_keys);
    env.rain_keys.extend(collected.rain_keys);
    env.snow_keys.extend(collected.snow_keys);
    sort_env_keys(env);
    env.refresh_noon_summary();
}

pub fn collect_zone_weather_candidates(
    lvb_weather_ids: &[u16; 32],
    envb_owners: &[u32],
) -> Vec<(usize, u16)> {
    let mut out: Vec<(usize, u16)> = Vec::new();
    for (slot, &wid) in lvb_weather_ids.iter().enumerate() {
        if wid != 0 && !out.iter().any(|&(_, existing)| existing == wid) {
            out.push((slot, wid));
        }
    }
    for &owner in envb_owners {
        if let Ok(wid) = u16::try_from(owner)
            && wid != 0
            && !out.iter().any(|&(_, existing)| existing == wid)
        {
            out.push((0, wid));
        }
    }
    out
}

pub(super) fn collect_envb_weather_owners(envb: &Envb) -> Vec<u32> {
    let mut owners = Vec::new();
    for envs in &envb.envs {
        for sec in &envs.sections {
            if sec.owner_id != 0 && !owners.contains(&sec.owner_id) {
                owners.push(sec.owner_id);
            }
        }
    }
    owners
}

fn select_envb_owner_for_weather(envb: &Envb, weather_id: u16) -> Option<u32> {
    let target = u32::from(weather_id);
    let mut distinct_owners: Vec<u32> = Vec::new();
    for envs in &envb.envs {
        for sec in &envs.sections {
            if sec.owner_id == target && target != 0 {
                return Some(target);
            }
            if !distinct_owners.contains(&sec.owner_id) {
                distinct_owners.push(sec.owner_id);
            }
        }
    }
    if distinct_owners.len() == 1 {
        distinct_owners.first().copied()
    } else if distinct_owners.contains(&0) {
        Some(0)
    } else {
        None
    }
}

pub(super) fn extract_weather_preset_from_envb(
    envb: &Envb,
    envb_bytes: &[u8],
    slot: usize,
    weather_id: u16,
) -> ZoneWeatherPreset {
    let mut preset = ZoneWeatherPreset {
        slot,
        weather_id,
        ..ZoneWeatherPreset::default()
    };
    let Some(owner_id) = select_envb_owner_for_weather(envb, weather_id) else {
        return preset;
    };
    for envs in &envb.envs {
        for sec in &envs.sections {
            if sec.owner_id == owner_id {
                if preset.sky_set_id == 0 {
                    preset.sky_set_id = u16::try_from(sec.section_parameter).unwrap_or(0);
                }
                for tl in &sec.timelines {
                    collect_timeline_element(&tl.data, &mut preset);
                }
            }
        }
    }
    sort_preset_keys(&mut preset);
    let raw_keys = parse_envb_global_lighting_for_owner(envb_bytes, owner_id);
    if !raw_keys.is_empty() {
        preset.lighting_keys = raw_keys;
    }
    preset
}

impl ZoneEnvironment {
    pub fn available_weather_ids(&self) -> Vec<u16> {
        if !self.weather_presets.is_empty() {
            return self.weather_presets.iter().map(|p| p.weather_id).collect();
        }
        if self.active_weather_id != 0 {
            vec![self.active_weather_id]
        } else {
            Vec::new()
        }
    }

    pub fn select_weather(&mut self, weather_id: u16) -> bool {
        let Some(idx) = self
            .weather_presets
            .iter()
            .position(|p| p.weather_id == weather_id)
        else {
            return false;
        };
        let target_slot = self.weather_presets[idx].slot;
        if self.active_weather_id == weather_id && self.active_weather_slot == target_slot {
            return false;
        }
        let preset = self.weather_presets[idx].clone();
        self.apply_weather_preset(&preset);
        true
    }

    pub(super) fn apply_weather_preset(&mut self, preset: &ZoneWeatherPreset) {
        self.active_weather_slot = preset.slot;
        self.active_weather_id = preset.weather_id;
        self.sky_set_id = preset.sky_set_id;
        self.sky_sh_samples.clone_from(&preset.sky_sh_samples);
        self.sky_sh_r = preset.sky_sh_r;
        self.sky_sh_g = preset.sky_sh_g;
        self.sky_sh_b = preset.sky_sh_b;
        if preset.has_amb {
            self.sky_vis_sh_l0 = preset.sky_vis_sh_l0;
            self.amb_keyframes = preset.amb_keyframes.clone();
            self.ambient_sh_r = preset.ambient_sh_r;
            self.ambient_sh_g = preset.ambient_sh_g;
            self.ambient_sh_b = preset.ambient_sh_b;
        }
        self.lighting_keys = preset.lighting_keys.clone();
        self.fake_specular_keys = preset.fake_specular_keys.clone();
        self.tonemap_keys = preset.tonemap_keys.clone();
        self.color_filter_keys = preset.color_filter_keys.clone();
        self.fog_keys = preset.fog_keys.clone();
        self.wind_keys = preset.wind_keys.clone();
        self.glare.clone_from(&preset.glare);
        self.wetness_keys = preset.wetness_keys.clone();
        self.lightshaft_keys = preset.lightshaft_keys.clone();
        self.rain_keys = preset.rain_keys.clone();
        self.snow_keys = preset.snow_keys.clone();
        self.refresh_noon_summary();

        for sp in &mut self.env_spaces {
            if let Some(slot_data) = pick_amb_slot(&sp.amb_slots, preset.slot) {
                sp.amb_keyframes = slot_data.amb_keyframes.clone();
                sp.ambient_sh_r = slot_data.ambient_sh_r;
                sp.ambient_sh_g = slot_data.ambient_sh_g;
                sp.ambient_sh_b = slot_data.ambient_sh_b;
                sp.has_baked_amb = slot_data.has_data();
            }
            if let Some(sub) = sp.envb_override.as_deref_mut() {
                sub.select_weather(preset.weather_id);
            }
        }
    }

    pub(super) fn refresh_noon_summary(&mut self) {
        let eval = self.evaluate(12.0);
        self.sunlight_color_linear = eval.key_light_rgb;
        self.sunlight_intensity = eval.key_light_intensity;
        self.ambient_scale = eval.ambient_scale;
        self.ambient_saturation = eval.ambient_saturation;
        self.tonemap_curve_blend = eval.tonemap_curve_blend;
        self.tonemap_blend = eval.tonemap_blend;
        self.tonemap_adapt_rate = eval.tonemap_adapt_rate;
        self.tonemap_key_lum = eval.tonemap_key_lum;
        self.tonemap_min_exp = eval.tonemap_min_exp;
        self.tonemap_max_exp = eval.tonemap_max_exp;
        self.tonemap_exposure = 1.0;
        self.color_filter_strength = eval.color_filter_strength;
        self.color_filter_saturation = eval.color_filter_saturation;
        self.color_filter_brightness = eval.color_filter_brightness;
        self.color_filter_contrast = eval.color_filter_contrast;
        self.color_filter_black_point = eval.color_filter_black_point;
        self.color_filter_white_point = eval.color_filter_white_point;
    }
}

pub(super) fn pick_amb_slot(slots: &[AmbSlotData], active_slot: usize) -> Option<&AmbSlotData> {
    slots
        .get(active_slot)
        .filter(|s| s.has_data())
        .or_else(|| slots.iter().find(|s| s.has_data()))
}

fn collect_timeline_element(data: &EnvTimelineElement, out: &mut ZoneWeatherPreset) {
    match data {
        EnvTimelineElement::GlobalLighting(list) => {
            collect_global_lighting(list, &mut out.lighting_keys);
        }
        EnvTimelineElement::FakeSpecular(list) => {
            collect_fake_specular(list, &mut out.fake_specular_keys);
        }
        EnvTimelineElement::ToneMapping(list) => {
            collect_tone_mapping(list, &mut out.tonemap_keys);
        }
        EnvTimelineElement::ColorFilter(list) => {
            collect_color_filter(list, &mut out.color_filter_keys);
        }
        EnvTimelineElement::VerticalFog(list) => {
            collect_vertical_fog(list, &mut out.fog_keys);
        }
        EnvTimelineElement::Wind(list) => collect_wind(list, &mut out.wind_keys),
        EnvTimelineElement::Wetness(list) => {
            collect_wetness(list, &mut out.wetness_keys);
            out.glare.collect_surface(list);
        }
        EnvTimelineElement::Starfield(list) => out.glare.collect_sky(list),
        EnvTimelineElement::Rain(list) => collect_precipitation(list, &mut out.rain_keys),
        EnvTimelineElement::Snow(list) => collect_precipitation(list, &mut out.snow_keys),
        EnvTimelineElement::LightShaft(list) => {
            collect_light_shaft(list, &mut out.lightshaft_keys);
        }
        _ => {}
    }
}

fn sort_preset_keys(preset: &mut ZoneWeatherPreset) {
    preset.glare.sort();
    preset
        .lighting_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .fake_specular_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .tonemap_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .color_filter_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .fog_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .wind_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .wetness_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .lightshaft_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .rain_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    preset
        .snow_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
}

fn sort_env_keys(env: &mut ZoneEnvironment) {
    env.glare.sort();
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
    env.rain_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    env.snow_keys
        .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
}

fn collect_global_lighting(
    list: &[physis::envs::GlobalLighting],
    out: &mut Vec<GlobalLightingKey>,
) {
    for gl in list {
        out.push(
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

fn collect_fake_specular(list: &[physis::envs::FakeSpecular], out: &mut Vec<FakeSpecularKey>) {
    for fs in list {
        out.push(FakeSpecularKey {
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

fn collect_tone_mapping(list: &[physis::envs::ToneMapping], out: &mut Vec<ToneMapKey>) {
    for tm in list {
        out.push(ToneMapKey {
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

fn collect_color_filter(list: &[physis::envs::ColorFilter], out: &mut Vec<ColorFilterKey>) {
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
        out.push(ColorFilterKey {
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

fn collect_vertical_fog(list: &[physis::envs::VerticalFog], out: &mut Vec<FogKey>) {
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
        out.push(FogKey {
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

fn collect_wind(list: &[physis::envs::Wind], out: &mut Vec<WindKey>) {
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
        out.push(WindKey {
            time_sec: w.time.rem_euclid(DAY_SECONDS),
            azimuth_deg: az,
            min_strength: min_s,
            max_strength: max_s,
            wavelength,
        });
    }
}

fn collect_wetness(list: &[physis::envs::Wetness], out: &mut Vec<WetnessKey>) {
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
        out.push(WetnessKey {
            time_sec: wt.time.rem_euclid(DAY_SECONDS),
            world_wetness_0: w0,
            world_wetness_1: w1,
        });
    }
}

fn collect_precipitation(list: &[physis::envs::WeatherParticles], out: &mut Vec<PrecipitationKey>) {
    let sane = |v: f32, lo: f32, hi: f32| {
        if v.is_finite() { v.clamp(lo, hi) } else { lo }
    };
    for p in list {
        out.push(PrecipitationKey {
            time_sec: if p.time.is_finite() {
                p.time.rem_euclid(DAY_SECONDS)
            } else {
                0.0
            },
            density: sane(p.density, 0.0, 50.0),
            oscillation_spread: sane(p.oscillation_spread, 0.0, 10.0),
            oscillation_frequency: sane(p.oscillation_frequency, 0.0, 10.0),
            color_rgb: color_linear(&p.color),
            color_intensity: sane(p.color.intensity, 0.0, 4.0),
        });
    }
}

fn collect_light_shaft(list: &[physis::envs::LightShaft], out: &mut Vec<LightShaftKey>) {
    for ls in list {
        out.push(LightShaftKey {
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
