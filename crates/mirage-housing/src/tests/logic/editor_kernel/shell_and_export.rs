use super::helpers::blank_session;
use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
use crate::editor::interchange::{
    NativeMprismCodec, PresetCodec, ShoppingItemKind, build_shopping_list,
    export_shopping_html_checklist, export_shopping_text_checklist, teamcraft_import_url,
};
use crate::editor::selection::SelectionMode;
use crate::editor::{BudgetPolicy, HARD_SAFETY_MAX_OBJECTS};
use crate::housing_scene::ids::{FixtureSlot, HouseSize, HousingDistrict, ZoneScope};

#[test]
fn set_interior_fixtures_diffs_stain_vs_style_vs_renovation_rebuild() {
    let mut session = blank_session(HouseSize::Large);

    // 1. Stain-only change on window & door -> Tier 1 SetFixtureStain
    let stain_only = StoredHouseInterior {
        window_stain: 14,
        door_stain: 27,
        ..StoredHouseInterior::default()
    };
    let d1 = session
        .set_interior_fixtures(stain_only.clone(), 10)
        .unwrap();
    assert_eq!(
        d1,
        vec![
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorWindow,
                stain: 14,
            },
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorDoor,
                stain: 27,
            },
        ]
    );

    // 2. Style changes (walls/floors/chandelier/window/door) -> Tier 3 SetFixtureStyle
    let style_change = StoredHouseInterior {
        window_style: 3,
        window_stain: 14,
        door_style: 5,
        door_stain: 33,
        ground_walls: 101,
        ground_floor: 202,
        ground_chandelier: 303,
        grand_chandelier: 404,
        ..stain_only
    };
    let d2 = session
        .set_interior_fixtures(style_change.clone(), 20)
        .unwrap();
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::InteriorWindow,
        fixture_id: 3,
        stain: 14,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::InteriorDoor,
        fixture_id: 5,
        stain: 33,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundWalls,
        fixture_id: 101,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundFloor,
        fixture_id: 202,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GroundChandelier,
        fixture_id: 303,
        stain: 0,
    }));
    assert!(d2.contains(&SceneDelta::SetFixtureStyle {
        slot: FixtureSlot::GrandChandelier,
        fixture_id: 404,
        stain: 0,
    }));
    assert!(
        !d2.iter()
            .any(|d| matches!(d, SceneDelta::SetFixtureStain { .. }))
    );

    // 3. Renovation change -> Tier 3 RebuildShell (supersedes per-slot fixture diffs)
    let reno_change = StoredHouseInterior {
        renovation_row_id: 18,
        top_walls: 555,
        ..style_change
    };
    let d3 = session.set_interior_fixtures(reno_change, 30).unwrap();
    assert_eq!(
        d3,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::RenovationChanged,
        }]
    );
}

#[test]
fn budget_policy_soft_warn_vs_enforce_limit() {
    let mut session = blank_session(HouseSize::Apartment);
    assert_eq!(session.budget_status(ZoneScope::Interior).limit, 150);

    for i in 0..135u64 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            catalog_id: (i as u16) + 1,
            ..PlacedObject::default()
        });
    }
    let st135 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st135.used, 135);
    assert!(st135.near_limit);
    assert!(!st135.over_limit);

    for _ in 135..150 {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    // EnforceLimit rejects 151st object.
    session.budget_policy = BudgetPolicy::EnforceLimit;
    assert!(
        session
            .spawn_object(1, 1, Transform3D::default(), 10)
            .is_err()
    );

    // SoftWarn allows 151st object and flags over_limit.
    session.budget_policy = BudgetPolicy::SoftWarn;
    session
        .spawn_object(1, 1, Transform3D::default(), 11)
        .unwrap();
    let st151 = session.budget_status(ZoneScope::Interior);
    assert_eq!(st151.used, 151);
    assert!(st151.over_limit);

    // Hard safety cap blocks even under SoftWarn.
    while session.document.interior.furniture.len() < HARD_SAFETY_MAX_OBJECTS {
        let id = session.document.allocate_object_id();
        session.document.interior.furniture.push(PlacedObject {
            id,
            ..PlacedObject::default()
        });
    }
    assert!(
        session
            .spawn_object(1, 1, Transform3D::default(), 12)
            .is_err()
    );
}

