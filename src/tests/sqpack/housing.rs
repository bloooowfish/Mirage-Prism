use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::db::load_estate;
use crate::housing_scene::InteriorOverrides;
use crate::housing_scene::TableCustomOptions;
use crate::scene::Scene;
use crate::tests::fixtures::db_path;
use crate::tests::fixtures::game_dir;
use std::collections::HashSet;

#[test]
fn retail_0945_main_mesh_uses_unculled_local_shadow() {
    use crate::assets::mdl::MeshCategory;
    use crate::renderer::omni_shadow::local_shadow_two_sided;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).unwrap();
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

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).unwrap();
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
    let game = game_dir();
    let db = db_path();
    assert!(game.exists(), "Missing retail game dir: {}", game.display());
    assert!(db.exists(), "Missing world.db: {}", db.display());

    let estate = load_estate(db, 34_000_003).expect("load_estate");
    let (mut rot_min, mut rot_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for f in &estate.furniture {
        rot_min = rot_min.min(f.rotation);
        rot_max = rot_max.max(f.rotation);
    }

    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("build estate 34000003 scene");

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
    let dir = game_dir();
    let db = db_path();
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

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
    let dir = game_dir();
    let db = db_path();
    assert!(
        dir.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        dir.display(),
        db.display()
    );
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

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
    let dir = game_dir();
    let db = db_path();
    assert!(
        dir.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        dir.display(),
        db.display()
    );
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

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

    let game = game_dir();
    let db = db_path();
    assert!(
        game.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        game.display(),
        db.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("build estate 34000003 scene");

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
    let mut assets = crate::assets::GameAssets::open(game_dir()).expect("open SqPack");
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
        let mdl =
            crate::assets::mdl::RawMdl::parse(&bytes).unwrap_or_else(|err| panic!("{path}: {err}"));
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
fn vendor_permit_keeps_placement_identity_and_catalog_preview() {
    let mut assets = GameAssets::open(game_dir()).expect("open retail SqPack");
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    assert_eq!(
        housing
            .furniture
            .values()
            .filter(|entry| entry.employment_npc_list_id().is_some())
            .count(),
        37
    );
    assert_eq!(housing.furniture[&686].employment_npc_list_id(), Some(10));
    assert!(
        housing
            .furniture
            .values()
            .any(|entry| entry.usage_type == 15 && entry.employment_npc_list_id().is_none())
    );

    let placement = load_estate(db_path(), 34_000_003).expect("read reference estate");
    let permit_index = placement
        .furniture
        .iter()
        .position(|row| row.catalog_id == 686)
        .expect("reference estate has a junkmonger permit");
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db_path()),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();
    assert!(
        !scene
            .draw_items
            .iter()
            .any(|item| item.owner_furniture_id == Some(permit_index as u32))
    );
    // The next placed item keeps its DB row index after the proxy is omitted.
    let next = &placement.furniture[permit_index + 1];
    let next_preview = crate::housing_scene::build_table_only(
        &mut assets,
        Some(next.catalog_id),
        next.stain,
        &TableCustomOptions::default(),
    )
    .unwrap();
    assert!(scene.draw_items.iter().any(|item| {
        item.owner_furniture_id == Some((permit_index + 1) as u32)
            && next_preview
                .draw_items
                .iter()
                .any(|p| p.mdl_path == item.mdl_path)
    }));

    let preview = crate::housing_scene::build_table_only(
        &mut assets,
        Some(686),
        0,
        &TableCustomOptions::default(),
    )
    .unwrap();
    assert!(
        preview
            .draw_items
            .iter()
            .any(|item| item.mdl_path.ends_with("fun_b0_m0243.mdl"))
    );
}

#[test]
fn indoor_fixtures_keep_shell_models_and_authored_door_dye() {
    let mut assets = GameAssets::open(game_dir()).expect("open retail SqPack");
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db_path()),
        34_000_003,
        true,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("load reference estate fixtures");

    for (model, dye) in [
        ("s1h0_co_wid0001.mdl", 0),
        ("s1h0_co_dor0001.mdl", 31),
        ("s1h0_cb_dor0001.mdl", 31),
    ] {
        let items: Vec<_> = scene
            .draw_items
            .iter()
            .filter(|item| item.mdl_path.ends_with(model))
            .collect();
        assert!(!items.is_empty(), "{model} missing");
        assert!(
            items
                .iter()
                .all(|item| item.stain_linear == assets.stain_rgb(dye)),
            "{model} dye"
        );
    }
    assert!(
        !scene
            .draw_items
            .iter()
            .any(|item| item.mdl_path.ends_with("s1h0_co_wid0003.mdl"))
    );
}

#[test]
fn housing_exterior_pathless_window_and_door_variants_resolve() {
    let assets = GameAssets::open(game_dir()).expect("open retail SqPack");
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    let common: Vec<_> = housing
        .exterior_fixtures
        .iter()
        .filter_map(|(&id, entry)| {
            matches!(entry.category, 3 | 4).then_some((id, entry.category, &entry.path))
        })
        .filter(|(_, _, path)| path.starts_with("bgcommon/hou/dyna/com/"))
        .map(|(id, category, _)| (id, category))
        .collect();
    let mut windows = 0;
    let mut doors = 0;
    for (id, category) in common {
        if category == 3 {
            assert!(
                housing.interior_window_sgb(&assets, id).is_some(),
                "window {id}"
            );
            windows += 1;
        } else {
            assert!(
                housing.interior_door_sgb(&assets, id).is_some(),
                "door {id}"
            );
            assert!(
                housing.interior_door_back_sgb(&assets, id).is_some(),
                "back door {id}"
            );
            doors += 1;
        }
    }
    assert_eq!((windows, doors), (19, 19));
    assert!(
        housing
            .interior_window_sgb(&assets, 2564)
            .unwrap()
            .ends_with("com_ci_wid0001.sgb")
    );
    assert!(
        housing
            .interior_door_sgb(&assets, 516)
            .unwrap()
            .ends_with("com_ci_dor0001.sgb")
    );
    assert!(
        housing
            .interior_door_back_sgb(&assets, 516)
            .unwrap()
            .ends_with("com_cb_dor0001.sgb")
    );
}

#[test]
fn r15_interior_window_door_style_and_stain() {
    let game = game_dir();
    let db = db_path();
    assert!(
        game.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        game.display(),
        db.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    assert!(
        !housing.exterior_fixtures.is_empty(),
        "expected HousingExterior fixtures"
    );
    let win_sgb = housing
        .interior_window_sgb(&assets, 2569)
        .expect("expected interior window SGB for 2569");
    assert!(win_sgb.contains("_ci_"), "win_sgb={win_sgb}");
    let dor_sgb = housing
        .interior_door_sgb(&assets, 519)
        .expect("expected interior door SGB for 519");
    assert!(dor_sgb.contains("_ci_"), "dor_sgb={dor_sgb}");
    let dor_back_sgb = housing
        .interior_door_back_sgb(&assets, 519)
        .expect("expected interior door back SGB for 519");
    assert!(dor_back_sgb.contains("_cb_"), "dor_back_sgb={dor_back_sgb}");

    let ov = InteriorOverrides {
        window_style: Some(2569),
        window_stain: Some(35),
        door_style: Some(519),
        door_stain: Some(41),
    };
    let scene =
        crate::housing_scene::build_estate(&mut assets, Some(db), 34_000_003, true, None, &ov, 0)
            .expect("build styled estate 34000003");
    let win_items: Vec<_> = scene
        .draw_items
        .iter()
        .filter(|d| d.mdl_path.contains("wid") && d.stain_linear != [1.0, 1.0, 1.0])
        .collect();
    assert!(!win_items.is_empty(), "expected styled dyed window items");
    let dor_items: Vec<_> = scene
        .draw_items
        .iter()
        .filter(|d| d.mdl_path.contains("dor") && d.stain_linear != [1.0, 1.0, 1.0])
        .collect();
    assert!(!dor_items.is_empty(), "expected styled dyed door items");

    let f1i3_scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        true,
        Some(344),
        &InteriorOverrides::default(),
        0,
    )
    .expect("build f1i3 territory 344");
    assert!(
        f1i3_scene
            .draw_items
            .iter()
            .any(|d| d.mdl_path.contains("_f1_wl_") || d.mdl_path.contains("_f1_fl_")),
        "expected f1i3 floor/wall items"
    );
}

