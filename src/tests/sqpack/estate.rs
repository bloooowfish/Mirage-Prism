use std::collections::BTreeSet;

use crate::assets::GameAssets;
use crate::housing_scene::InteriorOverrides;
use crate::tests::fixtures::game_dir;
use mirage_housing::test_fixtures::Fixture;

#[test]
fn estate_fixture_resolves_four_indoor_cases() {
    let db = Fixture::new();
    let mut assets = GameAssets::open(game_dir()).expect("open local SqPack");
    let mut build = |id| {
        crate::housing_scene::build_estate(
            &mut assets,
            Some(&db.0),
            id,
            false,
            None,
            &InteriorOverrides::default(),
            0,
        )
    };
    let house = build(1).unwrap();
    assert_eq!(house.territory_id, 1251);
    assert!(house.env.is_indoor_housing);
    let owners: BTreeSet<_> = house
        .draw_items
        .iter()
        .filter(|d| d.is_furniture)
        .map(|d| d.owner_furniture_id)
        .collect();
    assert_eq!(owners, BTreeSet::from([Some(0), Some(1)]));
    let apt = build(2).unwrap();
    assert_eq!(apt.territory_id, 609);
    assert!(apt.env.is_indoor_housing);
    assert!(!apt.draw_items.is_empty() && apt.draw_items.iter().all(|d| !d.is_furniture));
    let district_house = build(3).unwrap();
    assert_eq!(district_house.territory_id, 343);
    assert!(district_house.env.is_indoor_housing);
    assert!(
        build(4)
            .err()
            .unwrap()
            .to_string()
            .contains("integer overflow")
    );
}

#[test]
fn outdoor_territory_override_loads_ward_environment() {
    use crate::{
        assets::env::load_zone_environment, db::load_estate,
        housing_scene::resolve_estate_territory,
    };
    use physis::{Platform, ReadableFile, lgb::Lgb};
    let db = Fixture::new();
    let row = load_estate(&db.0, 2).unwrap().estate;
    let override_id = resolve_estate_territory(Some(340), Some(&row));
    let mut assets = GameAssets::open(game_dir()).unwrap();
    let bg = assets.territory_bg[&override_id].clone();
    let (folder, _) = bg.rsplit_once('/').unwrap();
    let lgb_bytes = assets.read_bytes(&format!("bg/{folder}/bg.lgb")).unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    assert!(!load_zone_environment(&mut assets, &bg, &lgb, &lgb_bytes).is_indoor_housing);
}
