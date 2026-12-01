use crate::assets::GameAssets;
use crate::housing_scene::TableCustomOptions;
use crate::scene::sgb_timeline::evaluate_layout_timelines;
use crate::tests::fixtures::game_dir;

#[test]
fn housing_switches_follow_authored_slots_and_member_controls() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let mut timeline = |model: u16, state, placed| {
        let path = format!("bgcommon/hou/indoor/general/{model:04}/asset/fun_b0_m{model:04}.sgb");
        evaluate_layout_timelines(&assets.read_bytes(&path).unwrap(), state, placed).initial
    };
    let lantern = timeline(545, 0, true);
    assert_eq!(lantern.light_active.get(&17), Some(&false));
    assert!(lantern.emissive_off.contains(&11));
    assert_eq!(timeline(545, 2, true).light_active.get(&17), Some(&true));
    assert!(timeline(545, 0, false).light_active.is_empty());
    for model in [1263, 1264] {
        assert!(timeline(model, 0, true).vfx_active.values().any(|&v| v));
    }
    // The initial housing switch overlay must preserve the fireplace and pendant defaults.
    for model in [72, 73, 1157, 1304, 1094] {
        let placed = timeline(model, 0, true);
        let authored = timeline(model, 0, false);
        assert_eq!(placed.vfx_active, authored.vfx_active, "model {model}");
        assert_eq!(placed.light_active, authored.light_active, "model {model}");
        assert_eq!(placed.visibility, authored.visibility, "model {model}");
    }
    for catalog in [1153u16, 10] {
        let scene = crate::housing_scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        assert!(
            scene.vfx_instances.iter().all(|v| !v.visible),
            "catalog {catalog} initially emitted VFX"
        );
    }
    let housing = crate::housing_assets::HousingAssetTables::load(&assets).unwrap();
    for model in [72, 73, 1157, 1304, 1094] {
        let catalog = housing
            .furniture
            .iter()
            .find_map(|(&id, entry)| (entry.model_key == model).then_some(id))
            .unwrap_or_else(|| panic!("no housing catalog entry for model {model}"));
        let scene = crate::housing_scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        assert!(
            scene.point_lights.iter().any(|light| light.visible)
                || scene.vfx_instances.iter().any(|v| v.visible),
            "catalog {catalog} lost its authored light or fire"
        );
    }
}

#[test]
fn switch_spec_dedup_c082_and_c059_triggers_drive_vfx() {
    use crate::assets::avfx::parse_avfx;
    use crate::catalog::sgb_scan::detect_sgb_switch_spec;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();

    for model in [10u16, 285, 1026] {
        let path = format!("bgcommon/hou/indoor/general/{model:04}/asset/fun_b0_m{model:04}.sgb");
        let spec = detect_sgb_switch_spec(&assets.read_bytes(&path).unwrap());
        assert_eq!(
            spec.alt_count, 1,
            "model {model} should collapse 2-slot switch to 1 binary toggle: {spec:?}"
        );
        assert_eq!(
            spec.primary_alt_state(),
            2,
            "model {model} primary alt state should be 2: {spec:?}"
        );
    }

    let out_on_a_limb = detect_sgb_switch_spec(
        &assets
            .read_bytes("bgcommon/hou/indoor/general/0707/asset/fun_b0_m0707.sgb")
            .unwrap(),
    );
    assert_eq!(out_on_a_limb.alt_slice(), &[1, 3, 5, 7, 9]);

    let sentinel = detect_sgb_switch_spec(
        &assets
            .read_bytes("bgcommon/hou/outdoor/general/0074/asset/gar_b0_m0074.sgb")
            .unwrap(),
    );
    assert_eq!(sentinel.alt_slice(), &[1, 2, 3]);

    for catalog in [10u16, 285] {
        let off_scene = crate::housing_scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        assert!(
            off_scene.vfx_instances.iter().all(|v| !v.visible),
            "catalog {catalog} should keep VFX off at sgb_state=0"
        );
        let on_scene = crate::housing_scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions {
                sgb_state: 2,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            on_scene.vfx_instances.iter().any(|v| v.visible),
            "catalog {catalog} should activate visible VFX at sgb_state=2"
        );
    }

    // Queen's Rest (cat=1127) toggles igene_1026cu.avfx via C082 subId 6 (off) <-> 5 (on).
    let queens_off = crate::housing_scene::build_table_only(
        &mut assets,
        Some(1127),
        0,
        &TableCustomOptions::default(),
    )
    .unwrap();
    assert!(
        !queens_off
            .vfx_instances
            .iter()
            .any(|v| v.visible && v.asset_path.contains("igene_1026cu")),
        "Queen's Rest should keep igene_1026cu off at sgb_state=0"
    );
    let queens_on = crate::housing_scene::build_table_only(
        &mut assets,
        Some(1127),
        0,
        &TableCustomOptions {
            sgb_state: 2,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        queens_on
            .vfx_instances
            .iter()
            .any(|v| v.visible && v.asset_path.contains("igene_1026cu")),
        "Queen's Rest should activate igene_1026cu via C082 at sgb_state=2"
    );

    let monitor = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1604_c1.avfx")
            .unwrap(),
    );
    assert!(
        !monitor.particles_for_trigger(Some(2)).is_empty(),
        "Everkeep Monitor trigger 2 (ON) must select particles"
    );
    assert!(
        monitor.particles_for_trigger(Some(3)).is_empty(),
        "Everkeep Monitor trigger 3 (OFF/kill) must select zero particles"
    );
    let lamp = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0112_o.avfx")
            .unwrap(),
    );
    assert!(
        !lamp.particles_for_trigger(Some(2)).is_empty(),
        "Tonberry Lamp trigger 2 (ON) must select particles"
    );
}