#[test]
fn native_codec_and_shopping_list_csv_markdown_export() {
    let mut doc = PresetDocument::new_blank(
        PresetId::new("shop-test").unwrap(),
        "Tea House".to_owned(),
        HouseSize::Small,
        HousingDistrict::Shirogane,
        1_700_000_000,
    );
    let items = [
        (10u16, 100u32, 0u8),
        (10, 100, 0),
        (10, 100, 5),
        (22, 220, 5),
    ];
    for (cat, item, stain) in items {
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id: cat,
            item_id: item,
            stain,
            ..PlacedObject::default()
        });
    }

    let codec = NativeMprismCodec;
    let encoded = codec.encode(&doc).unwrap();
    let decoded = codec.decode(&encoded).unwrap();
    assert_eq!(decoded, doc);
    assert!(
        codec
            .decode(r#"{"format":"bad","schema_version":1}"#)
            .is_err()
    );

    let list = build_shopping_list(&doc, ZoneScope::Interior, None);
    assert_eq!(list.items.len(), 3);
    assert_eq!(list.stains.get(&5), Some(&2));
    assert!(!list.stains.contains_key(&0));

    let resolve_item = |_kind: ShoppingItemKind, cat: u16, _item: u32| match cat {
        10 => "Partition, \"White\"".to_owned(),
        _ => "Tatami Mat".to_owned(),
    };
    let resolve_stain = |stain: u8| match stain {
        0 => "None".to_owned(),
        5 => "Snow White".to_owned(),
        _ => format!("Stain {stain}"),
    };

    let tc_url = teamcraft_import_url(&list, None).unwrap();
    assert!(tc_url.starts_with("https://ffxivteamcraft.com/import/"));

    let txt = export_shopping_text_checklist(&list, resolve_item, resolve_stain);
    assert!(txt.contains("Tea House — Shopping List (Interior)"));
    assert!(txt.contains("Partition, \"White\""));
    assert!(txt.contains("[Dyes]"));
    assert!(txt.contains("Snow White"));

    let html = export_shopping_html_checklist(&list, resolve_item, resolve_stain);
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("Partition, &quot;White&quot;"));
}