#[test]
fn r15_custom_material_and_aquarium_parse() {
    let game = game_dir();
    assert!(
        game.exists(),
        "Required fixture missing: {}",
        game.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let painting = crate::housing_scene::build_table_only(
        &mut assets,
        Some(1538),
        0,
        &TableCustomOptions {
            material_key: 1358,
            ..Default::default()
        },
    )
    .expect("build painting cat 1538");
    let overridden = painting
        .draw_items
        .iter()
        .flat_map(|d| d.material_overrides.values())
        .any(|p| p.contains("pic/ta/") && !p.contains("/0000/"));
    assert!(
        overridden,
        "expected custom painting MTRL override for cat 1538 key 1358"
    );

    let vase = crate::housing_scene::build_table_only(
        &mut assets,
        Some(220),
        0,
        &TableCustomOptions {
            material_key: 1,
            ..Default::default()
        },
    )
    .expect("build vase cat 220");
    assert!(
        vase.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("han_f4_m0101")),
        "expected custom child flower MDL han_f4_m0101 in vase cat 220 key 1"
    );

    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    let fish_sgb = housing
        .resolve_aquarium_fish_sgb(&assets, 2)
        .expect("resolve AquariumFish row 2");
    assert!(
        fish_sgb.ends_with("fsh_sm_m0040.sgb"),
        "expected fsh_sm_m0040.sgb, got {fish_sgb}"
    );

    let aqua = crate::housing_scene::build_table_only(
        &mut assets,
        Some(456),
        0,
        &TableCustomOptions {
            aquarium_fish: vec![2],
            aquarium_trim: 1,
            aquarium_water: 1,
            ..Default::default()
        },
    )
    .expect("build Tier 4 aquarium cat 456");
    assert!(
        !aqua
            .draw_items
            .iter()
            .any(|d| d.mdl_path.contains("_bas00.mdl")),
        "_bas00.mdl should be replaced when trim_id > 0"
    );
    assert!(
        aqua.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("aqa_ll_bas01")),
        "expected trim MDL aqa_ll_bas01 in aquarium"
    );
    assert!(
        aqua.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("fsh_sm_m0040")),
        "expected fish MDL fsh_sm_m0040 in aquarium"
    );
    assert!(
        aqua.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("fsh_sm_m0040") && !d.anim_chain.is_empty()),
        "expected non-empty swim anim_chain on fish"
    );
}

#[test]
fn h1i3_resolves_lcb_for_shell_windows_and_floor_chandeliers() {
    use crate::assets::light_clip::LightClipBounds;
    use crate::scene::SceneLightShape;
    use glam::Vec3;

    let mut assets = GameAssets::open(game_dir()).unwrap();
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db_path()),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();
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

#[test]
fn retail_758_pile_limit_sheet_and_shell_pcb_collision() {
    use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_TABLETOP, PCB_MAT_WALL};
    use crate::catalog::HousingCatalog;
    use crate::housing_scene::ids::ZoneScope;
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open retail SqPack");
    let catalog = HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None)
        .expect("build HousingCatalog");

    // Retail 7.58 HousingPileLimit has rows 0..=5 with non-zero dimensions on rows 1..=5.
    assert!(
        catalog.pile_limits.len() >= 6,
        "expected >= 6 HousingPileLimit rows, got {}",
        catalog.pile_limits.len()
    );
    for id in 1..=5u8 {
        let row = catalog
            .pile_limit(id)
            .unwrap_or_else(|| panic!("missing HousingPileLimit row {id}"));
        assert!(row.width_cm > 0 && row.depth_cm > 0 && row.height_cm > 0);
    }
    assert!(
        catalog
            .furniture
            .iter()
            .filter(|e| e.domain == ZoneScope::Interior && e.pile_limit_id > 0)
            .count()
            >= 10,
        "expected retail indoor furniture items with non-zero pile_limit_id"
    );

    // Build h1i3 interior shell and confirm real PCB floor + wall triangles are collected.
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        None,
        0,
        true,
        Some(1251),
        &InteriorOverrides::default(),
        0,
    )
    .expect("build h1i3 shell");
    assert!(
        !scene.shell_collision.is_empty(),
        "expected h1i3 shell_collision triangles"
    );
    assert!(scene.shell_collision.has_placeable_bounds);
    let floor_count = scene
        .shell_collision
        .triangles
        .iter()
        .filter(|t| (t.material & PCB_MAT_FLOOR) != 0)
        .count();
    let wall_count = scene
        .shell_collision
        .triangles
        .iter()
        .filter(|t| (t.material & PCB_MAT_WALL) != 0)
        .count();
    assert!(
        floor_count > 100,
        "expected >100 floor tris, got {floor_count}"
    );
    assert!(
        wall_count > 100,
        "expected >100 wall tris, got {wall_count}"
    );
    let hit = scene
        .shell_collision
        .raycast_down(Vec3::new(0.0, 2.0, 0.0), 10.0, PCB_MAT_FLOOR)
        .expect("expected downward floor raycast hit at h1i3 origin");
    assert!(
        hit.point.y.abs() < 0.5,
        "unexpected floor hit y={}",
        hit.point.y
    );

    // Verify tabletop (0x80000) material bits also parse from a real table furniture PCB.
    let table_pcb = assets
        .load_pcb("bgcommon/hou/indoor/general/0001/collision/fun_b0_m0001.pcb")
        .expect("parse table 0001 PCB");
    assert!(
        table_pcb
            .triangles
            .iter()
            .any(|t| (t.material & PCB_MAT_TABLETOP) != 0),
        "expected PCB_MAT_TABLETOP triangles in fun_b0_m0001.pcb"
    );
}

#[test]
fn sqpack_exterior_studio_scenes_build_all_entrances_cleanly() {
    use crate::assets::pcb::PCB_MAT_FLOOR;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind, HouseSize, ZoneScope};

    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    assert!(
        housing.exterior_fixtures.len() >= 300,
        "expected all HousingExterior entries loaded (got {})",
        housing.exterior_fixtures.len()
    );

    // Check all 14 real S/M/L entrance variants parse cleanly with active built state + fences
    for size in [HouseSize::Small, HouseSize::Medium, HouseSize::Large] {
        let territory_id = match size {
            HouseSize::Small => 339,
            HouseSize::Medium => 341,
            _ => 340,
        };
        for &entrance in ExteriorEntrance::variants_for_size(size) {
            let input = SceneInput {
                territory_id,
                scope: ZoneScope::Exterior,
                size,
                is_single_room: false,
                light_level: 0,
                enable_ssao: true,
                interior: StoredHouseInterior::default(),
                exterior: StoredHouseExterior::default(),
                exterior_entrance: entrance,
                exterior_surroundings: crate::housing_scene::ids::ExteriorSurroundings::FlatStudio,
                objects: Vec::new(),
            };
            let scene = crate::housing_scene::build_from_input(&mut assets, &input)
                .unwrap_or_else(|e| panic!("exterior studio {size:?} {entrance:?}: {e:#}"));
            let mounts = crate::housing_scene::fixture_mounts(&scene);
            assert!(!scene.env.is_indoor_housing);
            assert!(
                !scene.draw_items.is_empty(),
                "expected exterior draw items for {size:?} {entrance:?}"
            );
            assert!(
                !mounts.is_empty(),
                "expected exterior FixtureMounts for {size:?} {entrance:?}"
            );
            assert!(
                !scene
                    .draw_items
                    .iter()
                    .any(|d| d.mdl_path.contains("blank")),
                "vacant plot _blank mesh must not leak into built house scene"
            );
            assert!(
                !scene.shell_collision.is_empty()
                    && scene
                        .shell_collision
                        .triangles
                        .iter()
                        .any(|t| (t.material & PCB_MAT_FLOOR) != 0),
                "expected yard toti floor collision for {size:?} {entrance:?}"
            );
            assert!(
                mounts.iter().any(|m| m.slot
                    == crate::housing_scene::ids::FixtureSlot::Exterior(
                        ExteriorFixtureKind::Fence
                    )),
                "expected fence mounts for {size:?} {entrance:?}"
            );
        }
    }
}

#[test]
fn sqpack_ward_terrain_tera_parses_all_five_districts() {
    use crate::assets::tera::{
        TerrainTera, bgplate_dir_from_territory_bg, terrain_tera_path_from_territory_bg,
    };
    use crate::housing_scene::ids::HousingDistrict;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let expected = [
        (HousingDistrict::Mist, 36usize),
        (HousingDistrict::LavenderBeds, 52usize),
        (HousingDistrict::Goblet, 237usize),
        (HousingDistrict::Shirogane, 139usize),
        (HousingDistrict::Empyreum, 64usize),
    ];
    for (district, expected_plates) in expected {
        let tid = district.ward_territory_id();
        let bg = assets
            .territory_bg
            .get(&tid)
            .cloned()
            .unwrap_or_else(|| panic!("missing TerritoryType.Bg for {district:?} ({tid})"));
        let bp_dir = bgplate_dir_from_territory_bg(&bg);
        let tera_path = terrain_tera_path_from_territory_bg(&bg);
        let bytes = assets
            .read_bytes(&tera_path)
            .unwrap_or_else(|e| panic!("read {tera_path}: {e:#}"));
        let tera =
            TerrainTera::parse(&bytes).unwrap_or_else(|e| panic!("parse {tera_path}: {e:#}"));
        assert_eq!(
            tera.plates.len(),
            expected_plates,
            "unexpected plate count for {district:?}"
        );
        assert_eq!(tera.plate_size, 128, "plate_size for {district:?}");
        for &plate in tera.plates.iter().take(4) {
            let mdl_path = TerrainTera::plate_mdl_path(&bp_dir, plate);
            let mbytes = assets
                .read_bytes(&mdl_path)
                .unwrap_or_else(|e| panic!("read {mdl_path}: {e:#}"));
            let meta = RawMdl::parse_meta_only(&mbytes)
                .unwrap_or_else(|e| panic!("parse {mdl_path}: {e:#}"));
            assert!(
                meta.bounds_min.is_finite() && meta.bounds_max.is_finite(),
                "invalid bounds on {mdl_path}"
            );
        }
    }
}