#[test]
fn switch_polarity_classification_matches_retail_sgbs() {
    use crate::catalog::sgb_scan::detect_sgb_switch_spec;
    use crate::catalog::types::SwitchPolarity;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();

    let check =
        |assets: &mut GameAssets, path: &str, expected_alt: u8, expected: SwitchPolarity| {
            let spec = detect_sgb_switch_spec(&assets.read_bytes(path).unwrap());
            assert_eq!(spec.alt_count, 1, "{path}: {spec:?}");
            assert_eq!(spec.primary_alt_state(), expected_alt, "{path}: {spec:?}");
            assert_eq!(spec.polarity, expected, "{path}: {spec:?}");
        };

    for m in [1397u16, 1604, 1419, 1547] {
        let p = format!("bgcommon/hou/indoor/general/{m:04}/asset/fun_b0_m{m:04}.sgb");
        check(&mut assets, &p, 2, SwitchPolarity::OnToOff);
    }
    for m in [285u16, 10, 1026, 301, 370] {
        let p = format!("bgcommon/hou/indoor/general/{m:04}/asset/fun_b0_m{m:04}.sgb");
        check(&mut assets, &p, 2, SwitchPolarity::OffToOn);
    }
    check(
        &mut assets,
        "bgcommon/hou/outdoor/general/0142/asset/gar_b0_m0142.sgb",
        2,
        SwitchPolarity::Toggle,
    );
    for m in [1430u16, 271] {
        let p = format!("bgcommon/hou/indoor/general/{m:04}/asset/fun_b0_m{m:04}.sgb");
        check(&mut assets, &p, 2, SwitchPolarity::Toggle);
    }
    for m in [84u16, 146, 207] {
        let p = format!("bgcommon/hou/indoor/general/{m:04}/asset/fun_b0_m{m:04}.sgb");
        check(&mut assets, &p, 1, SwitchPolarity::OnToOff);
    }
}

