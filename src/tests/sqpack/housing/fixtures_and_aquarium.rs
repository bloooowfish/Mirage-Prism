use super::helpers::{open_retail_assets, open_retail_assets_and_db};
use crate::db::load_estate;
use crate::housing_scene::{InteriorOverrides, TableCustomOptions};
use crate::tests::fixtures::db_path;

#[test]
fn vendor_permit_keeps_placement_identity_and_catalog_preview() {
    let mut assets = open_retail_assets();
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
    let (mut assets, db) = open_retail_assets_and_db();
    let scene = crate::housing_scene::build_estate(
        &mut assets,
        Some(db),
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
    let assets = open_retail_assets();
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
    let (mut assets, db) = open_retail_assets_and_db();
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
    let mut assets = open_retail_assets();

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
fn r18_aquarium_move_path_sqpack() {
    use crate::scene::{AnimEvalContext, eval_anim_chain};

    let mut assets = open_retail_assets();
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
