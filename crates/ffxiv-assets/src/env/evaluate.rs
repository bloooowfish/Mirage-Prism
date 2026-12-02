use super::curves::{blend_evaluated_env, lerp4, sample_cyclic};
use super::{AmbKeyframe, DAY_SECONDS, EvaluatedEnv, ZoneEnvSpace, ZoneEnvironment};
use glam::{EulerRot, Mat4, Quat, Vec3};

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

impl ZoneEnvironment {
    pub fn evaluate(&self, eorzea_hour: f32) -> EvaluatedEnv {
        let hour = eorzea_hour.rem_euclid(24.0);
        let time_sec = hour * 3600.0;

        let orbit = self.lvb_environment.map(|g| g.orbit).unwrap_or_default();
        let (sun_dir, is_day) = super::compute_retail_sun_moon_dir(
            time_sec,
            orbit.latitude_deg,
            orbit.power,
            orbit.latitude_offset_deg,
            10.0,
            2.0,
        );
        // Retail `EnvManager + 1680` (`sub_14007ACB0`): unclamped celestial light ray (`min_elev = 0°`),
        // negated if `y >= 0`, consumed by `lightshaft.shpk` (`0x1402AE910`).
        let (celestial_to_light, _) = super::compute_retail_sun_moon_dir(
            time_sec,
            orbit.latitude_deg,
            orbit.power,
            orbit.latitude_offset_deg,
            0.0,
            1.0,
        );
        let mut celestial_light_ray = -celestial_to_light;
        if celestial_light_ray.y >= 0.0 {
            celestial_light_ray = -celestial_light_ray;
        }
        let celestial_light_ray = celestial_light_ray.normalize_or(Vec3::NEG_Y);

        let gl = self.lighting(time_sec);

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

        let (fake_specular_dirs_world, fake_specular_colors, fake_specular_count) =
            self.fake_specular(time_sec);

        let tm = self.tonemap(time_sec);

        let (amb_sh_r, amb_sh_g, amb_sh_b) = self.ambient(time_sec);
        let (sky_sh_r, sky_sh_g, sky_sh_b) = if self.is_indoor_housing {
            ([0.0; 4], [0.0; 4], [0.0; 4])
        } else {
            self.sample_sky_sh(hour)
        };

        let cf = self.color_filter(time_sec);

        let fog = self.fog(time_sec);
        let fog_enabled = !self.fog_keys.is_empty()
            && (fog.fog_intensity_0 > 1e-4 || fog.fog_density > 1e-6 || fog.fog_density_2 > 1e-6);

        let (wind_dir_world, wind_strength, wind_wavelength) = self.wind(time_sec);

        let rain_key = self.rain(time_sec);
        let (wetness_0, wetness_1) =
            evaluate_world_wetness(self.is_indoor_housing, rain_key.density);

        let (lightshaft_color, _lightshaft_scale, lightshaft_present) = self.lightshaft(time_sec);

        let (rain_density, rain_color, snow_density, snow_color, snow_sway_spread, snow_sway_freq) =
            if self.is_indoor_housing {
                (0.0, [0.78, 0.84, 0.92], 0.0, [0.95, 0.97, 1.0], 0.0, 0.0)
            } else {
                evaluate_precipitation(self.active_weather_id, rain_key, self.snow(time_sec))
            };

        EvaluatedEnv {
            sun_dir,
            celestial_light_ray,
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
            sky_sh_r,
            sky_sh_g,
            sky_sh_b,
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
            glare_inputs: self.glare.sample(time_sec),
            wetness_0,
            wetness_1,
            lightshaft_color,
            #[cfg(any(test, feature = "test-hooks"))]
            lightshaft_scale: _lightshaft_scale,
            lightshaft_present,
            rain_density,
            rain_color,
            snow_density,
            snow_color,
            snow_sway_spread,
            snow_sway_freq,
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
        paths
            .iter()
            .position(|p| p == &loc.env_map_path)
            .unwrap_or(0)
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

/// Computes retail `g_WetnessParameter` `cb4[0].xy = [w, 1.0 - 0.5 * w]` from ENVB `idx=3`
/// `Rain` `+0x04` density (`sub_1400848C0:46-70`, `sub_140074D90:859-997`, `sub_140278DB0:277-298`).
/// Indoor housing always evaluates dry `(0.0, 1.0)`.
pub fn evaluate_world_wetness(is_indoor_housing: bool, raw_rain_density: f32) -> (f32, f32) {
    if is_indoor_housing || !raw_rain_density.is_finite() || raw_rain_density <= 0.0 {
        return (0.0, 1.0);
    }
    let w = raw_rain_density.clamp(0.0, 1.0);
    (w, 1.0 - 0.5 * w)
}

fn normalize_rain_density(raw: f32) -> f32 {
    if raw <= 1e-4 {
        0.0
    } else if raw > 2.0 {
        (raw / 10.0).clamp(0.45, 1.0)
    } else {
        (raw * 1.15).clamp(0.45, 1.0)
    }
}

fn normalize_snow_density(raw: f32) -> f32 {
    if raw <= 1e-4 {
        0.0
    } else if raw > 2.0 {
        (raw / 10.0).clamp(0.45, 1.0)
    } else {
        (raw * 3.0).clamp(0.45, 1.0)
    }
}

fn evaluate_precipitation(
    active_weather_id: u16,
    rain: super::PrecipitationKey,
    snow: super::PrecipitationKey,
) -> (f32, [f32; 3], f32, [f32; 3], f32, f32) {
    const DEFAULT_RAIN: [f32; 3] = [0.78, 0.85, 0.94];
    const DEFAULT_SNOW: [f32; 3] = [0.95, 0.97, 1.0];

    let rain_density = if rain.density > 1e-4 {
        normalize_rain_density(rain.density)
    } else {
        match active_weather_id {
            7 => 0.65,
            8 | 10 => 1.0,
            _ => 0.0,
        }
    };
    let snow_density = if snow.density > 1e-4 {
        normalize_snow_density(snow.density)
    } else {
        match active_weather_id {
            15 => 0.65,
            16 => 1.0,
            _ => 0.0,
        }
    };
    (
        rain_density,
        DEFAULT_RAIN,
        snow_density,
        DEFAULT_SNOW,
        snow.oscillation_spread,
        snow.oscillation_frequency,
    )
}