#[test]
fn sqpack_ward_discover_plots_returns_sixty_plots_for_all_districts() {
    use crate::housing_scene::ids::{HouseSize, HousingDistrict};
    use crate::housing_scene::ward_terrain::discover_ward_plots;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    for district in [
        HousingDistrict::Mist,
        HousingDistrict::LavenderBeds,
        HousingDistrict::Goblet,
        HousingDistrict::Shirogane,
        HousingDistrict::Empyreum,
    ] {
        let plots = discover_ward_plots(&mut assets, district)
            .unwrap_or_else(|e| panic!("discover_ward_plots({district:?}): {e:#}"));
        assert_eq!(plots.len(), 60, "expected 60 plots for {district:?}");
        for (idx, plot) in plots.iter().enumerate() {
            assert_eq!(
                plot.plot_number,
                (idx + 1) as u8,
                "plot numbering mismatch in {district:?}"
            );
            assert!(
                matches!(
                    plot.size,
                    HouseSize::Small | HouseSize::Medium | HouseSize::Large
                ),
                "unexpected size {:?} for {district:?} plot #{}",
                plot.size,
                plot.plot_number
            );
        }
        assert!(plots.iter().any(|p| p.size == HouseSize::Small));
        assert!(plots.iter().any(|p| p.size == HouseSize::Medium));
        assert!(plots.iter().any(|p| p.size == HouseSize::Large));
    }
}

#[test]
fn sqpack_ward_surroundings_scene_builds_with_empty_neighbor_plots() {
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");

    let cases = [
        (HousingDistrict::Mist, 1u8, HouseSize::Medium),
        (HousingDistrict::Mist, 31u8, HouseSize::Medium),
        (HousingDistrict::LavenderBeds, 3u8, HouseSize::Large),
        (HousingDistrict::Goblet, 5u8, HouseSize::Large),
        (HousingDistrict::Shirogane, 7u8, HouseSize::Large),
        (HousingDistrict::Empyreum, 60u8, HouseSize::Large),
    ];
    for (district, plot_number, size) in cases {
        assert_ward_scene_case(&mut assets, district, plot_number, size);
    }

    // Verify FlatStudio ignores distant finite ward EnvSpaces that do not cover origin.
    let flat_input = SceneInput {
        territory_id: HousingDistrict::Mist.ward_territory_id(),
        scope: ZoneScope::Exterior,
        size: HouseSize::Medium,
        is_single_room: false,
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior::default(),
        exterior_entrance: ExteriorEntrance::FrontCenter,
        exterior_surroundings: ExteriorSurroundings::FlatStudio,
        objects: Vec::new(),
    };
    let flat_scene =
        crate::housing_scene::build_from_input(&mut assets, &flat_input).expect("build FlatStudio");
    assert!(
        flat_scene
            .env
            .env_spaces
            .iter()
            .all(|sp| !sp.is_finite_volume() || sp.containment_weight(Vec3::ZERO) > 0.0),
        "FlatStudio must not retain distant finite ward EnvSpaces"
    );
}

fn assert_ward_scene_case(
    assets: &mut GameAssets,
    district: crate::housing_scene::ids::HousingDistrict,
    plot_number: u8,
    size: crate::housing_scene::ids::HouseSize,
) {
    use crate::assets::pcb::PCB_MAT_FLOOR;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, HousingDistrict,
        ZoneScope,
    };
    use glam::Vec3;

    let input = SceneInput {
        territory_id: district.ward_territory_id(),
        scope: ZoneScope::Exterior,
        size,
        is_single_room: false,
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior::default(),
        exterior_entrance: ExteriorEntrance::FrontCenter,
        exterior_surroundings: ExteriorSurroundings::Ward {
            district,
            plot_number,
        },
        objects: Vec::new(),
    };
    let scene = crate::housing_scene::build_from_input(assets, &input)
        .unwrap_or_else(|e| panic!("ward scene {district:?} #{plot_number}: {e:#}"));

    assert!(!scene.env.is_indoor_housing);
    assert_eq!(scene.territory_id, district.ward_territory_id());

    let terrain_draws = scene
        .draw_items
        .iter()
        .filter(|d| d.mdl_path.contains("/bgplate/"))
        .count();
    assert!(
        terrain_draws >= 10,
        "expected terrain plates for {district:?} #{plot_number}, got {terrain_draws}"
    );

    let prop_draws = scene
        .draw_items
        .iter()
        .filter(|d| d.owner == crate::scene::OwnerTag::WORLD && !d.mdl_path.contains("/bgplate/"))
        .count();
    assert!(
        prop_draws >= 200,
        "expected ward neighborhood props for {district:?} #{plot_number}, got {prop_draws}"
    );

    let ground_pad_draws = scene
        .draw_items
        .iter()
        .filter(|d| {
            d.owner == crate::scene::OwnerTag::WORLD
                && d.mdl_path.contains("/hou/")
                && (d.mdl_path.contains("toti")
                    || d.mdl_path.contains("_grd")
                    || d.mdl_path.contains("_prp0"))
        })
        .count();
    assert!(
        ground_pad_draws >= 20,
        "expected empty neighbor plot ground pads (*_toti / *_grd* / *_prp0*) for {district:?} #{plot_number}, got {ground_pad_draws}"
    );
    let neighbor_house_draws: Vec<&str> = scene
        .draw_items
        .iter()
        .filter(|d| {
            d.owner == crate::scene::OwnerTag::WORLD
                && d.mdl_path.contains("/hou/dyna/")
                && (d.mdl_path.contains("_rof")
                    || d.mdl_path.contains("_wal")
                    || d.mdl_path.contains("_fnc")
                    || d.mdl_path.contains("_dor")
                    || d.mdl_path.contains("_wid"))
        })
        .map(|d| d.mdl_path.as_str())
        .collect();
    assert!(
        neighbor_house_draws.is_empty(),
        "zero neighbor /hou/dyna/ house meshes must appear with SceneOwner::Shell in {district:?} #{plot_number}: {:?}",
        neighbor_house_draws
    );

    // Zero neighboring house shells: no vacant _blank meshes and all exterior fixture mounts
    // sit near the user's plot at (0, 0, 0).
    assert!(
        !scene
            .draw_items
            .iter()
            .any(|d| d.mdl_path.contains("_blank")),
        "vacant plot _blank mesh must not leak into ward scene"
    );
    let mounts = crate::housing_scene::fixture_mounts(&scene);
    assert!(
        mounts
            .iter()
            .any(|m| m.slot == FixtureSlot::Exterior(ExteriorFixtureKind::Roof)),
        "expected user Roof mount"
    );
    assert!(
        mounts
            .iter()
            .any(|m| m.slot == FixtureSlot::Exterior(ExteriorFixtureKind::Fence)),
        "expected user Fence mounts"
    );
    for mount in &mounts {
        let p = mount.world.w_axis.truncate();
        assert!(
            p.length() < 40.0,
            "fixture mount {:?} far from origin ({p:?}) in {district:?} #{plot_number}",
            mount.slot
        );
    }

    // Scene bounds stay focused on the user's plot near origin so sun shadows and camera framing work.
    let center = 0.5 * (scene.bounds_min + scene.bounds_max);
    assert!(
        center.length() < 30.0,
        "plot bounds center should stay near origin, got {center:?}"
    );

    // User plot yard PCB collision is intact and not expanded by distant ward geometry.
    assert!(
        scene
            .shell_collision
            .triangles
            .iter()
            .any(|t| (t.material & PCB_MAT_FLOOR) != 0),
        "expected yard floor PCB collision for {district:?} #{plot_number}"
    );
    assert!(
        (scene.shell_collision.placeable_bounds_max - scene.shell_collision.placeable_bounds_min)
            .length()
            < 120.0,
        "shell_collision should remain scoped to the user plot, got {:?}..{:?}",
        scene.shell_collision.placeable_bounds_min,
        scene.shell_collision.placeable_bounds_max
    );

    // Mist plots have a local outdoor EnvSpace shifted right onto origin.
    if district == HousingDistrict::Mist {
        assert!(
            scene
                .env
                .env_spaces
                .iter()
                .any(|sp| sp.is_finite_volume()
                    && sp.center.distance(Vec3::new(0.0, 13.0, 0.0)) < 15.0),
            "expected shifted Mist plot EnvSpace near origin for plot #{plot_number}"
        );
    }
}

