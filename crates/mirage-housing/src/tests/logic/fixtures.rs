use crate::db::StoredHouseInterior;
use crate::housing_scene::InteriorOverrides;

#[test]
fn indoor_fixture_packet_values_and_preview_overrides() {
    let stored = StoredHouseInterior {
        renovation_row_id: 18,
        window_style: 2564,
        window_stain: 35,
        door_style: 516,
        door_stain: 41,
        ..Default::default()
    };
    let fields =
        |v: &StoredHouseInterior| (v.window_style, v.window_stain, v.door_style, v.door_stain);
    let mut house = stored.clone();
    InteriorOverrides::default().apply_to(&mut house, false);
    assert_eq!(fields(&house), (2564, 35, 516, 41));

    let overrides = InteriorOverrides {
        window_style: Some(0),
        window_stain: Some(0),
        door_stain: Some(255),
        ..Default::default()
    };
    overrides.apply_to(&mut house, false);
    assert_eq!(fields(&house), (0, 0, 516, 41));

    let mut apartment = stored;
    InteriorOverrides::default().apply_to(&mut apartment, true);
    assert_eq!(fields(&apartment), (0, 0, 0, 0));
    assert_eq!(apartment.renovation_row_id, 18);
    InteriorOverrides {
        window_style: Some(2569),
        door_stain: Some(35),
        ..Default::default()
    }
    .apply_to(&mut apartment, true);
    assert_eq!(fields(&apartment), (2569, 0, 0, 35));
}
