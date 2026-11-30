use std::collections::HashMap;

use anyhow::Result;
use glam::{Mat4, Vec3};
use physis::layer::LayerEntryData;

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipTable;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::editor::scene_adapter::SceneInput;
use crate::housing_scene::FixtureMount;
use crate::housing_scene::ids::{
    ExteriorSurroundings, FixtureSlot, HouseSize, HousingDistrict, SceneOwner, ZoneScope,
};
use crate::tests::fixtures::game_dir;

fn interior(territory: u16) -> PresetDocument {
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(territory);
    doc
}

#[test]
fn stage3_low_furniture_keeps_its_lights_and_vfx_in_full_builds() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut doc = interior(342);
    let expected = [(766, 1, 1), (1194, 1, 0), (111, 0, 1)];
    for (catalog_id, _, _) in expected {
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id,
            ..Default::default()
        });
    }
    for y in [0.0, -20.0, 0.0] {
        for o in &mut doc.interior.furniture {
            o.transform.pos[1] = y;
        }
        let scene =
            crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
        for (o, (catalog_id, lights, vfx)) in doc.interior.furniture.iter().zip(expected) {
            let owner = SceneOwner::Placed(o.id).to_owner_tag();
            let counts = (
                scene
                    .point_lights
                    .iter()
                    .filter(|l| l.owner == owner)
                    .count(),
                scene
                    .vfx_instances
                    .iter()
                    .filter(|v| v.owner == owner)
                    .count(),
            );
            assert_eq!(counts, (lights, vfx), "catalog={catalog_id} Y={y}");
        }
    }
    Ok(())
}

#[test]
fn stage3_low_fixture_mount_and_invalid_matrix_are_independent() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)?;
    let slot = FixtureSlot::GroundChandelier;
    let mount = FixtureMount {
        slot,
        world: Mat4::IDENTITY,
        default_sgb: housing.furniture[&766].sgb_path(),
        is_chandelier: true,
        is_door_back: false,
        layer_name: "fixture".into(),
        layout_instance_id: None,
        member_overrides: None,
    };
    let clips = LightClipTable::default();
    let mut cache = HashMap::new();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut bad = mount.clone();
        bad.world.x_axis.x = value;
        let low = FixtureMount {
            world: Mat4::from_translation(Vec3::Y * -20.0),
            ..mount.clone()
        };
        let scene = crate::housing_scene::build_fixture_mounts(
            &mut assets,
            &housing,
            &clips,
            &mut cache,
            crate::housing_scene::FixtureMountRequest {
                slot,
                fixture_id: 0,
                stain: 0,
                mounts: &[bad, low],
            },
        )?;
        assert_eq!(
            (scene.point_lights.len(), scene.vfx_instances.len()),
            (1, 1)
        );
        assert!(
            scene
                .point_lights
                .iter()
                .all(|l| l.world.is_finite() && l.position.y < -12.0)
        );
        assert!(
            scene
                .vfx_instances
                .iter()
                .all(|v| v.world.is_finite() && v.position.y < -12.0)
        );
    }
    Ok(())
}

#[test]
fn stage3_indoor_capture_room_and_ordinary_bg018_doors_have_distinct_sources() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    for territory in [283, 284, 1250, 1251] {
        let (_, _, _, lgb) = crate::scene::load_territory_lgb_bytes(&mut assets, territory)?;
        let layer = lgb
            .chunks
            .iter()
            .flat_map(|c| &c.layers)
            .find(|l| l.header.name.value == "BG_018")
            .expect("retail fixture");
        let is_capture = layer.objects.iter().any(|o| matches!(&o.data,
            LayerEntryData::BgPart(bg) if bg.asset_path.value == "bgcommon/hou/common/envroom/bgparts/env_room.mdl"));
        assert_eq!(is_capture, matches!(territory, 284 | 1251));
        let scene = crate::housing_scene::build_from_input(
            &mut assets,
            &SceneInput::from_preset(&interior(territory)),
        )?;
        println!(
            "indoor={territory} draws={} lights={} vfx={} BG_018_doors={}",
            scene.draw_items.len(),
            scene.point_lights.len(),
            scene.vfx_instances.len(),
            scene
                .draw_items
                .iter()
                .filter(|m| m.tag.starts_with("BG_018") && m.mdl_path.ends_with("_p_dor0001.mdl"))
                .count()
        );
        if is_capture {
            let location = layer
                .objects
                .iter()
                .find(|o| matches!(o.data, LayerEntryData::EnvLocation(_)))
                .unwrap();
            assert!(
                scene
                    .env
                    .env_locations
                    .iter()
                    .any(|env| env.instance_id == location.instance_id
                        && !env.env_map_path.is_empty())
            );
            let source = layer
                .objects
                .iter()
                .find(|o| matches!(o.data, LayerEntryData::Light(_)))
                .unwrap();
            let pos = Vec3::from(source.transform.translation);
            assert!(
                scene
                    .point_lights
                    .iter()
                    .all(|l| l.owner != crate::scene::OwnerTag::WORLD
                        || l.position.distance_squared(pos) > 1e-6)
            );
            assert!(
                scene
                    .draw_items
                    .iter()
                    .all(|m| !m.mdl_path.ends_with("/env_room.mdl"))
            );
        } else {
            let is_door = |s: &str| s.contains("door");
            assert!(layer.objects.iter().any(|o| matches!(&o.data, LayerEntryData::SharedGroup(s) if is_door(&s.asset_path.value))));
            assert!(
                scene
                    .draw_items
                    .iter()
                    .any(|m| m.tag.starts_with("BG_018") && m.mdl_path.ends_with("_p_dor0001.mdl")),
                "normal door lost in {territory}"
            );
        }
    }
    Ok(())
}