#[test]
fn sqpack_exterior_wall_roof_type68_locators_place_signboard_and_roof_decor() {
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::exterior::extract_sgb_option_marker_transform;
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, HouseSize,
        HousingDistrict, ZoneScope,
    };
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");

    // 1) Verify direct binary extraction of PositionMarker (type == 68) on Sukiya-zukuri walls,
    //    Shirogane walls, and Mist roof.
    let sukiya_wal = assets
        .read_bytes("bgcommon/hou/dyna/com/l_wal/0014/asset/com_l_wal0014.sgb")
        .expect("read com_l_wal0014.sgb");
    let sukiya_marker =
        extract_sgb_option_marker_transform(&sukiya_wal).expect("com_l_wal0014 type 68 marker");
    let sukiya_t = sukiya_marker.w_axis.truncate();
    assert!(
        sukiya_t.distance(Vec3::new(0.0, 6.0, 11.0)) < 0.01,
        "unexpected com_l_wal0014 type 68 marker {sukiya_t:?}"
    );

    let shiro_wal = assets
        .read_bytes("bg/ffxiv/est_e1/hou/dyna/l_wal/0002/asset/e1h0_l_wal0002.sgb")
        .expect("read e1h0_l_wal0002.sgb");
    let shiro_marker =
        extract_sgb_option_marker_transform(&shiro_wal).expect("e1h0_l_wal0002 type 68 marker");
    assert!(
        shiro_marker
            .w_axis
            .truncate()
            .distance(Vec3::new(0.0, 6.5, 19.49))
            < 0.02
    );

    // 2) Sukiya-zukuri Large United Exterior (walls=3677 -> com_l_wal0014, signboard=2082)
    //    places Signboard at wall_world(0,0,-8) * (0,6,11) = (0,6,3), not the default (0,7,11.5).
    let input = SceneInput {
        territory_id: HousingDistrict::Mist.ward_territory_id(),
        scope: ZoneScope::Exterior,
        size: HouseSize::Large,
        is_single_room: false,
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior {
            walls_id: 3677,
            above_door_banner_id: 2082,
            ..StoredHouseExterior::default()
        },
        exterior_entrance: ExteriorEntrance::FrontCenter,
        exterior_surroundings: ExteriorSurroundings::FlatStudio,
        objects: Vec::new(),
    };
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &input).expect("build Sukiya scene");
    let mounts = crate::housing_scene::fixture_mounts(&scene);
    let signboard_mount = mounts
        .iter()
        .find(|m| m.slot == FixtureSlot::Exterior(ExteriorFixtureKind::Signboard))
        .expect("Signboard mount present");
    let sb_pos = signboard_mount.world.w_axis.truncate();
    assert!(
        sb_pos.distance(Vec3::new(0.0, 6.0, 3.0)) < 0.05,
        "Sukiya-zukuri Signboard should sit on wall gate at (0, 6, 3), got {sb_pos:?}"
    );
}

#[test]
fn sqpack_meadow_studio_builds_terrain_and_forest_cleanly() {
    use crate::assets::pcb::PCB_MAT_FLOOR;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };
    use crate::housing_scene::meadow::MEADOW_TERRAIN_MDL_PATH;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    for size in [HouseSize::Small, HouseSize::Medium, HouseSize::Large] {
        let input = SceneInput {
            territory_id: HousingDistrict::LavenderBeds.ward_territory_id(),
            scope: ZoneScope::Exterior,
            size,
            is_single_room: false,
            light_level: 0,
            enable_ssao: true,
            interior: StoredHouseInterior::default(),
            exterior: StoredHouseExterior::default(),
            exterior_entrance: ExteriorEntrance::FrontCenter,
            exterior_surroundings: ExteriorSurroundings::MeadowStudio,
            objects: Vec::new(),
        };
        let scene = crate::housing_scene::build_from_input(&mut assets, &input)
            .unwrap_or_else(|e| panic!("meadow studio {size:?}: {e:#}"));
        assert!(!scene.env.is_indoor_housing);
        let raw_terrain = scene
            .procedural_models
            .get(MEADOW_TERRAIN_MDL_PATH)
            .expect("procedural meadow_terrain mesh present");
        assert!(!raw_terrain.lod0_vb.is_empty() && !raw_terrain.lod0_ib.is_empty());
        assert!(
            scene
                .draw_items
                .iter()
                .any(|d| d.mdl_path == MEADOW_TERRAIN_MDL_PATH),
            "expected meadow terrain draw item for {size:?}"
        );
        let tree_count = scene
            .draw_items
            .iter()
            .filter(|d| d.mdl_path.contains("f1h1_p1_tree"))
            .count();
        assert!(
            tree_count >= 100,
            "expected dense SqPack forest trees around {size:?} clearing, got {tree_count}"
        );
        assert!(
            !scene
                .draw_items
                .iter()
                .any(|d| d.mdl_path.contains("_blank")),
            "vacant plot _blank mesh must not leak into MeadowStudio"
        );
        assert!(
            (scene.bounds_max - scene.bounds_min).length() < 90.0,
            "scene bounds should stay scoped to the plot for {size:?}: {:?}..{:?}",
            scene.bounds_min,
            scene.bounds_max
        );
        assert!(
            scene
                .shell_collision
                .triangles
                .iter()
                .any(|t| (t.material & PCB_MAT_FLOOR) != 0),
            "expected yard floor PCB collision for {size:?}"
        );
    }
}

#[test]
fn sqpack_envb_rain_and_snow_timelines_and_studio_weather_availability() {
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let input = SceneInput {
        territory_id: HousingDistrict::LavenderBeds.ward_territory_id(),
        scope: ZoneScope::Exterior,
        size: HouseSize::Large,
        is_single_room: false,
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior::default(),
        exterior_entrance: ExteriorEntrance::FrontCenter,
        exterior_surroundings: ExteriorSurroundings::MeadowStudio,
        objects: Vec::new(),
    };
    let mut scene =
        crate::housing_scene::build_from_input(&mut assets, &input).expect("build MeadowStudio");
    assert!(
        scene.weather_catalog.supports(7),
        "MeadowStudio must expose Rain (7)"
    );
    assert!(
        scene.weather_catalog.supports(15),
        "MeadowStudio must expose Snow (15)"
    );

    assert!(scene.env.select_weather(7));
    println!(
        "Lavender Beds Rain(7) rain_keys={} snow_keys={} first={:?}",
        scene.env.rain_keys.len(),
        scene.env.snow_keys.len(),
        scene.env.rain_keys.first()
    );
    let rain_eval = scene.env.evaluate(12.0);
    assert!(
        rain_eval.rain_density > 0.2,
        "Rain weather must evaluate non-zero rain_density, got {}",
        rain_eval.rain_density
    );
    assert!(rain_eval.snow_density < 1e-4);

    assert!(scene.env.select_weather(15));
    println!(
        "Empyreum Snow(15) rain_keys={} snow_keys={} first={:?}",
        scene.env.rain_keys.len(),
        scene.env.snow_keys.len(),
        scene.env.snow_keys.first()
    );
    let snow_eval = scene.env.evaluate(12.0);
    assert!(
        snow_eval.snow_density > 0.2,
        "Snow weather must evaluate non-zero snow_density, got {}",
        snow_eval.snow_density
    );
    assert!(snow_eval.rain_density < 1e-4);
}

#[test]
fn sqpack_makeplace_json_roundtrip_with_real_catalog() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::FixtureSlotKind;
    use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
    use crate::editor::interchange::{decode_preset_json, encode_preset_json};
    use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let assets = GameAssets::open(game_dir()).expect("open SqPack for catalog");
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let indoor_entry = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Interior && f.item_id > 0 && f.dye_count > 0)
        .expect("dyeable indoor item");
    let stain_entry = catalog
        .stains
        .iter()
        .find(|s| s.id > 0 && s.is_housing_applicable)
        .expect("housing stain");
    let mat_choice = catalog
        .material_choices
        .iter()
        .find(|m| m.item_id > 0)
        .expect("material choice");
    let roof_fix = catalog
        .fixtures_by_kind(FixtureSlotKind::Roof)
        .find(|f| f.item_id > 0)
        .expect("roof fixture");

    let mut doc = PresetDocument::new_blank(
        PresetId::new("sqpack-mp-rt").unwrap(),
        "SqPack MP Roundtrip".to_owned(),
        HouseSize::Large,
        HousingDistrict::Shirogane,
        1_700_500_000,
    );
    let obj_id = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: obj_id,
        catalog_id: indoor_entry.catalog_id,
        item_id: indoor_entry.item_id,
        transform: Transform3D {
            pos: [2.5, 1.25, -4.0],
            rotation_rad: -0.9,
        },
        stain: stain_entry.id,
        material_item_key: mat_choice.vase_flower_row_id,
        ..PlacedObject::default()
    });
    let ext = doc.exterior.get_or_insert_with(Default::default);
    ext.fixtures.roof_id = roof_fix.fixture_id;

    let encoded = encode_preset_json(&doc, Some(&catalog)).expect("encode MP JSON");
    let mut stripped: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    stripped["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");
    stripped["interiorFurniture"][0]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");

    let reimported = decode_preset_json(
        &stripped.to_string(),
        Some("SqPack MP Stripped"),
        Some(&catalog),
    )
    .expect("reimport stripped MP JSON");

    assert_eq!(reimported.shell.size, HouseSize::Large);
    assert_eq!(reimported.shell.district, HousingDistrict::Shirogane);
    assert_eq!(reimported.interior.furniture.len(), 1);
    let recovered = &reimported.interior.furniture[0];
    assert_eq!(recovered.catalog_id, indoor_entry.catalog_id);
    assert_eq!(recovered.item_id, indoor_entry.item_id);
    assert_eq!(recovered.stain, stain_entry.id);
    assert_eq!(recovered.material_item_key, mat_choice.vase_flower_row_id);
    assert!(
        (recovered.transform.pos[0] - 2.5).abs() < 1e-4
            && (recovered.transform.pos[1] - 1.25).abs() < 1e-4
            && (recovered.transform.pos[2] - (-4.0)).abs() < 1e-4
    );
    assert!((recovered.transform.rotation_rad - (-0.9)).abs() < 1e-3);
    assert_eq!(
        reimported.exterior.as_ref().unwrap().fixtures.roof_id,
        roof_fix.fixture_id
    );
}

