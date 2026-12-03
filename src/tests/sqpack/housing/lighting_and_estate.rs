use super::helpers::{build_estate_34000003, open_retail_assets, open_retail_assets_and_db};
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::db::load_estate;
use crate::tests::fixtures::db_path;
use std::collections::HashSet;

#[test]
fn retail_0945_main_mesh_uses_unculled_local_shadow() {
    use crate::assets::mdl::MeshCategory;
    use crate::renderer::omni_shadow::local_shadow_two_sided;

    let mut assets = open_retail_assets();
    let raw = RawMdl::parse(
        &assets
            .read_bytes("bgcommon/hou/indoor/general/0945/bgparts/fun_b0_m0945.mdl")
            .unwrap(),
    )
    .unwrap();
    let material = MtrlFile::parse(
        &assets
            .read_bytes("bgcommon/hou/indoor/general/0945/material/fun_b0_m0945_1a.mtrl")
            .unwrap(),
    )
    .unwrap();
    let mesh = raw.meshes.iter().find(|m| m.mesh_index == 0).unwrap();
    assert_eq!(
        (mesh.category, mesh.vertex_count, mesh.index_count),
        (MeshCategory::Main, 114, 384)
    );
    assert_eq!(material.shpk_name, "bgcolorchange.shpk");
    assert_eq!(
        (material.material_flags, material.data_flags),
        (0x0d, 0x20413)
    );
    assert!(local_shadow_two_sided(
        mesh.category,
        false,
        (material.data_flags >> 2) & 3
    ));
}

#[test]
fn retail_partition_1495_wallpaper_0057_uses_two_sided_local_shadow() {
    use crate::assets::mdl::MeshCategory;
    use crate::renderer::omni_shadow::local_shadow_two_sided;

    let mut assets = open_retail_assets();
    let mdl = RawMdl::parse(
        &assets
            .read_bytes("bgcommon/hou/indoor/general/1495/bgparts/fun_b0_m1495.mdl")
            .unwrap(),
    )
    .unwrap();
    let material = MtrlFile::parse(
        &assets
            .read_bytes("bgcommon/hou/dyna/mat/wl/0057/material/rom_wl_20057a.mtrl")
            .unwrap(),
    )
    .unwrap();
    let mesh = mdl.meshes.iter().find(|m| m.mesh_index == 2).unwrap();
    assert_eq!(mesh.category, MeshCategory::MaterialChange);
    assert_eq!(mesh.material_index, u16::from(mdl.bg_change_material_index));
    assert_eq!(material.material_flags, 0x0d);
    assert_eq!(material.data_flags, 0x20813);
    assert!(local_shadow_two_sided(
        mesh.category,
        false,
        (material.data_flags >> 2) & 3
    ));
}

