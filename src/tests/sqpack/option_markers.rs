use anyhow::Result;
use glam::{Mat4, Vec3};
use physis::layer::LayerEntryData;
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};

use crate::assets::GameAssets;
use crate::editor::document::PresetDocument;
use crate::editor::scene_adapter::SceneInput;
use crate::housing_scene::exterior::extract_sgb_option_marker_transform;
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind as Part, ExteriorSurroundings, FixtureSlot, HouseSize,
    HousingDistrict, ZoneScope,
};
use crate::tests::fixtures::game_dir;

#[test]
fn stage4_real_wall_and_roof_markers_survive_and_place_both_decorations() -> Result<()> {
    // This installation-backed test belongs to the full SqPack contract.
    let mut assets = GameAssets::open(game_dir())?;
    let wall_path = "bgcommon/hou/dyna/com/l_wal/0014/asset/com_l_wal0014.sgb";
    let roof_path = "bgcommon/hou/dyna/com/l_rof/0001/asset/com_l_rof0001.sgb";
    let mut markers = Vec::new();
    for (path, pos, scale) in [
        (wall_path, [0.0, 6.0, 11.0], 1.0),
        (roof_path, [0.0, 21.75, 7.25], 1.5),
    ] {
        let bytes = assets.read_bytes(path)?;
        let parsed = Sgb::from_existing(Platform::Win32, &bytes).unwrap();
        let real = parsed
            .sections
            .iter()
            .flat_map(|s| &s.layer_groups)
            .flat_map(|g| &g.layers)
            .flat_map(|l| &l.objects)
            .find(|o| matches!(o.data, LayerEntryData::TargetMarker(_)))
            .unwrap();
        assert_eq!(real.transform.translation, pos);
        assert_eq!(real.transform.scale, [scale; 3]);
        let marker = extract_sgb_option_marker_transform(&bytes).unwrap();
        let expected = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            glam::Quat::IDENTITY,
            pos.into(),
        );
        assert!(marker.abs_diff_eq(expected, 1e-4));
        markers.push(expected);
    }
    let mut input = SceneInput::from_preset(&PresetDocument::default());
    input.size = HouseSize::Large;
    input.scope = ZoneScope::Exterior;
    input.territory_id = HousingDistrict::Mist.ward_territory_id();
    input.exterior_surroundings = ExteriorSurroundings::FlatStudio;
    input.exterior_entrance = ExteriorEntrance::FrontCenter;
    input.exterior.walls_id = 3677;
    input.exterior.above_door_banner_id = 2082;
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)?;
    input.exterior.roof_id = *housing
        .exterior_fixtures
        .iter()
        .find(|(_, r)| r.path == roof_path)
        .expect("installed roof")
        .0;
    input.exterior.roof_fixture_id = *housing
        .exterior_fixtures
        .iter()
        .filter(|(_, r)| r.category == Part::RoofDecor.exd_category() && assets.exists(&r.path))
        .min_by_key(|(id, _)| **id)
        .expect("installed roof decoration")
        .0;
    let scene = crate::housing_scene::build_from_input(&mut assets, &input)?;
    let mounts = crate::housing_scene::fixture_mounts(&scene);
    let mount = |kind| {
        mounts
            .iter()
            .find(|m| m.slot == FixtureSlot::Exterior(kind))
            .unwrap()
            .world
    };
    assert!(mount(Part::Signboard).abs_diff_eq(mount(Part::Wall) * markers[0], 1e-4));
    assert!(mount(Part::RoofDecor).abs_diff_eq(mount(Part::Roof) * markers[1], 1e-4));
    println!(
        "Signboard {:?}, RoofDecor {:?}",
        mount(Part::Signboard).w_axis.truncate(),
        mount(Part::RoofDecor).w_axis.truncate()
    );
    Ok(())
}