#[test]
fn sqpack_shell_collision_geometry_interior_and_exterior() {
    use crate::catalog::types::PlacementCategory;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };
    use crate::housing_scene::resolve_shell_territory;
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");

    // 1) Center and perimeter correction in all five types of real interiors.
    for size in [
        HouseSize::Apartment,
        HouseSize::FcRoom,
        HouseSize::Small,
        HouseSize::Medium,
        HouseSize::Large,
    ] {
        let tid =
            resolve_shell_territory(None, ZoneScope::Interior, size, HousingDistrict::Mist, 0);
        let input = SceneInput {
            territory_id: tid,
            scope: ZoneScope::Interior,
            size,
            is_single_room: size.is_single_room(),
            light_level: 0,
            enable_ssao: true,
            interior: StoredHouseInterior::default(),
            exterior: StoredHouseExterior::default(),
            exterior_entrance: ExteriorEntrance::FrontCenter,
            exterior_surroundings: ExteriorSurroundings::FlatStudio,
            objects: Vec::new(),
        };
        let scene =
            crate::housing_scene::build_from_input(&mut assets, &input).expect("build interior");
        let sc = &scene.shell_collision;
        assert!(!sc.is_empty(), "empty collision for interior {size:?}");
        assert!(sc.has_placeable_bounds);

        let center_ok = ShellCollisionCheckInput {
            pos: Vec3::ZERO,
            yaw_rad: 0.0,
            scope: ZoneScope::Interior,
            size,
            category: PlacementCategory::Floor,
            radius: 0.4,
        };
        assert_eq!(
            check_shell_fixture_collision(center_ok, sc),
            ShellCollisionStatus::Ok,
            "interior center should be valid for {size:?}"
        );

        let wall_x = sc.placeable_bounds_max.x - 0.1;
        let clip_wall = ShellCollisionCheckInput {
            pos: Vec3::new(wall_x, 0.0, 0.0),
            ..center_ok
        };
        assert_eq!(
            check_shell_fixture_collision(clip_wall, sc),
            ShellCollisionStatus::Ok,
            "interior perimeter wall overlap should be allowed for {size:?}"
        );
        let beyond_sphere = ShellCollisionCheckInput {
            pos: Vec3::new(55.0, 0.0, 0.0),
            ..center_ok
        };
        assert_eq!(
            check_shell_fixture_collision(beyond_sphere, sc),
            ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds),
            "interior >50m sphere should reject for {size:?}"
        );
        let snapped = resolve_forced_shell_snap(beyond_sphere, sc, Some(Vec3::ZERO))
            .expect("test placement has a valid correction");
        assert!(Vec3::from_array(snapped.pos).length() <= 50.0 + 1e-4);
        assert_eq!(
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos: Vec3::from_array(snapped.pos),
                    ..beyond_sphere
                },
                sc
            ),
            ShellCollisionStatus::Ok,
            "forced snap must resolve interior out-of-bounds for {size:?}"
        );
    }

    // 2) Real exterior yards (FlatStudio & Ward + Sukiya house walls_id=3677):
    //    Ward neighbor plots/props do not inflate placeable bounds, inside house volume collides & snaps to yard.
    let sukiya_ext = StoredHouseExterior {
        walls_id: 3677,
        ..StoredHouseExterior::default()
    };
    let ward_scene = crate::housing_scene::build_from_input(
        &mut assets,
        &SceneInput {
            territory_id: HousingDistrict::Mist.ward_territory_id(),
            scope: ZoneScope::Exterior,
            size: HouseSize::Large,
            is_single_room: false,
            light_level: 0,
            enable_ssao: true,
            interior: StoredHouseInterior::default(),
            exterior: sukiya_ext,
            exterior_entrance: ExteriorEntrance::FrontCenter,
            exterior_surroundings: ExteriorSurroundings::Ward {
                district: HousingDistrict::Mist,
                plot_number: 2,
            },
            objects: Vec::new(),
        },
    )
    .expect("build Large Ward scene");
    assert_exterior_ward_server_limits(&ward_scene.shell_collision);
}

fn assert_exterior_ward_server_limits(sc: &crate::scene::collision::ShellCollisionData) {
    use crate::catalog::types::PlacementCategory;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{HouseSize, ZoneScope};
    use glam::Vec3;

    assert!(
        (sc.placeable_bounds_max.x - sc.placeable_bounds_min.x) < 42.0
            && (sc.placeable_bounds_max.z - sc.placeable_bounds_min.z) < 50.0,
        "ward bounds leaked outside plot: {:?}..{:?}",
        sc.placeable_bounds_min,
        sc.placeable_bounds_max
    );

    let yard_ok = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 0.0, 14.0),
        yaw_rad: 0.0,
        scope: ZoneScope::Exterior,
        size: HouseSize::Large,
        category: PlacementCategory::OutdoorFurnishing,
        radius: 0.5,
    };
    assert_eq!(
        check_shell_fixture_collision(yard_ok, sc),
        ShellCollisionStatus::Ok
    );

    // Exterior uses retail server hard limit: house volume is allowed, outside plot or |y| > 7 snaps in.
    let inside_house = ShellCollisionCheckInput {
        pos: Vec3::new(0.0, 0.0, -8.0),
        ..yard_ok
    };
    assert_eq!(
        check_shell_fixture_collision(inside_house, sc),
        ShellCollisionStatus::Ok
    );
    for (bad_pos, check_y) in [
        (Vec3::new(25.0, 2.5, 0.0), Some(2.5f32)),
        (Vec3::new(0.0, 7.5, 14.0), Some(7.0f32)),
        (Vec3::new(0.0, -7.5, 14.0), Some(-7.0f32)),
    ] {
        let oob = ShellCollisionCheckInput {
            pos: bad_pos,
            ..yard_ok
        };
        assert_eq!(
            check_shell_fixture_collision(oob, sc),
            ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
        );
        let snapped = resolve_forced_shell_snap(oob, sc, Some(yard_ok.pos))
            .expect("exterior server snap must find valid position");
        if let Some(expected_y) = check_y {
            assert!((snapped.pos[1] - expected_y).abs() < 1e-4);
        }
        assert_eq!(
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos: Vec3::from_array(snapped.pos),
                    ..oob
                },
                sc
            ),
            ShellCollisionStatus::Ok
        );
    }
}

#[test]
fn sqpack_interior_retail_50m_sphere_matches_live_probe() {
    use crate::catalog::types::PlacementCategory;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorSurroundings, HouseSize, ZoneScope};
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    for (size, tid) in [(HouseSize::Medium, 283u16), (HouseSize::Large, 344u16)] {
        let scene = crate::housing_scene::build_from_input(
            &mut assets,
            &SceneInput {
                territory_id: tid,
                scope: ZoneScope::Interior,
                size,
                is_single_room: false,
                light_level: 0,
                enable_ssao: true,
                interior: StoredHouseInterior::default(),
                exterior: StoredHouseExterior::default(),
                exterior_entrance: ExteriorEntrance::FrontCenter,
                exterior_surroundings: ExteriorSurroundings::FlatStudio,
                objects: Vec::new(),
            },
        )
        .expect("build interior probe scene");
        let sc = &scene.shell_collision;
        let check = |pos: Vec3, cat: PlacementCategory| {
            check_shell_fixture_collision(
                ShellCollisionCheckInput {
                    pos,
                    yaw_rad: 0.0,
                    scope: ZoneScope::Interior,
                    size,
                    category: cat,
                    radius: 0.45,
                },
                sc,
            )
        };
        for ok_pos in [
            Vec3::new(0.0, -1.5, 0.0),
            Vec3::new(11.95, 0.0, 2.0),
            Vec3::new(19.85, 0.0, 2.0),
            Vec3::new(50.0, 0.0, 0.0),
            Vec3::new(0.0, 50.0, 0.0),
            Vec3::new(0.0, -50.0, 0.0),
            Vec3::new(0.0, 0.0, 50.0),
            Vec3::new(35.35, 35.35, 0.0),
            Vec3::new(28.86, 28.86, 28.86),
            Vec3::new(30.0, 0.0, 40.0),
            Vec3::new(30.0, 40.0, 0.0),
        ] {
            for cat in [
                PlacementCategory::Floor,
                PlacementCategory::Tabletop,
                PlacementCategory::WallMounted,
            ] {
                assert_eq!(
                    check(ok_pos, cat),
                    ShellCollisionStatus::Ok,
                    "{size:?} {cat:?} should allow {ok_pos:?}"
                );
            }
        }
        for oob_pos in [
            Vec3::new(50.01, 0.0, 0.0),
            Vec3::new(35.36, 35.36, 0.0),
            Vec3::new(28.87, 28.87, 28.87),
            Vec3::new(30.0, 40.01, 0.0),
        ] {
            let input = ShellCollisionCheckInput {
                pos: oob_pos,
                yaw_rad: 0.0,
                scope: ZoneScope::Interior,
                size,
                category: PlacementCategory::Floor,
                radius: 0.45,
            };
            assert_eq!(
                check_shell_fixture_collision(input, sc),
                ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds),
                "{size:?} should reject {oob_pos:?}"
            );
            let snapped = resolve_forced_shell_snap(input, sc, None).expect("interior sphere snap");
            assert!(Vec3::from_array(snapped.pos).length() <= 50.0 + 1e-4);
            assert_eq!(
                check(Vec3::from_array(snapped.pos), PlacementCategory::Floor),
                ShellCollisionStatus::Ok
            );
        }
    }
}