#[test]
fn estate_34000003_scene_resolution() {
    let (mut assets, db) = open_retail_assets_and_db();
    let estate = load_estate(db, 34_000_003).expect("load_estate");
    let (mut rot_min, mut rot_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for f in &estate.furniture {
        rot_min = rot_min.min(f.rotation);
        rot_max = rot_max.max(f.rotation);
    }

    let scene = build_estate_34000003(&mut assets);

    assert_eq!(scene.territory_id, 1251);
    assert!(
        scene.draw_items.len() > 600,
        "draw_items len = {}",
        scene.draw_items.len()
    );
    assert!(!scene.point_lights.is_empty(), "expected point lights");

    let unique_mdls = scene.unique_mdl_paths();
    let mut unique_mtrls = HashSet::new();
    let mut custom_override_count = 0usize;
    let mut shpk_counts: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for item in &scene.draw_items {
        if !item.material_overrides.is_empty() && item.is_furniture {
            custom_override_count += item.material_overrides.len();
        }
        let _meta = scene
            .mdl_meta(&item.mdl_path)
            .unwrap_or_else(|| panic!("missing mdl_meta for {}", item.mdl_path));
        let mdl_bytes = assets.read_bytes(&item.mdl_path).expect("read mdl");
        let mdl = RawMdl::parse(&mdl_bytes).expect("parse mdl");
        for mesh in &mdl.meshes {
            let mtrl_path = scene
                .resolved_material_path(item, mesh.material_index as usize)
                .unwrap_or_else(|| {
                    panic!(
                        "missing resolved material slot {} on {}",
                        mesh.material_index, item.mdl_path
                    )
                });
            assert!(
                !mtrl_path.is_empty(),
                "empty mtrl path on {} slot {}",
                item.mdl_path,
                mesh.material_index
            );
            if unique_mtrls.insert(mtrl_path.clone()) {
                let mtrl_bytes = assets
                    .read_bytes(&mtrl_path)
                    .unwrap_or_else(|e| panic!("unreadable mtrl {mtrl_path}: {e}"));
                let mtrl = MtrlFile::parse(&mtrl_bytes)
                    .unwrap_or_else(|e| panic!("failed parse mtrl {mtrl_path}: {e}"));
                *shpk_counts.entry(mtrl.shpk_name.clone()).or_insert(0) += 1;
            }
        }
    }

    println!(
        "[test] estate 34000003: draws={}, unique_mdls={}, unique_mtrls={}, lights={}, custom_furn_overrides={}, invisible_bg_parts={}, rot_range=[{:.3}, {:.3}]",
        scene.draw_items.len(),
        unique_mdls.len(),
        unique_mtrls.len(),
        scene.point_lights.len(),
        custom_override_count,
        scene.invisible_bg_parts,
        rot_min,
        rot_max
    );
    println!("[test] mtrl shpk distribution: {shpk_counts:?}");
    println!(
        "[test] bounds_min={:?}, bounds_max={:?}",
        scene.bounds_min, scene.bounds_max
    );
}

#[test]
fn quick_no_assets_envb_eorzea_time_and_light_level_table() {
    let scales: Vec<f32> = (0..=5).map(crate::renderer::light_level_scale).collect();
    assert_eq!(scales, vec![1.0, 0.8, 0.6, 0.4, 0.2, 0.0]);
}

#[test]
fn envb_eorzea_time_and_light_level_table() {
    let (mut assets, _) = open_retail_assets_and_db();
    let scene = build_estate_34000003(&mut assets);

    let chand_draws = scene.draw_items.iter().filter(|d| d.is_chandelier).count();
    let chand_lights = scene
        .point_lights
        .iter()
        .filter(|l| l.is_chandelier)
        .count();
    assert!(
        chand_draws > 0,
        "expected chandelier draws in estate 34000003"
    );
    assert!(
        chand_lights > 0,
        "expected chandelier lights in estate 34000003"
    );

    let noon = scene.env.evaluate(12.0);
    let night = scene.env.evaluate(0.0);
    assert!(noon.sun_dir.is_finite() && noon.sun_dir.y > 0.2);
    assert!(night.sun_dir.is_finite() && night.sun_dir.y > 0.2);
    assert!(noon.key_light_intensity.is_finite());
    assert!(night.key_light_intensity.is_finite());
}

#[test]
fn avfx_parse_estate_34000003() {
    let (mut assets, _) = open_retail_assets_and_db();
    let scene = build_estate_34000003(&mut assets);

    assert!(
        scene.vfx_instances.len() >= 40,
        "expected >= 40 vfx instances in estate 34000003, got {}",
        scene.vfx_instances.len()
    );
    let mut unique = HashSet::new();
    let mut non_empty_parsed = 0usize;
    for inst in &scene.vfx_instances {
        if unique.insert(inst.asset_path.clone()) {
            let bytes = assets.read_bytes(&inst.asset_path).unwrap();
            let parsed = crate::assets::avfx::parse_avfx(&bytes);
            if !parsed.particles.is_empty() {
                non_empty_parsed += 1;
            }
        }
    }
    assert!(
        non_empty_parsed > 0,
        "expected parsed .avfx particles across {} unique VFX files",
        unique.len()
    );

    let gobo_planes = scene
        .point_lights
        .iter()
        .filter(|l| l.shape == crate::scene::SceneLightShape::Flat && l.texture_path.is_some())
        .count();
    assert!(
        gobo_planes > 0,
        "expected gobo-textured Flat lights in estate 34000003"
    );
}

#[test]
fn faerie_door_light_range_rate_and_cone() {
    let (mut assets, _) = open_retail_assets_and_db();
    let scene = build_estate_34000003(&mut assets);

    let faerie = scene
        .point_lights
        .iter()
        .find(|l| {
            l.shape == crate::scene::SceneLightShape::Spot && (l.range_rate - 300.0).abs() < 1.0
        })
        .expect("expected RangeRate=300 spot light (faerie door) in estate 34000003");
    assert!(
        faerie.effective_range <= 1.2,
        "expected RangeRate=300 effective_range <= 1.2m, got {}",
        faerie.effective_range
    );
    assert!(
        faerie.attenuation_scale < 0.01,
        "expected attenuation_scale < 0.01 for RangeRate=300, got {}",
        faerie.attenuation_scale
    );
    assert!(
        faerie.spot_cone_falloff_deg > 7.0,
        "expected spot_cone_falloff_deg > 7.0 on faerie door light, got {}",
        faerie.spot_cone_falloff_deg
    );
}

#[test]
fn r9_local_light_intensity_sq_and_range() {
    use crate::scene::{LightFalloffType, SceneLightShape};

    let (mut assets, _) = open_retail_assets_and_db();
    let scene = build_estate_34000003(&mut assets);

    let chandelier = scene
        .point_lights
        .iter()
        .find(|l| {
            l.is_chandelier && l.shape == SceneLightShape::Point && (l.intensity - 4.0).abs() < 1e-3
        })
        .expect("expected I=4.0 chandelier point light in estate 34000003");
    let max_c = chandelier.color_linear[0]
        .max(chandelier.color_linear[1])
        .max(chandelier.color_linear[2]);
    assert!(
        (max_c - 16.0).abs() < 0.25,
        "chandelier intensity^2 expected ~16.0, got {max_c} ({:?})",
        chandelier.color_linear
    );
    assert_eq!(chandelier.falloff_type, LightFalloffType::Quadratic);
    assert!((chandelier.range_rate - 1.0).abs() < 1e-4);
    assert!((chandelier.attenuation_scale - 1.0).abs() < 1e-4);
    assert!(
        (chandelier.effective_range - 28.56).abs() < 0.5,
        "chandelier effective_range={}",
        chandelier.effective_range
    );
    assert!(
        chandelier.ssao_omnishadows,
        "lmp_s0_m0056.sgb light should decode SSAO_Omnishadows=1 from +0x55"
    );

    let window_flat = scene
        .point_lights
        .iter()
        .find(|l| l.shape == SceneLightShape::Flat && l.follows_directional_light)
        .expect("expected TimeAdjusted window Flat light in estate 34000003");
    let wf_max = window_flat.color_linear[0]
        .max(window_flat.color_linear[1])
        .max(window_flat.color_linear[2]);
    assert!(
        (wf_max - 100.0).abs() < 1.0,
        "window flat I=10.0 squared max_c expected ~100.0, got {wf_max}"
    );
    assert_eq!(window_flat.falloff_type, LightFalloffType::Cubic);
    assert!((window_flat.range_rate - 2.0).abs() < 1e-4);
    assert!(window_flat.follows_directional_light);
}

#[test]
fn quick_no_assets_r10_bgpart_flags_and_housing_ssao() {
    let f_off = crate::renderer::encode_instance_sky_vis(Some(0.75), true, false);
    let f_on = crate::renderer::encode_instance_sky_vis(Some(0.75), true, true);
    assert!((f_off.abs() - 0.75).abs() < 1e-6);
    assert_eq!(f_off, -f_on);

    let bg_off = crate::renderer::encode_instance_sky_vis(Some(0.75), false, false);
    let bg_on = crate::renderer::encode_instance_sky_vis(Some(0.75), false, true);
    assert_eq!(bg_off, bg_on);
}

#[test]
fn r10_bgpart_flags_and_housing_ssao() {
    let mut assets = open_retail_assets();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .expect("housing LGB");
    use physis::{Platform, ReadableFile, layer::LayerEntryData, lgb::Lgb};
    let layout = Lgb::from_existing(Platform::Win32, &lgb_bytes).expect("parse housing LGB");
    let paths: std::collections::BTreeSet<_> = layout
        .chunks
        .iter()
        .flat_map(|group| &group.layers)
        .flat_map(|layer| &layer.objects)
        .filter_map(|obj| match &obj.data {
            LayerEntryData::BgPart(bg) if bg.asset_path.value.ends_with(".mdl") => {
                Some(bg.asset_path.value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(paths.len() >= 8, "expected eight distinct housing models");
    for path in paths.into_iter().take(8) {
        let bytes = assets
            .read_bytes(path)
            .unwrap_or_else(|err| panic!("{path}: {err}"));
        let mdl = RawMdl::parse(&bytes).unwrap_or_else(|err| panic!("{path}: {err}"));
        assert!(
            mdl.model_clip_distance.is_finite() && mdl.model_clip_distance >= 0.0,
            "{path}"
        );
    }
}

#[test]
fn r13_db_enable_ssao() {
    let db = db_path();
    assert!(db.exists(), "Required fixture missing: {}", db.display());
    let estate_data = load_estate(db, 34_000_003).expect("load_estate 34000003");
    assert!(
        estate_data.estate.enable_ssao,
        "Expected estate 34000003 enable_ssao = true in world.db"
    );
}

#[test]
fn h1i3_resolves_lcb_for_shell_windows_and_floor_chandeliers() {
    use crate::assets::light_clip::LightClipBounds;
    use crate::scene::SceneLightShape;
    use glam::Vec3;

    let (mut assets, _) = open_retail_assets_and_db();
    let scene = build_estate_34000003(&mut assets);
    let windows: Vec<_> = scene
        .point_lights
        .iter()
        .filter(|light| {
            !light.from_furniture
                && light.shape == SceneLightShape::Flat
                && light.follows_directional_light
        })
        .collect();
    assert_eq!(windows.len(), 14);
    for light in windows {
        assert_eq!(light.clip_bounds.min, Vec3::new(-8.0, -3.0, -8.0));
        assert_eq!(light.clip_bounds.max, Vec3::new(8.0, 1.0, 8.0));
    }
    let basement = scene
        .point_lights
        .iter()
        .find(|light| light.position.distance(Vec3::new(14.0, -2.5, 0.0)) < 0.1)
        .unwrap();
    assert_eq!(basement.clip_bounds.max, Vec3::new(6.4, 2.45, 12.4));
    assert!(
        scene
            .point_lights
            .iter()
            .filter(|light| light.from_furniture)
            .all(|light| light.clip_bounds == LightClipBounds::default())
    );
}