#[test]
fn sm2_lamps_c104_monitors_and_holodisplay_toggle_scenes_properly() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let build = |assets: &mut GameAssets, catalog: u16, sgb_state: u8| {
        crate::housing_scene::build_table_only(
            assets,
            Some(catalog),
            0,
            &TableCustomOptions {
                sgb_state,
                ..Default::default()
            },
        )
        .unwrap()
    };

    // Glade Lantern (cat=84, sm=2): default=0 lit -> state=1 unlit
    let glade_on = build(&mut assets, 84, 0);
    assert!(glade_on.point_lights.iter().any(|l| l.visible));
    assert!(glade_on.draw_items.iter().any(|d| d.emissive_enabled));
    let glade_off = build(&mut assets, 84, 1);
    assert!(glade_off.point_lights.iter().all(|l| !l.visible));
    assert!(glade_off.draw_items.iter().all(|d| !d.emissive_enabled));

    // Origenics Monitor Desk (cat=1549): C104 swaps screen meshes a/b (ON) <-> c (OFF)
    let desk_on = build(&mut assets, 1549, 0);
    assert!(
        desk_on
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("1419a"))
    );
    assert!(
        !desk_on
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("1419c"))
    );
    let desk_off = build(&mut assets, 1549, 2);
    assert!(
        !desk_off
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("1419a"))
    );
    assert!(
        desk_off
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("1419c"))
    );

    // Gourmet Lunch (cat=249): C104(0) + C140 hide meal mesh and steam VFX on state=2
    let lunch_full = build(&mut assets, 249, 0);
    assert!(
        lunch_full
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("0249a"))
    );
    assert!(lunch_full.vfx_instances.iter().any(|v| v.visible));
    let lunch_empty = build(&mut assets, 249, 2);
    assert!(
        !lunch_empty
            .draw_items
            .iter()
            .any(|d| d.visible && d.mdl_path.contains("0249a"))
    );
    assert!(lunch_empty.vfx_instances.iter().all(|v| !v.visible));

    // Holodisplay (cat=1534): default=0 ON -> state=2 OFF
    let holo_on = build(&mut assets, 1534, 0);
    assert!(holo_on.vfx_instances.iter().any(|v| v.visible));
    assert!(holo_on.draw_items.iter().any(|d| d.emissive_enabled));
    let holo_off = build(&mut assets, 1534, 2);
    assert!(holo_off.vfx_instances.iter().all(|v| !v.visible));
    assert!(holo_off.draw_items.iter().all(|d| !d.emissive_enabled));
}