#[test]
fn sqpack_exterior_map_range_and_retail_item_radii() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{FixtureSlotKind, PlacementCategory};
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionStatus, check_shell_fixture_collision,
        resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };
    use glam::Vec3;
    use std::collections::HashMap;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let expected_radii = [
        (17_982u32, 0.50f32),
        (33_297u32, 0.40f32),
        (20_772u32, 0.75f32),
        (6_600u32, 0.2505f32),
        (33_294u32, 0.5485f32),
    ];
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)
        .expect("load housing asset tables");
    let mut cache: HashMap<String, crate::scene::MdlQuickMeta> = HashMap::new();
    for (item_id, expected_r) in expected_radii {
        let cid = catalog
            .furniture_by_item_id(ZoneScope::Exterior, item_id)
            .expect("outdoor catalog item")
            .catalog_id;
        let r = crate::housing_scene::resolve_retail_collision_radius(
            &mut assets,
            &housing,
            &mut cache,
            ZoneScope::Exterior,
            cid,
        )
        .expect("retail collision radius");
        assert!(
            (r - expected_r).abs() < 0.02,
            "item {item_id} radius mismatch: expected ~{expected_r}, got {r}"
        );
    }

    let expected_extents = [
        (HouseSize::Small, 12.5f32, 12.5f32),
        (HouseSize::Medium, 16.5f32, 16.5f32),
        (HouseSize::Large, 20.5f32, 24.5f32),
    ];
    for (size, exp_x, exp_z) in expected_extents {
        let mut ext = StoredHouseExterior::default();
        if size == HouseSize::Medium {
            let pick = |kind: FixtureSlotKind| {
                catalog
                    .fixtures_by_kind(kind)
                    .find(|e| e.plot_size.is_none_or(|ps| ps == 1))
                    .map_or(0, |e| e.fixture_id)
            };
            ext.roof_id = pick(FixtureSlotKind::Roof);
            ext.walls_id = pick(FixtureSlotKind::ExteriorWall);
            ext.fence_id = pick(FixtureSlotKind::Fence);
        }
        let scene = crate::housing_scene::build_from_input(
            &mut assets,
            &SceneInput {
                territory_id: HousingDistrict::Mist.ward_territory_id(),
                scope: ZoneScope::Exterior,
                size,
                is_single_room: false,
                light_level: 0,
                enable_ssao: true,
                interior: StoredHouseInterior::default(),
                exterior: ext,
                exterior_entrance: ExteriorEntrance::FrontCenter,
                exterior_surroundings: ExteriorSurroundings::FlatStudio,
                objects: Vec::new(),
            },
        )
        .expect("build exterior studio scene");
        let sc = &scene.shell_collision;
        assert!(
            !sc.plot_ranges.is_empty(),
            "missing plot_ranges for {size:?}"
        );
        let ext_v = sc.plot_ranges[0].half_extents;
        assert!(
            (ext_v.x.min(ext_v.z) - exp_x.min(exp_z)).abs() < 0.5
                && (ext_v.x.max(ext_v.z) - exp_x.max(exp_z)).abs() < 0.5,
            "unexpected MapRange half-extents for {size:?}: {ext_v:?}"
        );
        if size == HouseSize::Medium {
            let on_roof = ShellCollisionCheckInput {
                pos: Vec3::new(0.0, 6.0, -4.0),
                yaw_rad: 0.0,
                scope: ZoneScope::Exterior,
                size,
                category: PlacementCategory::OutdoorFurnishing,
                radius: 0.4,
            };
            assert_eq!(
                check_shell_fixture_collision(on_roof, sc),
                ShellCollisionStatus::Ok
            );
            let above_ceiling = ShellCollisionCheckInput {
                pos: Vec3::new(0.0, 7.2, -4.0),
                ..on_roof
            };
            assert_eq!(
                check_shell_fixture_collision(above_ceiling, sc),
                ShellCollisionStatus::Colliding(
                    crate::editor::shell_collision::ShellCollisionReason::OutOfBounds
                )
            );
            let snapped =
                resolve_forced_shell_snap(above_ceiling, sc, Some(Vec3::new(0.0, 0.0, 10.0)))
                    .expect("test placement has a valid correction");
            assert!((snapped.pos[1] - 7.0).abs() < 1e-4);
            assert_eq!(
                check_shell_fixture_collision(
                    ShellCollisionCheckInput {
                        pos: Vec3::from_array(snapped.pos),
                        ..above_ceiling
                    },
                    sc
                ),
                ShellCollisionStatus::Ok
            );
        }
    }
}

#[test]
fn sqpack_remakeplace_partial_exterior_and_stargazing_deck_diagnostics() {
    use crate::catalog::HousingCatalog;
    use crate::editor::interchange::decode_preset_json;
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{
        ExteriorFixtureKind, FixtureSlot, HouseSize, SceneOwner, ZoneScope,
    };

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let partial_json = r#"{
        "houseSize": "Medium",
        "interiorScale": 100.0,
        "exteriorScale": 1.0,
        "interiorFixture": [{ "type": "District", "name": "Mist", "level": "", "itemId": 0 }],
        "exteriorFixture": [
            { "type": "Door", "name": "Hingan Door (Mokuzo)", "level": "", "itemId": 20701, "color": "" },
            { "type": "Window", "name": "Hingan Oblong Window", "level": "", "itemId": 20698, "color": "" }
        ],
        "interiorFurniture": [],
        "exteriorFurniture": [
            { "name": "Stargazing Deck", "itemId": 41832, "transform": { "location": [-15.68, 12.21, -0.56], "rotation": [0, 0, -0.7071067, 0.7071068], "scale": [1, 1, 1] }, "properties": {}, "attachments": [] }
        ],
        "properties": { "entranceLayout": "Center" }
    }"#;
    let mut partial_doc =
        decode_preset_json(partial_json, Some("PartialExt"), Some(&catalog)).expect("decode");
    let ext = partial_doc.exterior.as_ref().expect("exterior");
    assert!(ext.fixtures.roof_id > 0, "default Mist roof missing");
    assert!(ext.fixtures.walls_id > 0, "default Mist walls missing");
    assert!(ext.fixtures.door_id > 0, "Hingan Door missing");
    assert!(ext.fixtures.windows_id > 0, "Hingan Window missing");

    partial_doc.shell.active_scope = ZoneScope::Exterior;
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&partial_doc))
            .expect("build exterior scene");
    for expected_kind in [
        ExteriorFixtureKind::Roof,
        ExteriorFixtureKind::Wall,
        ExteriorFixtureKind::Fence,
    ] {
        let slot = SceneOwner::Fixture(FixtureSlot::Exterior(expected_kind)).to_owner_tag();
        assert!(scene.draw_items.iter().any(|d| d.owner == slot));
    }

    let united_json = r#"{
        "houseSize": "Large",
        "interiorFixture": [{ "type": "District", "name": "Minimalist", "level": "", "itemId": 0 }],
        "exteriorFixture": [{ "type": "Exterior Wall", "name": "Large Cafe Walls", "level": "", "itemId": 35814, "color": "AC5F58FF" }],
        "interiorFurniture": [],
        "exteriorFurniture": []
    }"#;
    let united_doc = decode_preset_json(united_json, Some("United"), Some(&catalog)).unwrap();
    let united_ext = &united_doc.exterior.as_ref().unwrap().fixtures;
    assert!(
        catalog
            .active_united_exterior(united_ext, HouseSize::Large)
            .is_some()
    );
    assert!(
        ExteriorFixtureKind::ALL
            .iter()
            .all(|&k| united_ext.part_stain(k) == united_ext.walls_stain
                && united_ext.walls_stain > 0)
    );

    let empty_ext_united = r#"{
        "houseSize": "Large",
        "interiorFixture": [
            { "type": "Door", "name": "", "level": "Ground Floor", "itemId": 41812 },
            { "type": "Window", "name": "", "level": "Ground Floor", "itemId": 41812 }
        ],
        "exteriorFixture": [],
        "interiorFurniture": [],
        "exteriorFurniture": []
    }"#;
    let fallback_doc =
        decode_preset_json(empty_ext_united, Some("FallbackUnited"), Some(&catalog)).unwrap();
    assert!(
        catalog
            .active_united_exterior(
                &fallback_doc.exterior.as_ref().unwrap().fixtures,
                HouseSize::Large
            )
            .is_some()
    );

    assert_stargazing_deck_exterior_collision(&mut assets, &catalog, &scene);
}

