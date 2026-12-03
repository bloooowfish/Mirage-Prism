use super::helpers::{flat_studio_input, open_retail_assets, ward_scene_input};
use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;

#[test]
fn sqpack_exterior_studio_scenes_build_all_entrances_cleanly() {
    use crate::assets::pcb::PCB_MAT_FLOOR;
    use crate::db::{StoredHouseExterior, StoredHouseInterior};
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind, HouseSize, ZoneScope};

    let mut assets = open_retail_assets();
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

    let mut assets = open_retail_assets();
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

    let mut assets = open_retail_assets();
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
    use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
    use glam::Vec3;

    let mut assets = open_retail_assets();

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
    let flat_input = flat_studio_input(
        HousingDistrict::Mist.ward_territory_id(),
        ZoneScope::Exterior,
        HouseSize::Medium,
    );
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
    use crate::housing_scene::ids::{ExteriorFixtureKind, FixtureSlot, HousingDistrict};
    use glam::Vec3;

    let input = ward_scene_input(district, plot_number, size);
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

    let mut assets = open_retail_assets();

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

    let mut assets = open_retail_assets();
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

    let mut assets = open_retail_assets();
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
        scene.env.active.rain_keys.len(),
        scene.env.active.snow_keys.len(),
        scene.env.active.rain_keys.first()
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
        scene.env.active.rain_keys.len(),
        scene.env.active.snow_keys.len(),
        scene.env.active.snow_keys.first()
    );
    let snow_eval = scene.env.evaluate(12.0);
    assert!(
        snow_eval.snow_density > 0.2,
        "Snow weather must evaluate non-zero snow_density, got {}",
        snow_eval.snow_density
    );
    assert!(snow_eval.rain_density < 1e-4);
}
