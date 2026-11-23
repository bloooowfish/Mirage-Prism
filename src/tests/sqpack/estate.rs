use std::collections::BTreeSet;
use std::path::Path;

use crate::assets::GameAssets;
use crate::scene::{InteriorOverrides, Scene};
use crate::tests::{GAME_DIR, database::Fixture};

#[test]
fn estate_fixture_resolves_four_indoor_cases() {
    let db = Fixture::new();
    let mut assets = GameAssets::open(Path::new(GAME_DIR)).expect("open local SqPack");
    let mut build = |id| {
        Scene::build_estate(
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
    let owners: BTreeSet<_> = house
        .draw_items
        .iter()
        .filter(|d| d.is_furniture)
        .map(|d| d.owner_furniture_id)
        .collect();
    assert_eq!(owners, BTreeSet::from([Some(0), Some(1)]));
    let apt = build(2).unwrap();
    assert_eq!(apt.territory_id, 609);
    assert!(!apt.draw_items.is_empty() && apt.draw_items.iter().all(|d| !d.is_furniture));
    assert_eq!(build(3).unwrap().territory_id, 343);
    assert!(
        build(4)
            .err()
            .unwrap()
            .to_string()
            .contains("integer overflow")
    );
}