fn assert_stargazing_deck_exterior_collision(
    assets: &mut GameAssets,
    catalog: &crate::catalog::HousingCatalog,
    scene: &Scene,
) {
    use crate::catalog::types::PlacementCategory;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{HouseSize, ZoneScope};
    use glam::Vec3;
    use std::collections::HashMap;

    let housing =
        crate::housing_assets::HousingAssetTables::load(assets).expect("load housing asset tables");
    let mut cache: HashMap<String, crate::scene::MdlQuickMeta> = HashMap::new();
    let cid = catalog
        .furniture_by_item_id(ZoneScope::Exterior, 41832)
        .unwrap()
        .catalog_id;
    let stargazing_r = crate::housing_scene::resolve_retail_collision_radius(
        assets,
        &housing,
        &mut cache,
        ZoneScope::Exterior,
        cid,
    )
    .expect("Stargazing Deck collision radius");
    assert!((stargazing_r - 2.5).abs() < 1e-3);
    assert!(
        scene
            .shell_collision
            .contains_in_plot_range(Vec3::new(-15.68, -0.56, 12.21))
    );
    let inside_deck = ShellCollisionCheckInput {
        pos: Vec3::new(-15.68, -0.56, 12.21),
        yaw_rad: 0.0,
        scope: ZoneScope::Exterior,
        size: HouseSize::Medium,
        category: PlacementCategory::OutdoorFurnishing,
        radius: stargazing_r,
    };
    assert_eq!(
        check_shell_fixture_collision(inside_deck, &scene.shell_collision),
        ShellCollisionStatus::Ok
    );

    let oob_deck = ShellCollisionCheckInput {
        pos: Vec3::new(-17.0, -0.56, 12.21),
        ..inside_deck
    };
    assert_eq!(
        check_shell_fixture_collision(oob_deck, &scene.shell_collision),
        ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds)
    );
    let snapped = resolve_forced_shell_snap(oob_deck, &scene.shell_collision, None)
        .expect("out-of-bounds Stargazing Deck should snap to MapRange edge");
    assert!((snapped.pos[1] - (-0.56)).abs() < 1e-4);
    assert_eq!(
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos: Vec3::from_array(snapped.pos),
                ..oob_deck
            },
            &scene.shell_collision
        ),
        ShellCollisionStatus::Ok
    );
}

#[test]
fn sqpack_all_ward_plots_have_server_map_range_and_shirogane_p1_matches_retail_probe() {
    use crate::catalog::types::PlacementCategory;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision,
    };
    use crate::housing_scene::ids::{
        ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
    };
    use crate::housing_scene::ward_terrain::{extract_ward_plots_from_lgb, load_plot_map_range};
    use crate::scene::load_territory_lgb_bytes;
    use glam::Vec3;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open SqPack");
    for district in [
        HousingDistrict::Mist,
        HousingDistrict::LavenderBeds,
        HousingDistrict::Goblet,
        HousingDistrict::Shirogane,
        HousingDistrict::Empyreum,
    ] {
        let territory_id = district.ward_territory_id();
        let (_, _, _, lgb) = load_territory_lgb_bytes(&mut assets, territory_id).unwrap();
        let plots = extract_ward_plots_from_lgb(&lgb);
        assert_eq!(plots.len(), 60, "expected 60 plots in {district:?}");
        for plot in plots {
            let (_, ext) =
                load_plot_map_range(&mut assets, territory_id, plot.plot_number, plot.world)
                    .unwrap_or_else(|| {
                        panic!(
                            "missing planmap MapRange for {district:?} plot #{}",
                            plot.plot_number
                        )
                    });
            assert!(
                ext.is_finite() && ext.min_element() > 5.0,
                "invalid MapRange extents for {district:?} plot #{}: {ext:?}",
                plot.plot_number
            );
        }
    }

    let scene = crate::housing_scene::build_from_input(
        &mut assets,
        &SceneInput {
            territory_id: HousingDistrict::Shirogane.ward_territory_id(),
            scope: ZoneScope::Exterior,
            size: HouseSize::Medium,
            is_single_room: false,
            light_level: 0,
            enable_ssao: true,
            interior: StoredHouseInterior::default(),
            exterior: StoredHouseExterior::default(),
            exterior_entrance: ExteriorEntrance::FrontCenter,
            exterior_surroundings: ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 1,
            },
            objects: Vec::new(),
        },
    )
    .expect("build Shirogane Plot 1 Medium scene");
    let check = |pos: Vec3| {
        check_shell_fixture_collision(
            ShellCollisionCheckInput {
                pos,
                yaw_rad: 0.0,
                scope: ZoneScope::Exterior,
                size: HouseSize::Medium,
                category: PlacementCategory::OutdoorFurnishing,
                radius: 2.5,
            },
            &scene.shell_collision,
        )
    };
    for ok_pos in [
        Vec3::new(-15.77, 0.0, 0.0),
        Vec3::new(15.81, 0.0, 0.0),
        Vec3::new(0.0, 0.0, -15.90),
        Vec3::new(0.0, 0.0, 16.06),
        Vec3::new(0.0, -7.0, 0.0),
        Vec3::new(0.0, 7.0, 0.0),
        Vec3::new(0.0, 0.0, -4.0),
        Vec3::new(0.0, 3.0, -4.0),
        Vec3::new(0.0, -0.56, 12.21),
    ] {
        assert_eq!(
            check(ok_pos),
            ShellCollisionStatus::Ok,
            "expected Ok at {ok_pos:?}"
        );
    }
    for oob_pos in [
        Vec3::new(-15.79, 0.0, 0.0),
        Vec3::new(15.84, 0.0, 0.0),
        Vec3::new(0.0, 0.0, -15.93),
        Vec3::new(0.0, 0.0, 16.08),
        Vec3::new(0.0, -7.01, 0.0),
        Vec3::new(0.0, 7.01, 0.0),
    ] {
        assert_eq!(
            check(oob_pos),
            ShellCollisionStatus::Colliding(ShellCollisionReason::OutOfBounds),
            "expected OutOfBounds at {oob_pos:?}"
        );
    }
}

