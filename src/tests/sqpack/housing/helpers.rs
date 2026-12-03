use crate::assets::GameAssets;
use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::editor::scene_adapter::SceneInput;
use crate::housing_scene::InteriorOverrides;
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
};
use crate::scene::Scene;
use crate::tests::fixtures::{db_path, game_dir};

pub(super) fn open_retail_assets() -> GameAssets {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    GameAssets::open(dir).expect("open SqPack")
}

pub(super) fn open_retail_assets_and_db() -> (GameAssets, &'static std::path::Path) {
    let dir = game_dir();
    let db = db_path();
    assert!(
        dir.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        dir.display(),
        db.display()
    );
    (GameAssets::open(dir).expect("open GameAssets"), db)
}

pub(super) fn build_estate_34000003(assets: &mut GameAssets) -> Scene {
    crate::housing_scene::build_estate(
        assets,
        Some(db_path()),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("build estate 34000003 scene")
}

pub(super) fn flat_studio_input(
    territory_id: u16,
    scope: ZoneScope,
    size: HouseSize,
) -> SceneInput {
    SceneInput {
        territory_id,
        scope,
        size,
        is_single_room: scope == ZoneScope::Interior && size.is_single_room(),
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior::default(),
        exterior_entrance: ExteriorEntrance::FrontCenter,
        exterior_surroundings: ExteriorSurroundings::FlatStudio,
        objects: Vec::new(),
    }
}

pub(super) fn ward_scene_input(
    district: HousingDistrict,
    plot_number: u8,
    size: HouseSize,
) -> SceneInput {
    SceneInput {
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
    }
}
