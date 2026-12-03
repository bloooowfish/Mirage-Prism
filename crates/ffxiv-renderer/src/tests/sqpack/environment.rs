use crate::assets::GameAssets;
use crate::tests::core_fixtures::game_dir;

#[test]
fn zone_env_h1i3_loads_cubemap_amb_envb() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets
        .territory_bg
        .get(&1251)
        .expect("Territory 1251 should exist")
        .clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).expect("parse bg.lgb");
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);
    println!("[test] loaded env: {:?}", env);

    assert_eq!(
        env.envb_path.as_deref(),
        Some("bgcommon/env/global/ffxiv_genv/genv_hou_xx/genv_h1i0.envb")
    );
    let amb_path = env
        .amb_path
        .as_deref()
        .expect("h1i3 should resolve amb_path");
    let env_map_path = env
        .env_map_path
        .as_deref()
        .expect("h1i3 should resolve env_map_path");
    assert!(amb_path.contains("evl10854176.amb"), "amb_path={amb_path}");
    assert!(
        env_map_path.contains("evl10854176.tex"),
        "env_map_path={env_map_path}"
    );
    assert!(
        (env.active.ambient_sh_r[3] - 0.3636).abs() < 0.02,
        "unexpected R.L0={}",
        env.active.ambient_sh_r[3]
    );

    let tex_bytes = assets.read_bytes(env_map_path).unwrap();
    let tex = physis::tex::Texture::from_existing(Platform::Win32, &tex_bytes)
        .expect("cubemap tex parse");
    assert_eq!(tex.width, 256);
    assert_eq!(tex.height, 256);
    assert_eq!(tex.mip_levels, 9);
    assert_eq!(tex.layers(), 6);

    let atten_bytes = assets
        .read_bytes("common/graphics/texture/-attenuation.tex")
        .unwrap();
    let atten = physis::tex::Texture::from_existing(Platform::Win32, &atten_bytes)
        .expect("attenuation tex parse");
    assert_eq!(atten.width, 256);
    assert_eq!(atten.height, 1);
}

#[test]
fn envb_r5_extra_ambient_daylight_curve() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/env/global/ffxiv_genv/genv_hou_xx/genv_h1i0.envb")
        .unwrap();
    use physis::ReadableFile;
    let envb = physis::envb::Envb::from_existing(physis::Platform::Win32, &bytes).unwrap();
    let mut env = crate::assets::env::ZoneEnvironment::default();
    crate::assets::env::apply_envb(&envb, &mut env);

    let noon = env.evaluate(12.0);
    let midnight = env.evaluate(0.0);
    assert_eq!(noon.glare_inputs, [0.05, 0.30, 0.17, 0.0, 0.0]);
    assert_eq!(noon.glare_inputs, midnight.glare_inputs);
    assert!(
        noon.daylight_factor > 0.8,
        "expected noon daylight_factor > 0.8, got {}",
        noon.daylight_factor
    );
    assert!(
        midnight.daylight_factor < 0.1,
        "expected midnight daylight_factor < 0.1, got {}",
        midnight.daylight_factor
    );
}

#[test]
fn quick_no_assets_r9_ambient_sh_norm_and_light_level() {
    use crate::renderer::{env_light_level_scale, sky_visibility_scale};

    assert!((env_light_level_scale(5) - 0.1).abs() < 1e-6);
    assert!((env_light_level_scale(0) - 1.0).abs() < 1e-6);
    assert!((sky_visibility_scale(5) - 0.01).abs() < 1e-6);
    assert!((sky_visibility_scale(0) - 1.0).abs() < 1e-6);
}