#[test]
fn sqpack_mirage_prism_export_is_rmp_compatible_without_extension_metadata() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::FixtureSlotKind;
    use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
    use crate::editor::interchange::decode_preset_json;
    use crate::editor::repo::{PresetMetadataPatch, PresetRepository};
    use crate::housing_scene::ids::{ExteriorEntrance, HouseSize, HousingDistrict, ZoneScope};

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let assets = GameAssets::open(game_dir()).expect("open SqPack for catalog");
    let catalog =
        HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).expect("build catalog");

    let indoor = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Interior && f.item_id > 0 && f.dye_count > 0)
        .expect("indoor dyeable furniture");
    let outdoor = catalog
        .furniture
        .iter()
        .find(|f| f.domain == ZoneScope::Exterior && f.item_id > 0 && f.dye_count > 0)
        .expect("outdoor dyeable furniture");
    let stain = catalog
        .stains
        .iter()
        .find(|s| s.id > 0 && s.is_housing_applicable)
        .expect("housing stain");
    let united = catalog
        .fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| u.plot_size == Some(1) && u.united_part_ids.is_some_and(|p| p[2] > 0 && p[3] > 0))
        .expect("medium united exterior");
    let united_parts = united.united_part_ids.unwrap();

    let mut doc = PresetDocument::new_blank(
        PresetId::new("rmp-compat-src").unwrap(),
        "RMP Compat Source".to_owned(),
        HouseSize::Medium,
        HousingDistrict::Mist,
        1_700_600_000,
    );
    doc.atmosphere.light_level = 2;
    doc.shell.renovation_row_id = 17;
    doc.interior.fixtures.renovation_row_id = 17;
    doc.interior.fixtures.window_style = united_parts[2] as u16;
    doc.interior.fixtures.door_style = united_parts[3] as u16;
    let oid_in = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: oid_in,
        catalog_id: indoor.catalog_id,
        item_id: indoor.item_id,
        transform: Transform3D {
            pos: [1.5, 0.5, -2.0],
            rotation_rad: 0.75,
        },
        stain: stain.id,
        ..PlacedObject::default()
    });
    let oid_out = doc.allocate_object_id();
    let ext = doc.exterior.get_or_insert_with(Default::default);
    ext.entrance = ExteriorEntrance::FrontLeft;
    ext.fixtures.apply_united_parts(united_parts);
    ext.furniture.push(PlacedObject {
        id: oid_out,
        catalog_id: outdoor.catalog_id,
        item_id: outdoor.item_id,
        transform: Transform3D {
            pos: [4.0, 0.0, 3.0],
            rotation_rad: -0.5,
        },
        stain: stain.id,
        ..PlacedObject::default()
    });

    let tmp_root = std::env::temp_dir().join(format!("mprism_rmp_compat_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    let mut repo = PresetRepository::open(tmp_root.clone()).expect("open temp repo");
    repo.save_with_catalog(&mut doc, Some(&catalog), 1_700_600_001)
        .expect("save preset");
    let dup = repo
        .duplicate_with_catalog(&doc.meta.id, None, Some(&catalog), 1_700_600_002)
        .expect("duplicate with catalog");
    let patch = PresetMetadataPatch {
        name: "RMP Compat Renamed".to_owned(),
        description: String::new(),
        tags: Vec::new(),
    };
    repo.update_metadata_with_catalog(&dup.meta.id, patch, Some(&catalog), 1_700_600_003)
        .expect("rename with catalog");

    let saved_path = tmp_root
        .join("medium")
        .join(format!("{}.json", dup.meta.id.as_str()));
    let raw = std::fs::read_to_string(&saved_path).expect("read saved preset JSON");
    let mut val: serde_json::Value = serde_json::from_str(&raw).expect("parse saved JSON");
    assert!((val["lightLevel"].as_f64().unwrap() - 0.6).abs() < 1e-3);
    assert_eq!(val["properties"]["entranceLayout"].as_str(), Some("Left"));
    val["properties"]
        .as_object_mut()
        .unwrap()
        .remove("miragePrism");
    for key in ["interiorFurniture", "exteriorFurniture"] {
        for item in val[key].as_array_mut().unwrap() {
            item["properties"]
                .as_object_mut()
                .unwrap()
                .remove("miragePrism");
        }
    }
    for key in ["interiorFixture", "exteriorFixture"] {
        for fix in val[key].as_array().unwrap() {
            assert!(
                !(fix["name"].as_str().unwrap_or("").is_empty() && fix["itemId"] == 0),
                "empty ghost fixture in {key}: {fix}"
            );
        }
    }

    let recovered = decode_preset_json(&val.to_string(), Some("StrippedRMP"), Some(&catalog))
        .expect("decode stripped RMP JSON");
    let _ = std::fs::remove_dir_all(&tmp_root);

    assert_eq!(recovered.atmosphere.light_level, 2);
    assert_eq!(recovered.shell.renovation_row_id, 17);
    assert_eq!(
        recovered.interior.fixtures.window_style,
        united_parts[2] as u16
    );
    assert_eq!(
        recovered.interior.fixtures.door_style,
        united_parts[3] as u16
    );
    assert_eq!(
        recovered.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::FrontLeft
    );
    assert_eq!(recovered.interior.furniture.len(), 1);
    assert_eq!(recovered.exterior.as_ref().unwrap().furniture.len(), 1);
    assert_eq!(
        recovered.interior.furniture[0].catalog_id,
        indoor.catalog_id
    );
    assert_eq!(recovered.interior.furniture[0].stain, stain.id);
    assert_eq!(
        recovered.exterior.as_ref().unwrap().furniture[0].catalog_id,
        outdoor.catalog_id
    );
}

#[test]
#[ignore = "requires MIRAGE_MAKEPLACE_SAVES and an installed game catalog"]
fn sqpack_installed_makeplace_library_resolves_without_writes() {
    use crate::assets::GameAssets;
    use crate::catalog::HousingCatalog;
    use crate::editor::makeplace::PresetInput;
    use crate::housing_scene::ids::ZoneScope;
    use std::{fs, path::PathBuf};
    let dir = PathBuf::from(
        std::env::var_os("MIRAGE_MAKEPLACE_SAVES").expect("set MIRAGE_MAKEPLACE_SAVES"),
    );
    let assets = GameAssets::open(crate::tests::fixtures::game_dir()).unwrap();
    let cat = HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).unwrap();
    let mut paths = vec![dir];
    let mut counts = [0; 2];
    let mut objects = [0; 2];
    let mut failures = Vec::new();
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(fs::read_dir(path).unwrap().map(|p| p.unwrap().path()));
            continue;
        }
        let index = match path.extension().and_then(|ext| ext.to_str()) {
            Some("json") => 0,
            Some("backup") => 1,
            _ => continue,
        };
        counts[index] += 1;
        let input = PresetInput::read(&path).unwrap();
        let (_, _, inside, outside) = input.metadata().unwrap();
        match input.resolve(Some(&cat)) {
            Ok(doc) => {
                let furnishings = doc
                    .scope_objects(ZoneScope::Interior)
                    .iter()
                    .chain(doc.scope_objects(ZoneScope::Exterior));
                assert!(
                    furnishings.clone().all(|item| item.catalog_id != 0),
                    "{}",
                    path.display()
                );
                assert_eq!(furnishings.count(), inside + outside, "{}", path.display());
                objects[index] += inside + outside;
            }
            Err(err) => failures.push(format!("{}: {err:#}", path.display())),
        }
    }
    eprintln!("MakePlace library: JSON/backups {counts:?}, resolved objects {objects:?}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(counts[0] > 0);
}

#[test]
#[ignore = "requires MIRAGE_MAKEPLACE_CUSTOM and an installed game catalog"]
fn sqpack_installed_makeplace_custom_designs_resolve_without_writes() {
    use crate::assets::GameAssets;
    use crate::catalog::HousingCatalog;
    use crate::editor::document::PresetId;
    use crate::editor::interchange::read_preset_json_file;
    use crate::editor::makeplace::{decode_rmp_custom_design_value, is_rmp_custom_design_root};
    use std::{fs, path::PathBuf};

    let dir = PathBuf::from(
        std::env::var_os("MIRAGE_MAKEPLACE_CUSTOM").expect("set MIRAGE_MAKEPLACE_CUSTOM"),
    );
    let assets = GameAssets::open(crate::tests::fixtures::game_dir()).unwrap();
    let cat = HousingCatalog::build_from_sqpack(&assets.fast_sqpack(), None).unwrap();
    let mut count = 0usize;
    let mut total_items = 0usize;
    let mut failures = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        count += 1;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design");
        let parsed = read_preset_json_file(&path)
            .and_then(|raw| Ok(serde_json::from_str::<serde_json::Value>(&raw)?));
        match parsed {
            Ok(root) if root.as_object().is_some_and(is_rmp_custom_design_root) => {
                match decode_rmp_custom_design_value(
                    &root,
                    PresetId::from_name_slug(stem, None),
                    stem,
                    1,
                    &cat,
                ) {
                    Ok(design) => total_items += design.items.len(),
                    Err(err) => failures.push(format!("{}: {err:#}", path.display())),
                }
            }
            Ok(_) => failures.push(format!(
                "{}: not recognized as RMP custom design",
                path.display()
            )),
            Err(err) => failures.push(format!("{}: {err:#}", path.display())),
        }
    }
    eprintln!("MakePlace Custom designs: files={count}, resolved items={total_items}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(count > 0);
}

#[test]
fn r18_aquarium_move_path_sqpack() {
    use crate::scene::{AnimEvalContext, eval_anim_chain};

    let game = game_dir();
    assert!(
        game.exists(),
        "Required fixture missing: {}",
        game.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let housing =
        crate::housing_assets::HousingAssetTables::load(&assets).expect("load housing tables");
    let (&aq_cat, _) = housing
        .furniture
        .iter()
        .find(|(_, e)| e.model_key == 456)
        .expect("Aquarium row");
    let aq_scene = crate::housing_scene::build_table_only(
        &mut assets,
        Some(aq_cat),
        0,
        &TableCustomOptions {
            aquarium_fish: vec![2],
            aquarium_trim: 1,
            aquarium_water: 1,
            ..Default::default()
        },
    )
    .expect("build Tier 4 Aquarium");
    let fish_item = aq_scene
        .draw_items
        .iter()
        .find(|d| d.anim_chain.iter().any(|s| s.move_path.is_some()))
        .expect("expected Aquarium fish DrawItem with MovePathTrack");
    let p0 = eval_anim_chain(
        fish_item.root_world,
        &fish_item.anim_chain,
        AnimEvalContext {
            time_sec: 0.0,
            ..Default::default()
        },
        true,
        true,
        true,
    )
    .world
    .w_axis
    .truncate();
    let p5 = eval_anim_chain(
        fish_item.root_world,
        &fish_item.anim_chain,
        AnimEvalContext {
            time_sec: 5.0,
            ..Default::default()
        },
        true,
        true,
        true,
    )
    .world
    .w_axis
    .truncate();
    assert!(
        p0.distance(p5) > 0.2,
        "expected Aquarium fish to swim along MovePathTrack over 5s: p0={p0:?}, p5={p5:?}"
    );
}