#[test]
fn retail_door_controllers_and_timeline_doors_open_cleanly() {
    use crate::assets::exd_fast::ExhLang;
    use crate::catalog::HousingCatalog;
    use crate::catalog::sgb_scan::detect_sgb_switch_spec;
    use crate::catalog::types::SwitchPolarity;
    use crate::game_path::open_fast_sqpack;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let fast = open_fast_sqpack(dir).unwrap();
    let catalog = HousingCatalog::build_from_sqpack(&fast, Some(ExhLang::En)).unwrap();

    let find_by_item = |item_id: u32| {
        catalog
            .furniture
            .iter()
            .find(|e| e.item_id == item_id)
            .unwrap_or_else(|| panic!("missing retail door item {item_id}"))
    };

    // Structural Type 1 detection works directly from SGB bytes (both indoor & outdoor).
    for item_id in [
        20739u32, // Paper Partition (sliding)
        9732,     // Oriental Partition (sliding)
        48135,    // Minimalist Partition Door (hinged single)
        37361,    // Swinging-door Counter (hinged double)
        37363,    // Trick Bookshelf Partition (hinged double)
        37401,    // Garden Gate (outdoor hinged double)
    ] {
        let entry = find_by_item(item_id);
        let raw_spec = detect_sgb_switch_spec(&assets.read_bytes(&entry.sgb_path()).unwrap());
        assert_eq!(raw_spec.alt_count, 1, "door item {item_id}: {raw_spec:?}");
        assert_eq!(raw_spec.primary_alt_state(), 1, "door item {item_id}");
        assert_eq!(
            raw_spec.polarity,
            SwitchPolarity::ClosedToOpen,
            "door item {item_id}"
        );
        assert_eq!(
            entry.sgb_switch, raw_spec,
            "catalog spec mismatch for {item_id}"
        );
    }

    // Timeline-driven doors are classified ClosedToOpen with alt_state=2; non-door Toggle stays Toggle.
    for item_id in [38579u32, 30404] {
        let entry = find_by_item(item_id);
        assert_eq!(entry.sgb_switch.alt_count, 1, "timeline door {item_id}");
        assert_eq!(
            entry.sgb_switch.primary_alt_state(),
            2,
            "timeline door {item_id}"
        );
        assert_eq!(entry.sgb_switch.polarity, SwitchPolarity::ClosedToOpen);
    }
    for m in [271u16, 1430] {
        let non_door = catalog
            .furniture
            .iter()
            .find(|e| e.model_key == m)
            .expect("non-door toggle model");
        assert_eq!(non_door.sgb_switch.polarity, SwitchPolarity::Toggle);
    }

    let build_pair = |assets: &mut GameAssets, item_id: u32, open_state: u8| {
        let cat_id = find_by_item(item_id).catalog_id;
        let closed = crate::housing_scene::build_table_only(
            assets,
            Some(cat_id),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        let open = crate::housing_scene::build_table_only(
            assets,
            Some(cat_id),
            0,
            &TableCustomOptions {
                sgb_state: open_state,
                ..Default::default()
            },
        )
        .unwrap();
        (closed, open)
    };

    let motion_stats = |closed: &crate::scene::Scene, open: &crate::scene::Scene| {
        let mut max_pos = 0.0f32;
        let mut max_rot = 0.0f32;
        let mut fixed_count = 0usize;
        assert_eq!(closed.draw_items.len(), open.draw_items.len());
        for (c, o) in closed.draw_items.iter().zip(open.draw_items.iter()) {
            let (cs, cr, ct) = c.world.to_scale_rotation_translation();
            let (os, or, ot) = o.world.to_scale_rotation_translation();
            let _ = (cs, os);
            let dp = (ot - ct).length();
            let dr = cr.angle_between(or);
            max_pos = max_pos.max(dp);
            max_rot = max_rot.max(dr);
            if dp < 1e-4 && dr < 1e-4 {
                fixed_count += 1;
            }
        }
        (max_pos, max_rot, fixed_count)
    };

    // Hinged single door (Minimalist Partition Door) & hinged double doors (Swinging-door Counter, Trick Bookshelf)
    for item_id in [48135u32, 37361, 37363] {
        let (closed, open) = build_pair(&mut assets, item_id, 1);
        let (_, max_rot, fixed_count) = motion_stats(&closed, &open);
        assert!(
            max_rot > 1.0,
            "door {item_id} leaf should rotate open (max_rot={max_rot})"
        );
        assert!(
            fixed_count >= 1,
            "door {item_id} frame should remain stationary"
        );
    }

    // Sliding door (Paper Partition, 1.75 m local X slide)
    let (paper_c, paper_o) = build_pair(&mut assets, 20739, 1);
    let (paper_dp, _, paper_fixed) = motion_stats(&paper_c, &paper_o);
    assert!(
        (paper_dp - 1.75).abs() < 0.02,
        "Paper Partition should slide ~1.75 m, got {paper_dp}"
    );
    assert!(
        paper_fixed >= 1,
        "Paper Partition frame must stay stationary"
    );

    // Timeline TMFC door (Gaol Partition Door, -120 deg = 2.094 rad hold-end open pose at t=0)
    let (gaol_c, gaol_o) = build_pair(&mut assets, 38579, 2);
    let (_, gaol_rot, gaol_fixed) = motion_stats(&gaol_c, &gaol_o);
    assert!(
        (gaol_rot - 120.0f32.to_radians()).abs() < 0.05,
        "Gaol Partition Door should rotate ~120 deg when open, got {gaol_rot}"
    );
    assert!(
        gaol_fixed >= 1,
        "Gaol Partition Door frame must stay stationary"
    );

    // Timeline visibility-swap door (Factory Automatic Door)
    let (fac_c, fac_o) = build_pair(&mut assets, 30404, 2);
    let visible_paths = |scene: &crate::scene::Scene| -> std::collections::BTreeSet<String> {
        scene
            .draw_items
            .iter()
            .filter(|d| d.visible)
            .map(|d| d.mdl_path.clone())
            .collect()
    };
    let closed_paths = visible_paths(&fac_c);
    let open_paths = visible_paths(&fac_o);
    assert!(
        closed_paths.difference(&open_paths).next().is_some()
            && open_paths.difference(&closed_paths).next().is_some(),
        "Factory Automatic Door should swap open/closed meshes: closed={closed_paths:?} open={open_paths:?}"
    );
}
