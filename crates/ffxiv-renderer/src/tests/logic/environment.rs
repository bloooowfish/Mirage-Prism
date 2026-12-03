#[test]
fn water_param_cb_size_and_layout() {
    let bytes = crate::renderer::pack_water_parameter(1280.0, 720.0, 2.5);
    assert_eq!(bytes.len(), 304);
    let floats: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    assert_eq!(floats.len(), 19);
    assert!((floats[0][0] - 2.5).abs() < 1e-6);
    assert!((floats[3][0] - 1280.0).abs() < 1e-6);
    assert!((floats[3][1] - 720.0).abs() < 1e-6);
    assert!((floats[3][2] - (1.0 / 1280.0)).abs() < 1e-6);
    assert!((floats[3][3] - (1.0 / 720.0)).abs() < 1e-6);
    assert_eq!(floats[18], [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn r18_multi_envspace_64_obb_sort_and_pack() {
    use glam::{Mat4, Vec3};

    use crate::assets::env::{GlobalLightingKey, ZoneEnvSpace, ZoneEnvironment, ZoneWeatherPreset};
    use crate::renderer::pack_ambient_param_array_multi;

    let sub_env = ZoneEnvironment {
        active: ZoneWeatherPreset {
            lighting_keys: vec![GlobalLightingKey {
                time_sec: 43200.0,
                sunlight_rgb: [0.8, 0.6, 0.4],
                sunlight_intensity: 2.0,
                moonlight_rgb: [0.1, 0.1, 0.2],
                moonlight_intensity: 0.2,
                ambient_scale: 2.4,
                ambient_saturation: 0.8,
                ambient_attenuation: 0.0,
                extra_ambient_rgb: [0.0; 3],
                extra_ambient_intensity: 0.0,
                extra_ambient_weight: 0.5,
                extra_param: 1.0,
                param0: 50.0,
                param1: 0.01,
                hue_shift: 0.5,
            }],
            ..ZoneWeatherPreset::default()
        },
        ..ZoneEnvironment::default()
    };

    let mut env_spaces = Vec::with_capacity(70);
    for i in 0..70u32 {
        env_spaces.push(ZoneEnvSpace {
            envb_path: format!("room_{i}.envb"),
            index: i as i32,
            env_location_instance_id: (i + 1) as i32,
            priority: ((i * 7) % 50) as u8,
            effective_range: 1.5,
            center: Vec3::new(i as f32 * 0.2, 0.0, 0.0),
            rotation: [0.0, (i as f32) * 0.05, 0.0],
            half_extents: Vec3::new(4.0 + (i % 5) as f32, 3.0, 4.0),
            shape: ((i % 3) + 1) as i32,
            ambient_sh_r: [0.0, 0.0, 0.0, 0.2 + i as f32 * 0.01],
            ambient_sh_g: [0.0, 0.0, 0.0, 0.2],
            ambient_sh_b: [0.0, 0.0, 0.0, 0.2],
            has_baked_amb: true,
            env_map_slice: i % 4,
            envb_override: if i == 69 {
                Some(Box::new(sub_env.clone()))
            } else {
                None
            },
            ..ZoneEnvSpace::default()
        });
    }
    let zone = ZoneEnvironment {
        env_spaces,
        ..ZoneEnvironment::default()
    };
    let eval = zone.evaluate(12.0);
    let buf = pack_ambient_param_array_multi(
        &zone,
        &eval,
        Mat4::IDENTITY,
        1.0,
        &crate::renderer::gpu_cache::EnvSlicePlan::from_loaded([true; 4]),
        2,
        12.0,
    );

    let param_num = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    assert_eq!(param_num, 64, "expected 63 finite OBBs + 1 fallback = 64");

    let mut prev_prio = f32::INFINITY;
    for slot in 0..63usize {
        let base_row = 4 + slot * 12;
        let off = (base_row + 10) * 16;
        let prio = f32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap());
        let env_type = u32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap());
        assert!(
            (1..=3).contains(&env_type),
            "finite OBB slot {slot} invalid shape {env_type}"
        );
        assert!(
            prio <= prev_prio + 1e-6,
            "slot {slot} priority {prio} not descending after {prev_prio}"
        );
        prev_prio = prio;
    }

    let fb_off = (4 + 63 * 12 + 10) * 16;
    let fb_type = u32::from_le_bytes(buf[fb_off + 12..fb_off + 16].try_into().unwrap());
    assert_eq!(
        fb_type, 0,
        "final slot paramNum-1 must be global envSpaceType=0"
    );

    let eval_in = zone.evaluate_at(12.0, Vec3::new(69.0 * 0.2, 0.0, 0.0));
    assert!(
        eval_in.ambient_scale > eval.ambient_scale + 0.5,
        "expected camera-in-OBB .envb blend to raise ambient_scale: base={} in={}",
        eval.ambient_scale,
        eval_in.ambient_scale
    );
}

#[test]
fn water_ambient_single_cb_160b_layout() {
    use crate::assets::env::{GlobalLightingKey, ZoneEnvironment, ZoneWeatherPreset};
    use crate::renderer::{pack_ambient_param_array, pack_ambient_param_single};
    use glam::Mat4;

    let key = GlobalLightingKey {
        time_sec: 43200.0,
        sunlight_rgb: [0.8, 0.6, 0.4],
        sunlight_intensity: 2.0,
        moonlight_rgb: [0.1, 0.1, 0.2],
        moonlight_intensity: 0.2,
        ambient_scale: 1.5,
        ambient_saturation: 0.8,
        ambient_attenuation: 0.0,
        extra_ambient_rgb: [0.6, 0.5, 0.4],
        extra_ambient_intensity: 1.2,
        extra_ambient_weight: 0.5,
        extra_param: 1.0,
        param0: 50.0,
        param1: 0.01,
        hue_shift: 0.5,
    };
    let indoor_zone = ZoneEnvironment {
        is_indoor_housing: true,
        active: ZoneWeatherPreset {
            sky_vis_sh_l0: 0.75,
            lighting_keys: vec![key],
            ..ZoneWeatherPreset::default()
        },
        ..ZoneEnvironment::default()
    };
    let outdoor_zone = ZoneEnvironment {
        is_indoor_housing: false,
        active: ZoneWeatherPreset {
            sky_vis_sh_l0: 0.75,
            lighting_keys: vec![key],
            ..ZoneWeatherPreset::default()
        },
        ..ZoneEnvironment::default()
    };
    let indoor_eval = indoor_zone.evaluate(12.0);
    let outdoor_eval = outdoor_zone.evaluate(12.0);

    let indoor_bytes =
        pack_ambient_param_single(&indoor_zone, &indoor_eval, Mat4::IDENTITY, 1.0, true, 2);
    let outdoor_bytes =
        pack_ambient_param_single(&outdoor_zone, &outdoor_eval, Mat4::IDENTITY, 1.0, true, 2);
    assert_eq!(indoor_bytes.len(), 160);
    assert_eq!(outdoor_bytes.len(), 160);

    let read_f32 = |buf: &[u8], row: usize, col: usize| -> f32 {
        let off = row * 16 + col * 4;
        f32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
    };

    // No 64B header: row 3.w holds shRecipScale > 0 and row 5.z holds bakeLightRate.
    assert!(read_f32(&indoor_bytes, 3, 3) > 0.0);
    assert!(read_f32(&outdoor_bytes, 3, 3) > 0.0);
    assert_eq!(read_f32(&indoor_bytes, 5, 2), 0.0);
    assert_eq!(read_f32(&outdoor_bytes, 5, 2), 1.0);
    assert_eq!(read_f32(&indoor_bytes, 5, 3), 2.0);
    assert_eq!(read_f32(&outdoor_bytes, 5, 3), 2.0);

    // skySh lives at rows 6..9 and skyShRecipScale at row 9.x, matching ambient array header rows 1..4 & 0.y.
    let arr = pack_ambient_param_array(&outdoor_zone, &outdoor_eval, Mat4::IDENTITY, 1.0, true);
    assert_eq!(&outdoor_bytes[96..144], &arr[16..64]);
    let arr_sky_recip = f32::from_le_bytes(arr[4..8].try_into().unwrap());
    assert!(arr_sky_recip > 0.0);
    assert_eq!(read_f32(&outdoor_bytes, 9, 0), arr_sky_recip);
    let expected_inv_amb = 1.0 / outdoor_eval.ambient_scale.max(0.01);
    assert!((read_f32(&outdoor_bytes, 9, 3) - expected_inv_amb).abs() < 1e-5);
}

#[test]
fn weather_catalog_labels_and_support() {
    use std::collections::BTreeMap;

    use crate::assets::env::{WeatherCatalog, ZoneEnvironment, ZoneWeatherPreset};

    let zone = ZoneEnvironment {
        weather_presets: vec![
            ZoneWeatherPreset {
                slot: 0,
                weather_id: 1,
                ..ZoneWeatherPreset::default()
            },
            ZoneWeatherPreset {
                slot: 1,
                weather_id: 2,
                ..ZoneWeatherPreset::default()
            },
            ZoneWeatherPreset {
                slot: 4,
                weather_id: 7,
                ..ZoneWeatherPreset::default()
            },
        ],
        ..ZoneEnvironment::default()
    };
    let mut names = BTreeMap::new();
    names.insert(1, "Clear Skies".to_string());
    names.insert(2, "Fair Skies".to_string());
    names.insert(7, "Rain".to_string());
    names.insert(15, "Snow".to_string());

    let catalog = WeatherCatalog::from_env_and_names(&zone, &names);
    assert_eq!(catalog.zone_weathers.len(), 3);
    assert_eq!(catalog.label(0), "0: Default");
    assert_eq!(catalog.label(2), "2: Fair Skies");
    assert_eq!(catalog.label(15), "15: Snow");
    assert_eq!(catalog.label(99), "99: Weather #99");
    assert_eq!(catalog.name_or_fallback(7), "Rain");
    assert_eq!(catalog.name_or_fallback(99), "Weather #99");
    assert!(catalog.supports(1));
    assert!(catalog.supports(7));
    assert!(!catalog.supports(15));
}

#[test]
fn zone_weather_candidates_preserve_lvb_slot_order_and_deduplicate() {
    use crate::assets::env::collect_zone_weather_candidates;

    let mut lvb = [0u16; 32];
    lvb[1] = 2;
    lvb[2] = 7;
    lvb[4] = 2; // duplicate LVB slot should be ignored
    lvb[5] = 15;
    let envb_owners = [2u32, 7, 15, 49, 0];

    let candidates = collect_zone_weather_candidates(&lvb, &envb_owners);
    assert_eq!(candidates, vec![(1, 2), (2, 7), (5, 15), (0, 49)]);
}

fn make_test_lighting_key(sun_int: f32, amb_scale: f32) -> crate::assets::env::GlobalLightingKey {
    crate::assets::env::GlobalLightingKey {
        time_sec: 43_200.0,
        sunlight_rgb: [1.0, 0.95, 0.9],
        sunlight_intensity: sun_int,
        moonlight_rgb: [0.1, 0.1, 0.2],
        moonlight_intensity: 0.2,
        ambient_scale: amb_scale,
        ambient_saturation: 0.8,
        ambient_attenuation: 0.0,
        extra_ambient_rgb: [0.0; 3],
        extra_ambient_intensity: 0.0,
        extra_ambient_weight: 0.5,
        extra_param: 1.0,
        param0: 50.0,
        param1: 0.01,
        hue_shift: 0.5,
    }
}

fn make_weather_test_presets() -> (
    crate::assets::env::ZoneWeatherPreset,
    crate::assets::env::ZoneWeatherPreset,
    crate::assets::env::ZoneEnvironment,
) {
    use crate::assets::env::{
        AmbKeyframe, FogKey, PrecipitationKey, WindKey, ZoneEnvironment, ZoneWeatherPreset,
    };

    let clear_preset = ZoneWeatherPreset {
        slot: 0,
        weather_id: 1,
        has_amb: true,
        sky_vis_sh_l0: 0.9,
        amb_keyframes: vec![AmbKeyframe {
            time_sec: 43_200.0,
            rgb: [
                [0.0, 0.0, 0.0, 0.6],
                [0.0, 0.0, 0.0, 0.6],
                [0.0, 0.0, 0.0, 0.6],
            ],
        }],
        ambient_sh_r: [0.0, 0.0, 0.0, 0.6],
        ambient_sh_g: [0.0, 0.0, 0.0, 0.6],
        ambient_sh_b: [0.0, 0.0, 0.0, 0.6],
        lighting_keys: vec![make_test_lighting_key(2.0, 1.4)],
        rain_keys: vec![PrecipitationKey {
            time_sec: 43_200.0,
            density: 0.0,
            ..PrecipitationKey::default()
        }],
        wind_keys: vec![WindKey {
            time_sec: 43_200.0,
            azimuth_deg: 0.0,
            min_strength: 0.2,
            max_strength: 0.4,
            wavelength: 10.0,
        }],
        ..ZoneWeatherPreset::default()
    };
    let rain_preset = ZoneWeatherPreset {
        slot: 1,
        weather_id: 7,
        has_amb: true,
        sky_vis_sh_l0: 0.4,
        amb_keyframes: vec![AmbKeyframe {
            time_sec: 43_200.0,
            rgb: [
                [0.0, 0.0, 0.0, 0.25],
                [0.0, 0.0, 0.0, 0.3],
                [0.0, 0.0, 0.0, 0.35],
            ],
        }],
        ambient_sh_r: [0.0, 0.0, 0.0, 0.25],
        ambient_sh_g: [0.0, 0.0, 0.0, 0.3],
        ambient_sh_b: [0.0, 0.0, 0.0, 0.35],
        lighting_keys: vec![make_test_lighting_key(0.6, 0.9)],
        fog_keys: vec![FogKey {
            time_sec: 43_200.0,
            fog_color: [0.4, 0.45, 0.5],
            fog_intensity_0: 0.5,
            ..FogKey::default()
        }],
        rain_keys: vec![PrecipitationKey {
            time_sec: 43_200.0,
            density: 0.85,
            ..PrecipitationKey::default()
        }],
        wind_keys: vec![WindKey {
            time_sec: 43_200.0,
            azimuth_deg: 90.0,
            min_strength: 1.0,
            max_strength: 1.6,
            wavelength: 8.0,
        }],
        ..ZoneWeatherPreset::default()
    };
    let sub_env = ZoneEnvironment {
        active: ZoneWeatherPreset {
            slot: 0,
            weather_id: 1,
            lighting_keys: vec![make_test_lighting_key(2.5, 1.6)],
            ..ZoneWeatherPreset::default()
        },
        weather_presets: vec![
            ZoneWeatherPreset {
                slot: 0,
                weather_id: 1,
                lighting_keys: vec![make_test_lighting_key(2.5, 1.6)],
                ..ZoneWeatherPreset::default()
            },
            ZoneWeatherPreset {
                slot: 1,
                weather_id: 7,
                lighting_keys: vec![make_test_lighting_key(0.4, 0.7)],
                ..ZoneWeatherPreset::default()
            },
        ],
        ..ZoneEnvironment::default()
    };
    (clear_preset, rain_preset, sub_env)
}

#[test]
fn zone_environment_select_weather_switches_all_channels_and_env_spaces() {
    use glam::Vec3;

    use crate::assets::env::{AmbSlotData, ZoneEnvSpace, ZoneEnvironment};

    let (clear_preset, rain_preset, sub_env) = make_weather_test_presets();
    let mut zone = ZoneEnvironment {
        is_indoor_housing: false,
        active: clear_preset.clone(),
        weather_presets: vec![clear_preset, rain_preset],
        env_spaces: vec![ZoneEnvSpace {
            shape: 2,
            center: Vec3::ZERO,
            half_extents: Vec3::splat(10.0),
            amb_slots: vec![
                AmbSlotData {
                    ambient_sh_r: [0.0, 0.0, 0.0, 0.8],
                    ambient_sh_g: [0.0, 0.0, 0.0, 0.8],
                    ambient_sh_b: [0.0, 0.0, 0.0, 0.8],
                    amb_keyframes: Vec::new(),
                },
                AmbSlotData {
                    ambient_sh_r: [0.0, 0.0, 0.0, 0.2],
                    ambient_sh_g: [0.0, 0.0, 0.0, 0.2],
                    ambient_sh_b: [0.0, 0.0, 0.0, 0.25],
                    amb_keyframes: Vec::new(),
                },
            ],
            envb_override: Some(Box::new(sub_env)),
            ..ZoneEnvSpace::default()
        }],
        ..ZoneEnvironment::default()
    };

    assert_eq!(zone.available_weather_ids(), vec![1, 7]);
    assert!(!zone.select_weather(1), "already active should be a no-op");
    assert!(
        !zone.select_weather(99),
        "unsupported weather must return false without mutating"
    );
    assert_eq!(zone.active.weather_id, 1);

    assert!(zone.select_weather(7));
    assert_eq!(zone.active.weather_id, 7);
    assert_eq!(zone.active.slot, 1);
    assert!(!zone.select_weather(7), "repeated switch is a no-op");

    let rain_eval = zone.evaluate(12.0);
    assert!((rain_eval.key_light_intensity - 0.6).abs() < 1e-4);
    assert!((rain_eval.wetness_0 - 0.85).abs() < 1e-4);
    assert!((rain_eval.wetness_1 - 0.575).abs() < 1e-4);
    assert!(rain_eval.fog_enabled);
    assert!((zone.env_spaces[0].ambient_sh_r[3] - 0.2).abs() < 1e-4);
    let rain_sub = zone.evaluate_at(12.0, Vec3::ZERO);
    assert!(
        rain_sub.ambient_scale < 0.8,
        "expected sub-ENVB override to follow weather 7, got {}",
        rain_sub.ambient_scale
    );

    assert!(zone.select_weather(1));
    let clear_eval = zone.evaluate(12.0);
    assert!((clear_eval.key_light_intensity - 2.0).abs() < 1e-4);
    assert!(clear_eval.wetness_0 < 1e-4);
    assert!((clear_eval.wetness_1 - 1.0).abs() < 1e-4);
    assert!(!clear_eval.fog_enabled);
    assert!((zone.env_spaces[0].ambient_sh_r[3] - 0.8).abs() < 1e-4);
}

#[test]
fn world_wetness_uses_rain_density_and_forces_dry_indoors() {
    use crate::assets::env::evaluate_world_wetness;

    assert_eq!(evaluate_world_wetness(true, 0.0), (0.0, 1.0));
    assert_eq!(evaluate_world_wetness(true, 0.85), (0.0, 1.0));
    assert_eq!(evaluate_world_wetness(false, 0.0), (0.0, 1.0));
    assert_eq!(evaluate_world_wetness(false, -0.5), (0.0, 1.0));
    assert_eq!(evaluate_world_wetness(false, f32::NAN), (0.0, 1.0));
    let (w0, w1) = evaluate_world_wetness(false, 0.6);
    assert!((w0 - 0.6).abs() < 1e-6);
    assert!((w1 - 0.7).abs() < 1e-6);
    assert_eq!(evaluate_world_wetness(false, 2.5), (1.0, 0.5));
}

#[test]
fn lvb_environment_checks_relative_bounds_and_preserves_zero_values() {
    use crate::assets::env::layout::{LvbEnvironment, lvb_general};

    let mut file = [0u8; 0xc0];
    file[..4].copy_from_slice(b"LVB1");
    file[4..8].copy_from_slice(&0xc0i32.to_le_bytes());
    file[8..12].copy_from_slice(&1i32.to_le_bytes());
    file[12..16].copy_from_slice(b"SCN1");
    file[16..20].copy_from_slice(&72i32.to_le_bytes());
    file[28..32].copy_from_slice(&64i32.to_le_bytes());
    let start = 0x54;
    file[start + 0x58..start + 0x5c].copy_from_slice(b"007V");
    let parse = |bytes: &[u8]| LvbEnvironment::from_general(lvb_general(bytes)?);
    let env = parse(&file).unwrap();
    assert_eq!(
        (
            env.orbit.latitude_deg,
            env.orbit.latitude_offset_deg,
            env.orbit.power
        ),
        (0.0, 0.0, 0.0)
    );
    assert_eq!(env.ssao_mask, 0.0);
    file[start + 0x10..start + 0x14].copy_from_slice(&(-30i32).to_le_bytes());
    file[start + 0x58] = 0;
    let env = parse(&file).unwrap();
    assert_eq!(env.orbit.latitude_deg, -30.0);
    assert_eq!(env.ssao_mask, 1.0);
    assert!(parse(&file[..0x50]).is_none());
    for offset in [-12, 0, i32::MAX] {
        file[28..32].copy_from_slice(&offset.to_le_bytes());
        assert!(parse(&file).is_none());
    }
}

#[test]
fn fixed_ambient_uses_camera_back_and_sh9_water_color() {
    use crate::assets::env::{LvbEnvironment, ZoneEnvironment};
    use crate::renderer::{pack_ambient_param_array_multi, pack_ambient_param_single};
    use glam::{Mat4, Vec3};

    let global = LvbEnvironment {
        fixed_ambient: true,
        orbit: Default::default(),
        ssao_mask: 1.0,
    };
    let finite = crate::assets::env::ZoneEnvSpace {
        has_baked_amb: true,
        ambient_sh_r: [0.0, 0.0, 0.0, 0.4],
        ..Default::default()
    };
    let zone = ZoneEnvironment {
        is_indoor_housing: false,
        lvb_environment: Some(global),
        env_spaces: vec![finite],
        ..Default::default()
    };
    let map = crate::renderer::gpu_cache::EnvSlicePlan::from_loaded([true; 1]);
    for hour in [0.0, 7.0, 12.0, 17.5] {
        let mut eval = zone.evaluate(hour);
        eval.extra_ambient_rgb = [1.0; 3];
        eval.extra_ambient_weight = 0.5;
        for (back, expected) in [(Vec3::Z, 1.52865), (Vec3::ONE.normalize(), 1.33334)] {
            let view = Mat4::from_quat(glam::Quat::from_rotation_arc(back, Vec3::Z));
            for intensity in [0.0, 1.0] {
                eval.extra_ambient_intensity = intensity;
                let single = pack_ambient_param_single(&zone, &eval, view, 1.0, true, 0);
                let multi = pack_ambient_param_array_multi(&zone, &eval, view, 1.0, &map, 0, hour);
                assert_eq!(&single[..96], &multi[64..160]);
                assert_eq!(&single[..96], &multi[256..352]);
                let cb: &[[f32; 4]] = bytemuck::cast_slice(&single);
                assert!(cb[0][0].abs() + cb[0][1].abs() < 1e-5);
                assert!((cb[0][2] * cb[3][3] - intensity).abs() < 1e-4);
                assert!((cb[3][0] - expected * intensity).abs() < 1e-4);
            }
        }
    }
}

#[test]
fn ambient_masks_are_packed_per_volume_and_global_fallback() {
    use crate::assets::env::{LvbEnvironment, ZoneEnvSpace, ZoneEnvironment};
    use crate::renderer::{gpu_cache::EnvSlicePlan, pack_ambient_param_array_multi};
    let zone = ZoneEnvironment {
        lvb_environment: Some(LvbEnvironment {
            fixed_ambient: false,
            orbit: Default::default(),
            ssao_mask: 0.4,
        }),
        env_spaces: vec![
            ZoneEnvSpace {
                priority: 1,
                ssao_mask: 0.7,
                ..Default::default()
            },
            ZoneEnvSpace {
                priority: 2,
                ssao_mask: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let map = EnvSlicePlan::from_loaded([true]);
    let bytes = pack_ambient_param_array_multi(
        &zone,
        &zone.evaluate(12.0),
        glam::Mat4::IDENTITY,
        1.0,
        &map,
        0,
        12.0,
    );
    let rows: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    assert_eq!([rows[15][1], rows[27][1], rows[39][1]], [0.0, 0.7, 0.4]);
}

#[test]
fn retail_gtao_quality_constants() {
    use crate::renderer::{
        GtaoQuality,
        camera::Camera,
        gtao::{gtao_frame_constants, gtao_half_extent},
    };
    assert_eq!(gtao_half_extent(2560, 1440), (1280, 720));
    assert_eq!(gtao_half_extent(191, 111), (95, 55));
    assert_eq!(gtao_half_extent(1, 0), (1, 1));

    let (hw, hh) = gtao_half_extent(2560, 1440);
    let cam = Camera::default();
    for (quality, multiplier) in [(GtaoQuality::Medium, 1.5), (GtaoQuality::High, 3.0)] {
        let cb = gtao_frame_constants(hw, hh, &cam, 0, true, quality);
        assert_eq!(cb[0], [1.0, multiplier, 0.43, 5.0]);
        assert_eq!(cb[1][2..], [3.04, 1.5]);
        assert_eq!(cb[2], [1280.0, 720.0, 1.0 / 1280.0, 1.0 / 720.0]);
        assert_eq!(cb[4][1], 2.48);
        assert!((cb[4][2] - cb[3][0] / 1280.0).abs() < 1e-6);
        assert!((cb[4][3] - cb[3][1] / 720.0).abs() < 1e-6);
    }
}

#[test]
fn absent_lvb_preserves_baked_ambient_when_extra_light_is_unavailable() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::pack_ambient_param_single;
    let zone = ZoneEnvironment::default();
    let eval = zone.evaluate(12.0);
    let bytes = pack_ambient_param_single(&zone, &eval, glam::Mat4::IDENTITY, 1.0, false, 0);
    let rows: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    assert!(rows[0][3] > 0.0);
}

#[test]
fn short_envspace_cannot_use_a_sibling_version_marker() {
    use crate::assets::env::layout::finite_ssao_masks;

    let mut data = [0u8; 236];
    let size = data.len() as i32;
    data[..4].copy_from_slice(b"LGB1");
    data[12..16].copy_from_slice(b"LGP1");
    for (offset, value) in [
        (4, size),
        (8, 1),
        (16, 24),
        (28, 16),
        (32, 1),
        (36, 4),
        (40, 15),
        (48, 16),
        (52, 2),
        (56, 8),
        (60, 120),
        (64, 13),
        (68, 5),
        (176, 0x3f00_0000),
    ] {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    data[180..184].copy_from_slice(b"007V");
    assert_eq!(finite_ssao_masks(&data).get(&(15, 5)), Some(&1.0));
}
