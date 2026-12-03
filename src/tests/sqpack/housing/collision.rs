use super::helpers::{flat_studio_input, open_retail_assets, ward_scene_input};
use crate::housing_scene::InteriorOverrides;

#[test]
fn retail_758_pile_limit_sheet_and_shell_pcb_collision() {
    use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_TABLETOP, PCB_MAT_WALL};
    use crate::catalog::HousingCatalog;
    use crate::housing_scene::ids::ZoneScope;
    use glam::Vec3;

    let mut assets = open_retail_assets();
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

    let mut assets = open_retail_assets();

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
        let input = flat_studio_input(tid, ZoneScope::Interior, size);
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
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision, resolve_forced_shell_snap,
    };
    use crate::housing_scene::ids::{HouseSize, ZoneScope};
    use glam::Vec3;

    let mut assets = open_retail_assets();
    for (size, tid) in [(HouseSize::Medium, 283u16), (HouseSize::Large, 344u16)] {
        let scene = crate::housing_scene::build_from_input(
            &mut assets,
            &flat_studio_input(tid, ZoneScope::Interior, size),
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

    let mut assets = open_retail_assets();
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
fn sqpack_all_ward_plots_have_server_map_range_and_shirogane_p1_matches_retail_probe() {
    use crate::catalog::types::PlacementCategory;
    use crate::editor::shell_collision::{
        ShellCollisionCheckInput, ShellCollisionReason, ShellCollisionStatus,
        check_shell_fixture_collision,
    };
    use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
    use crate::housing_scene::ward_terrain::{extract_ward_plots_from_lgb, load_plot_map_range};
    use crate::scene::load_territory_lgb_bytes;
    use glam::Vec3;

    let mut assets = open_retail_assets();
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
        &ward_scene_input(HousingDistrict::Shirogane, 1, HouseSize::Medium),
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