#[test]
fn stage3_capture_provenance_keeps_mixed_and_non_indoor_siblings() -> Result<()> {
    use crate::scene::capture_room::{EffectLayout, capture_room_members};
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let (_, _, _, lgb) = crate::scene::load_territory_lgb_bytes(&mut assets, 1251)?;
    let mut layer = lgb
        .chunks
        .into_iter()
        .flat_map(|c| c.layers)
        .find(|layer| layer.header.name.value == "BG_018")
        .unwrap();
    let fixture_light = layer
        .objects
        .iter()
        .find(|o| matches!(o.data, LayerEntryData::Light(_)))
        .unwrap()
        .clone();
    let fixture_mesh = layer
        .objects
        .iter()
        .find(|o| matches!(o.data, LayerEntryData::BgPart(_)))
        .unwrap()
        .instance_id;
    // Same transform and light settings: an unrelated sibling must remain in a mixed layer.
    let mut ordinary_light = fixture_light.clone();
    ordinary_light.instance_id = 423;
    layer.objects.push(ordinary_light);
    let (_, _, _, door_lgb) = crate::scene::load_territory_lgb_bytes(&mut assets, 1250)?;
    let door = door_lgb
        .chunks
        .iter()
        .flat_map(|c| &c.layers)
        .find(|x| x.header.name.value == "BG_018")
        .unwrap()
        .objects[0]
        .clone();
    layer.objects.push(door.clone());
    let hidden = capture_room_members(&layer, EffectLayout::IndoorTerritory);
    assert!(hidden.contains(&fixture_mesh) && hidden.contains(&fixture_light.instance_id));
    assert!(!hidden.contains(&423) && !hidden.contains(&door.instance_id));
    // Ward SGBs traverse the same layer parser as interior SGBs.
    assert!(capture_room_members(&layer, EffectLayout::Ordinary).is_empty());
    layer.objects.retain(|o| o.instance_id != fixture_mesh);
    assert!(capture_room_members(&layer, EffectLayout::IndoorTerritory).is_empty());
    Ok(())
}

#[test]
fn stage3_capture_members_match_all_installed_housing_layouts() -> Result<()> {
    use crate::scene::capture_room::{EffectLayout, capture_room_members};
    use std::collections::HashSet;
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut distinct = HashSet::new();
    for territory in [
        282, 283, 284, 342, 343, 344, 345, 346, 347, 649, 650, 651, 980, 981, 982, 1249, 1250,
        1251, 1374, 1375, 1376, 608, 609, 610, 655, 999, 384, 385, 386, 652, 983,
    ] {
        let (_, _, _, lgb) = crate::scene::load_territory_lgb_bytes(&mut assets, territory)?;
        let mut found = 0;
        for layer in lgb.chunks.iter().flat_map(|chunk| &chunk.layers) {
            let ids = capture_room_members(layer, EffectLayout::IndoorTerritory);
            if ids.is_empty() {
                continue;
            }
            found += 1;
            let mut expected = layer
                .objects
                .iter()
                .filter(|o| matches!(o.data, LayerEntryData::BgPart(_) | LayerEntryData::Light(_)))
                .map(|o| o.instance_id)
                .collect::<Vec<_>>();
            let mut actual = ids;
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(expected.len(), 2);
            assert_eq!(actual, expected, "territory {territory}");
            distinct.insert(expected);
        }
        assert_eq!(found, 1, "territory {territory}");
    }
    assert_eq!(
        distinct.len(),
        26,
        "apartments and FC rooms share their district layout"
    );
    Ok(())
}

#[test]
fn stage3_ward_shell_keeps_ordinary_low_effects() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut counts = Vec::new();
    for (district, plot_number, size) in [
        (HousingDistrict::Mist, 1, HouseSize::Medium),
        (HousingDistrict::Mist, 31, HouseSize::Medium),
        (HousingDistrict::LavenderBeds, 3, HouseSize::Large),
        (HousingDistrict::Goblet, 5, HouseSize::Large),
        (HousingDistrict::Shirogane, 7, HouseSize::Large),
        (HousingDistrict::Empyreum, 60, HouseSize::Large),
    ] {
        let mut input = SceneInput::from_preset(&interior(district.ward_territory_id()));
        input.scope = ZoneScope::Exterior;
        input.size = size;
        input.is_single_room = false;
        input.exterior_surroundings = ExteriorSurroundings::Ward {
            district,
            plot_number,
        };
        let scene = crate::housing_scene::build_from_input(&mut assets, &input)?;
        let lights = scene
            .point_lights
            .iter()
            .filter(|l| l.owner == crate::scene::OwnerTag::WORLD)
            .collect::<Vec<_>>();
        let vfx = scene
            .vfx_instances
            .iter()
            .filter(|v| v.owner == crate::scene::OwnerTag::WORLD)
            .collect::<Vec<_>>();
        let low = (
            lights.iter().filter(|l| l.position.y < -12.0).count(),
            vfx.iter().filter(|v| v.position.y < -12.0).count(),
        );
        println!(
            "ward={district:?}/{plot_number} lights={} vfx={} low={low:?}",
            lights.len(),
            vfx.len()
        );
        counts.push(low);
    }
    assert!(counts[0].0 > 0 && counts[0].1 > 0);
    assert!(counts[1].0 > 0 && counts[1].1 > 0);
    assert!(counts[2].0 > 0 && counts[2].1 > 0);
    assert!(counts[3].0 > 0);
    assert!(counts[5].0 > 0 && counts[5].1 > 0);
    Ok(())
}