#[test]
fn r9_ambient_sh_norm_and_light_level() {
    use crate::renderer::{env_light_level_scale, light_level_scale, pack_ambient_param_array};
    use glam::{Mat4, Vec3};
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};
    let dir = game_dir();
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);
    let general = env.lvb_environment.expect("h1i3 ScnGeneral");
    assert!(general.fixed_ambient);
    assert_eq!(general.orbit.latitude_deg, 50.0);
    let (expected_noon, _) =
        crate::assets::env::compute_retail_sun_moon_dir(43_200.0, 50.0, 1.0, 0.0, 10.0, 2.0);
    assert!(env.evaluate(12.0).sun_dir.distance(expected_noon) < 1e-5);

    assert_eq!(general.orbit.power, 1.0);
    assert_eq!(general.orbit.latitude_offset_deg, 0.0);
    assert_eq!(general.ssao_mask, 0.4);
    assert!(
        env.active.ambient_sh_r[1] < 0.0,
        "evl10854176.amb R.l1_y should preserve retail negative value without flip"
    );

    let night = env.evaluate(0.0);
    let noon = env.evaluate(12.0);
    assert!(
        (night.extra_ambient_intensity - 0.48).abs() < 1e-3,
        "night extra_ambient_intensity={}",
        night.extra_ambient_intensity
    );
    assert!(
        (night.extra_ambient_rgb[0] - 1.0).abs() < 1e-3,
        "night extra_ambient_rgb={:?}",
        night.extra_ambient_rgb
    );
    assert!(
        night.dir_light_color_sq[0] < 0.01,
        "night dir_light_color_sq={:?}",
        night.dir_light_color_sq
    );
    assert!(
        (noon.extra_ambient_intensity - 0.48).abs() < 1e-3,
        "noon extra_ambient_intensity={}",
        noon.extra_ambient_intensity
    );
    assert!(
        (noon.key_light_intensity - 1.4).abs() < 0.05,
        "noon key_light_intensity={}",
        noon.key_light_intensity
    );
    let amb_bytes =
        pack_ambient_param_array(&env, &night, Mat4::IDENTITY, light_level_scale(5), true);
    let prefix: &[[f32; 4]] = bytemuck::cast_slice(&amb_bytes[..256]);
    assert!((prefix[8][0] - 0.002).abs() < 1e-6);
    assert!((prefix[8][1] - 1.10).abs() < 1e-5);
    assert!((prefix[8][2] - 0.01).abs() < 1e-6);
    assert!(
        prefix[9][2].abs() < 1e-6,
        "indoor housing bakeLightRate (cb2[base+5].z) must be 0.0, got {}",
        prefix[9][2]
    );

    let norm_r = prefix[4][3].abs() + Vec3::new(prefix[4][0], prefix[4][1], prefix[4][2]).length();
    assert!(norm_r <= 1.0001, "normalized R SH L1+L0={norm_r}");
    assert!(prefix[7][3] >= 1.0);

    // Retail indoor housing uses EnvSimulator fixed ambient (`extra_ambient_rgb * extra_int^2 * env_level`)
    // directly with NO ambient_scale^2 multiplier.
    assert!(env.is_indoor_housing);
    let l0_for = |ll: u8| -> f32 {
        let bytes =
            pack_ambient_param_array(&env, &night, Mat4::IDENTITY, light_level_scale(ll), true);
        let p: &[[f32; 4]] = bytemuck::cast_slice(&bytes[..256]);
        p[4][3] * p[7][3]
    };
    let expected_lv2_r = night.extra_ambient_rgb[0]
        * night.extra_ambient_intensity.powi(2)
        * env_light_level_scale(2);
    assert!(
        (l0_for(2) - expected_lv2_r).abs() < 1e-4,
        "lv2 indoor R L0 mismatch: {} vs {expected_lv2_r}",
        l0_for(2)
    );
    assert!(
        (l0_for(2) - 0.147_456).abs() < 1e-3,
        "lv2 indoor R L0 expected ~0.147456, got {}",
        l0_for(2)
    );
    assert!(
        l0_for(0) > l0_for(1)
            && l0_for(1) > l0_for(2)
            && l0_for(2) > l0_for(4)
            && l0_for(4) > l0_for(5)
    );
}