#[test]
fn exterior_entrance_variants_diff_and_part_path_rules() {
    use crate::editor::delta::diff_exterior_fixtures;
    use crate::housing_assets::resolve_exterior_part_sgb_variant;
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind};
    use std::collections::HashSet;

    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Small).len(),
        5
    );
    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Medium).len(),
        4
    );
    assert_eq!(
        ExteriorEntrance::variants_for_size(HouseSize::Large).len(),
        5
    );
    assert!(ExteriorEntrance::variants_for_size(HouseSize::Apartment).is_empty());
    assert!(ExteriorEntrance::variants_for_size(HouseSize::FcRoom).is_empty());

    let mut seen_sgbs = HashSet::new();
    for size in [HouseSize::Small, HouseSize::Medium, HouseSize::Large] {
        for &ent in ExteriorEntrance::variants_for_size(size) {
            let sgb = ent
                .representative_plot_sgb(size)
                .expect("valid plot SGB for S/M/L entrance");
            assert!(seen_sgbs.insert(sgb), "duplicate SGB {sgb}");
        }
    }
    assert_eq!(seen_sgbs.len(), 14);
    assert_eq!(
        ExteriorEntrance::LeftSideFront.clamp_for_size(HouseSize::Small),
        ExteriorEntrance::FrontCenter
    );
    assert_eq!(
        ExteriorEntrance::FrontFarRight.clamp_for_size(HouseSize::Large),
        ExteriorEntrance::FrontCenter
    );

    // Fence suffix a/b/c/d preservation + 2F balcony door _ca substitution
    let fence_a = "bg/ffxiv/sea_s1/hou/dyna/c_fnc/0001/asset/s1h0_f_fnc0001a.sgb";
    assert_eq!(
        resolve_exterior_part_sgb_variant(
            fence_a,
            ExteriorFixtureKind::Fence,
            "bgcommon/hou/dyna/com/c_fnc/0004/asset/com_f_fnc0004c.sgb"
        )
        .as_deref(),
        Some("bg/ffxiv/sea_s1/hou/dyna/c_fnc/0001/asset/s1h0_f_fnc0001c.sgb")
    );
    assert_eq!(
        resolve_exterior_part_sgb_variant(fence_a, ExteriorFixtureKind::Fence, fence_a),
        None
    );
    let door_co = "bgcommon/hou/dyna/s1h0/dor/0002/asset/s1h0_co_dor0002.sgb";
    assert_eq!(
        resolve_exterior_part_sgb_variant(
            door_co,
            ExteriorFixtureKind::Door,
            "bgcommon/hou/dyna/s1h0/dor/0001/asset/s1h0_ca_dor0001.sgb"
        )
        .as_deref(),
        Some("bgcommon/hou/dyna/s1h0/dor/0002/asset/s1h0_ca_dor0002.sgb")
    );

    // Exterior fixture diff & SetExteriorEntrance undo/redo
    let mut ext_old = StoredHouseExterior::default();
    let mut ext_new = StoredHouseExterior::default();
    ext_new.apply_united_parts([1, 2, 3, 4, 5, 6, 7, 8]);
    ext_new.roof_stain = 42;
    let diff = diff_exterior_fixtures(&ext_old, &ext_new);
    assert_eq!(diff.changed_styles.len(), 8);
    assert!(diff.changed_stains.is_empty());

    ext_old.apply_united_parts([1, 2, 3, 4, 5, 6, 7, 8]);
    let stain_only = diff_exterior_fixtures(&ext_old, &ext_new);
    assert!(stain_only.changed_styles.is_empty());
    assert_eq!(
        stain_only.changed_stains,
        vec![(FixtureSlot::Exterior(ExteriorFixtureKind::Roof), 42)]
    );

    let mut session = blank_session(HouseSize::Large);
    session.document.shell.active_scope = ZoneScope::Exterior;
    let d1 = session
        .set_exterior_entrance(ExteriorEntrance::LeftSideCenter, 50)
        .unwrap();
    assert!(matches!(
        d1.as_slice(),
        [SceneDelta::RebuildShell {
            reason: ShellRebuildReason::EntranceChanged
        }]
    ));
    assert_eq!(
        session.document.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::LeftSideCenter
    );
    let _ = session.undo().unwrap();
    assert_eq!(
        session.document.exterior.as_ref().unwrap().entrance,
        ExteriorEntrance::FrontCenter
    );
}

