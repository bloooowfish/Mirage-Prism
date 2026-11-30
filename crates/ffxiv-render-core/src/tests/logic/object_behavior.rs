use crate::scene::obsb::{VisibilityKey, common_path, visibility_weight};

#[test]
fn obset_samples_cyclic_authored_keys() {
    let day = [
        VisibilityKey {
            time: 21600.0,
            duration: 200,
            visible: true,
        },
        VisibilityKey {
            time: 64800.0,
            duration: 200,
            visible: false,
        },
    ];
    assert_eq!(visibility_weight(&day, 0.0), 0.0);
    assert_eq!(visibility_weight(&day, 12.0), 1.0);
    assert_eq!(visibility_weight(&day, 24.0), 0.0);
    let half = 6.0 + 86_400.0 / 4_200.0 / 3_600.0;
    assert!((visibility_weight(&day, half) - 0.5).abs() < 0.001);
    assert_eq!(visibility_weight(&day[..1], 0.0), 1.0);
    assert_eq!(visibility_weight(&[], 0.0), 1.0);
}

#[test]
fn invalid_common_obset_offsets_are_ignored() {
    let mut bytes = [0u8; 100];
    bytes[..4].copy_from_slice(b"SGB1");
    bytes[8] = 1;
    bytes[12..16].copy_from_slice(b"SCN1");
    bytes[64..68].copy_from_slice(&i32::MAX.to_le_bytes());
    assert_eq!(common_path(&bytes), None);
}