#[test]
fn r9_tonemap_lut_1024_and_envb_params() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);
    let noon = env.evaluate(12.0);

    assert!((noon.tonemap_blend - 0.10).abs() < 1e-4);
    assert!((noon.tonemap_curve_blend - 0.95).abs() < 1e-4);
    assert!((noon.tonemap_key_lum - 0.30).abs() < 1e-4);
    assert!((noon.tonemap_min_exp - 1.0).abs() < 1e-4);
    assert!((noon.tonemap_max_exp - 3.0).abs() < 1e-4);
    assert!((noon.tonemap_adapt_rate - 2.0).abs() < 1e-4);
    assert_eq!(noon.fake_specular_count, 3);
    assert!((noon.fake_specular_colors[0][0] - ((229.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
    assert!((noon.fake_specular_colors[0][1] - ((242.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
    assert!((noon.fake_specular_colors[0][2] - ((255.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
    assert_eq!(
        (noon.wetness_0, noon.wetness_1),
        (0.0, 1.0),
        "indoor housing must ignore ENVB idx=8 glare values and stay dry"
    );
}

#[test]
fn quick_no_assets_r10_env_orbit_and_lvb_weather_u16() {
    use crate::assets::env::{compute_retail_sun_moon_dir, extract_lvb_weather_ids_u16};

    let (noon_dir, is_day_noon) =
        compute_retail_sun_moon_dir(12.0 * 3600.0, 35.683, 1.0, 0.0, 10.0, 2.0);
    assert!(is_day_noon);
    assert!((noon_dir.length() - 1.0).abs() < 1e-5);
    assert!(
        noon_dir.y > 0.5,
        "sun direction points up at noon: {noon_dir:?}"
    );

    let (midnight_dir, is_day_mid) = compute_retail_sun_moon_dir(0.0, 35.683, 1.0, 0.0, 10.0, 2.0);
    assert!(!is_day_mid);
    assert!((midnight_dir.length() - 1.0).abs() < 1e-5);

    // Synthetic LVB1/SCN1 header with weather_ids_offset at gen_pos+64
    let mut lvb = vec![0u8; 0x100];
    lvb[0..4].copy_from_slice(b"LVB1");
    lvb[12..16].copy_from_slice(b"SCN1");
    lvb[4..8].copy_from_slice(&0x100i32.to_le_bytes());
    lvb[8..12].copy_from_slice(&1i32.to_le_bytes());
    lvb[16..20].copy_from_slice(&72i32.to_le_bytes());
    let gen_pos = 0x54usize;
    let w_pos = 0xB0usize;
    lvb[12 + 16..12 + 20].copy_from_slice(&((gen_pos as i32) - (12 + 8)).to_le_bytes());
    lvb[gen_pos + 64..gen_pos + 68].copy_from_slice(&((w_pos - gen_pos) as i32).to_le_bytes());
    lvb[w_pos..w_pos + 2].copy_from_slice(&0u16.to_le_bytes());
    lvb[w_pos + 2..w_pos + 4].copy_from_slice(&2u16.to_le_bytes());
    lvb[w_pos + 4..w_pos + 6].copy_from_slice(&7u16.to_le_bytes());

    let ids = extract_lvb_weather_ids_u16(&lvb);
    assert_eq!(&ids[..3], &[0, 2, 7]);
}

#[test]
fn r10_env_orbit_and_lvb_weather_u16() {
    use crate::assets::env::extract_lvb_weather_ids_u16;
    let mut assets = crate::assets::GameAssets::open(game_dir()).expect("open SqPack");
    let h1i3 = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/h1i3.lvb")
        .expect("housing LVB");
    let real_ids = extract_lvb_weather_ids_u16(&h1i3);
    assert_eq!(
        real_ids[1], 2,
        "h1i3 housing indoor weather slot 1 is Fair Skies (2)"
    );
}

#[test]
fn weather_excel_sheet_loads_standard_names() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let assets = GameAssets::open(dir).unwrap();
    assert_eq!(
        assets.weather_names.get(&1).map(String::as_str),
        Some("Clear Skies")
    );
    assert_eq!(
        assets.weather_names.get(&2).map(String::as_str),
        Some("Fair Skies")
    );
    assert_eq!(
        assets.weather_names.get(&3).map(String::as_str),
        Some("Clouds")
    );
    assert_eq!(
        assets.weather_names.get(&4).map(String::as_str),
        Some("Fog")
    );
    assert_eq!(
        assets.weather_names.get(&7).map(String::as_str),
        Some("Rain")
    );
    assert_eq!(
        assets.weather_names.get(&15).map(String::as_str),
        Some("Snow")
    );
}

#[test]
fn zone_env_s1h1_runtime_weather_switching() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets
        .territory_bg
        .get(&339)
        .expect("Mist outdoor ward territory 339 should exist")
        .clone();
    let lgb_path = format!(
        "bg/{}/bg.lgb",
        bg_name.rsplit_once('/').map(|(d, _)| d).unwrap_or(&bg_name)
    );
    let lgb_bytes = assets.read_bytes(&lgb_path).unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).expect("parse s1h1 bg.lgb");
    let mut env =
        crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);

    let avail = env.available_weather_ids();
    assert_eq!(avail, vec![1, 2, 3, 4, 7, 15]);
    assert_eq!(env.active.weather_id, 2);

    let fair_noon = env.evaluate(12.0);
    assert_eq!(fair_noon.wetness_0, 0.0);
    assert_eq!(fair_noon.wetness_1, 1.0);
    assert!(env.select_weather(7), "switching Fair -> Rain must succeed");
    assert_eq!(env.active.weather_id, 7);
    let rain_noon = env.evaluate(12.0);
    assert!(
        (rain_noon.key_light_intensity - fair_noon.key_light_intensity).abs() > 0.05
            || (rain_noon.wetness_0 - fair_noon.wetness_0).abs() > 0.05
            || (rain_noon.fog.fog_density - fair_noon.fog.fog_density).abs() > 1e-4,
        "expected Rain weather to differ from Fair Skies: fair={:?} rain={:?}",
        (fair_noon.key_light_intensity, fair_noon.wetness_0),
        (rain_noon.key_light_intensity, rain_noon.wetness_0),
    );

    assert!(
        env.select_weather(15),
        "switching Rain -> Snow must succeed"
    );
    assert_eq!(env.active.weather_id, 15);
    assert!(env.select_weather(2), "switching Snow -> Fair must succeed");
    let restored = env.evaluate(12.0);
    assert!((restored.key_light_intensity - fair_noon.key_light_intensity).abs() < 1e-5);
    assert!((restored.wetness_0 - fair_noon.wetness_0).abs() < 1e-5);
}

#[test]
fn zone_env_h1i3_single_weather_graceful_fallback() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    let mut env =
        crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);

    assert_eq!(env.available_weather_ids(), vec![2]);
    assert_eq!(env.active.weather_id, 2);
    assert!(!env.select_weather(7));
    assert_eq!(env.active.weather_id, 2);
}

#[test]
fn retail_envspace_masks_independent_of_global_mask() {
    use crate::assets::env::layout::finite_ssao_masks;
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let bg = "bg/ex5/07_mid_m6/dun/m6d1/level/bg.lgb";
    let masks = finite_ssao_masks(&assets.read_bytes(bg).unwrap());
    for (id, expected) in [(11_955_067, 0.7), (11_939_965, 0.5), (12_036_497, 1.0)] {
        assert!(
            masks
                .iter()
                .any(|(&(_, found), &mask)| found == id && mask == expected)
        );
    }
}

#[test]
fn outdoor_wards_load_skylight_amb_sh_while_indoors_stays_zero() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open SqPack");

    for territory_id in [339u16, 340, 641, 979] {
        let bg_name = assets
            .territory_bg
            .get(&territory_id)
            .expect("ward territory bg")
            .clone();
        let lgb_path = format!(
            "bg/{}/bg.lgb",
            bg_name.rsplit_once('/').map(|(d, _)| d).unwrap_or(&bg_name)
        );
        let lgb_bytes = assets.read_bytes(&lgb_path).expect("ward bg.lgb");
        let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).expect("parse ward bg.lgb");
        let env =
            crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb, &lgb_bytes);
        assert!(!env.is_indoor_housing);
        assert!(
            env.active.sky_set_id > 0,
            "expected non-zero sky_set_id for ward {territory_id}"
        );
        let noon = env.evaluate(12.0);
        let midnight = env.evaluate(0.0);
        assert!(
            noon.sky_sh_b[3] > 0.3,
            "expected vivid blue zenith sky_sh_b[3] > 0.3 at noon for {territory_id}, got {}",
            noon.sky_sh_b[3]
        );
        assert!(
            midnight.sky_sh_b[3] < 0.1,
            "expected near-zero sky_sh_b[3] at midnight for {territory_id}, got {}",
            midnight.sky_sh_b[3]
        );
    }

    let bg_ind = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_ind_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb_ind = Lgb::from_existing(Platform::Win32, &lgb_ind_bytes).unwrap();
    let ind_env =
        crate::assets::env::load_zone_environment(&mut assets, &bg_ind, &lgb_ind, &lgb_ind_bytes);
    assert!(ind_env.is_indoor_housing);
    assert_eq!(ind_env.evaluate(12.0).sky_sh_b, [0.0; 4]);
}