#[test]
fn reset_for_house_size_wipes_both_scopes_adapts_single_room_and_undo_restores() {
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorSurroundings};

    let mut session = blank_session(HouseSize::Large);
    let (in_id, _) = session
        .spawn_object(10, 1010, Transform3D::default(), 10)
        .unwrap();
    session.select(&[in_id], SelectionMode::Replace, true);
    session
        .group_selected("Indoor Group".to_owned(), 15)
        .unwrap();
    session
        .set_interior_fixtures(
            StoredHouseInterior {
                renovation_row_id: 5,
                ground_walls: 123,
                window_stain: 11,
                ..StoredHouseInterior::default()
            },
            20,
        )
        .unwrap();
    session.document.shell.renovation_row_id = 5;

    session.document.shell.active_scope = ZoneScope::Exterior;
    let (out_id, _) = session
        .spawn_object(20, 2020, Transform3D::default(), 30)
        .unwrap();
    session.select(&[out_id], SelectionMode::Replace, true);
    session.group_selected("Yard Group".to_owned(), 35).unwrap();
    session
        .set_exterior_fixtures(
            StoredHouseExterior {
                roof_id: 77,
                walls_stain: 24,
                ..StoredHouseExterior::default()
            },
            40,
        )
        .unwrap();
    session
        .set_exterior_entrance(ExteriorEntrance::LeftSideCenter, 45)
        .unwrap();
    session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 12,
            },
            50,
        )
        .unwrap();

    let before_large = session.document.clone();

    // Large -> Small wipes both interior and exterior furniture, groups, and fixtures.
    let deltas = session
        .reset_for_house_size(HouseSize::Small, HousingDistrict::Shirogane, 60)
        .unwrap();
    assert_eq!(
        deltas,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged,
        }]
    );
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert_eq!(session.document.shell.district, HousingDistrict::Shirogane);
    assert_eq!(session.document.shell.renovation_row_id, 0);
    assert!(session.document.interior.furniture.is_empty());
    assert!(session.document.interior.groups.is_empty());
    assert_eq!(
        session.document.interior.fixtures,
        StoredHouseInterior::default()
    );
    let ext = session
        .document
        .exterior
        .as_ref()
        .expect("Small keeps exterior");
    assert!(ext.furniture.is_empty());
    assert!(ext.groups.is_empty());
    assert_eq!(ext.fixtures, StoredHouseExterior::default());
    assert_eq!(ext.entrance, ExteriorEntrance::FrontCenter);
    assert_eq!(ext.surroundings, ExteriorSurroundings::MeadowStudio);
    assert!(session.selection.is_empty());

    // Undo restores BOTH interior and exterior completely.
    let undo_deltas = session.undo().unwrap();
    assert_eq!(
        undo_deltas,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged,
        }]
    );
    assert_eq!(session.document, before_large);

    // Redo re-applies the Small wipe.
    session.redo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert!(session.document.interior.furniture.is_empty());

    // Small (Exterior) -> Apartment adapts to single-room Interior and clears exterior.
    session
        .reset_for_house_size(HouseSize::Apartment, HousingDistrict::LavenderBeds, 70)
        .unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Apartment);
    assert_eq!(session.document.shell.active_scope, ZoneScope::Interior);
    assert!(session.document.exterior.is_none());

    // Apartment -> FcRoom stays single-room, then FcRoom -> Medium recreates exterior.
    session
        .reset_for_house_size(HouseSize::FcRoom, HousingDistrict::Goblet, 80)
        .unwrap();
    assert!(session.document.exterior.is_none());
    session
        .reset_for_house_size(HouseSize::Medium, HousingDistrict::Empyreum, 90)
        .unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Medium);
    assert!(session.document.exterior.is_some());

    // Undo back from Medium -> FcRoom -> Apartment -> Small -> Large restores original document.
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::FcRoom);
    assert!(session.document.exterior.is_none());
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Apartment);
    session.undo().unwrap();
    assert_eq!(session.document.shell.size, HouseSize::Small);
    assert!(session.document.exterior.is_some());
    session.undo().unwrap();
    assert_eq!(session.document, before_large);
}

#[test]
fn set_exterior_surroundings_emits_rebuild_clamps_plot_and_roundtrips_undo_redo() {
    use crate::housing_scene::ids::ExteriorSurroundings;

    let mut session = blank_session(HouseSize::Large);
    session.document.shell.active_scope = ZoneScope::Exterior;

    let d1 = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 99,
            },
            10,
        )
        .unwrap();
    assert_eq!(
        d1,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );

    // Identical surroundings emits no rebuild delta.
    let d_noop = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Shirogane,
                plot_number: 60,
            },
            20,
        )
        .unwrap();
    assert!(d_noop.is_empty());

    // Plot 0 clamps to 1.
    let d2 = session
        .set_exterior_surroundings(
            ExteriorSurroundings::Ward {
                district: HousingDistrict::Mist,
                plot_number: 0,
            },
            30,
        )
        .unwrap();
    assert_eq!(
        d2,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Mist,
            plot_number: 1,
        }
    );

    // Undo / Redo round-trip.
    let d_undo = session.undo().unwrap();
    assert_eq!(
        d_undo,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::MeadowStudio
    );
    let d_redo = session.redo().unwrap();
    assert_eq!(
        d_redo,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    );
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::Ward {
            district: HousingDistrict::Shirogane,
            plot_number: 60,
        }
    );

    // In Interior scope, updating exterior surroundings mutates state without rebuilding interior shell.
    session.document.shell.active_scope = ZoneScope::Interior;
    let d_in = session
        .set_exterior_surroundings(ExteriorSurroundings::FlatStudio, 40)
        .unwrap();
    assert!(d_in.is_empty());
    assert_eq!(
        session.document.exterior.as_ref().unwrap().surroundings,
        ExteriorSurroundings::FlatStudio
    );
}
