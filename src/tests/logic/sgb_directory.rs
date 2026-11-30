use glam::Vec3;

use crate::catalog::sgb_scan::scan_sgb_bytes;
use crate::housing_scene::exterior::extract_sgb_option_marker_transform as marker;
use crate::scene::extract_light_post_color_flags as light_flags;
use crate::scene::sgb::extract_shared_group_overrides as overrides;

const GROUPS: usize = 0x40;
const GROUP_LAYER_REFS: usize = 0xa0;
const LAYERS: usize = 0xe0;
const OBJECT_REFS: usize = 0x180;
const OBJECTS: usize = 0x200;
fn put(data: &mut [u8], at: usize, word: i32) {
    data[at..at + 4].copy_from_slice(&word.to_le_bytes());
}
fn reference(data: &mut [u8], slot: usize, base: usize, target: usize) {
    put(data, slot, (target as isize - base as isize) as i32);
}
fn object(index: usize) -> usize {
    OBJECTS + index * 0xa0
}
fn write_marker(data: &mut [u8], index: usize, x: f32) {
    let at = object(index);
    put(data, at, 68);
    for (i, f) in [x, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
        .into_iter()
        .enumerate()
    {
        data[at + 12 + i * 4..at + 16 + i * 4].copy_from_slice(&f.to_le_bytes());
    }
}
fn fixture() -> Vec<u8> {
    let mut data = vec![0; object(8)];
    data[..4].copy_from_slice(b"SGB1");
    put(&mut data, 8, 1);
    data[12..16].copy_from_slice(b"SCN1");
    let len = data.len() as i32;
    put(&mut data, 16, len - 12);
    reference(&mut data, 20, 20, GROUPS);
    put(&mut data, 24, 2);
    for g in 0..2 {
        let group = GROUPS + 16 * g;
        let refs = GROUP_LAYER_REFS + g * 16;
        reference(&mut data, group + 8, group, refs);
        put(&mut data, group + 12, 2);
        for l in 0..2 {
            let index = g * 2 + l;
            let layer = LAYERS + index * 32;
            let objs = OBJECT_REFS + index * 16;
            reference(&mut data, refs + l * 4, refs, layer);
            reference(&mut data, layer + 8, layer, objs);
            put(&mut data, layer + 12, 2);
            for k in 0..2 {
                reference(&mut data, objs + 4 * k, objs, object(index * 2 + k));
            }
        }
    }
    data
}
fn x(data: &[u8]) -> Option<f32> {
    marker(data).map(|m| m.w_axis.x)
}

fn marker_at_last_slot(groups: usize, layers: usize, objects: usize, kind: i32) -> Vec<u8> {
    let refs = GROUPS + groups * 16;
    let empty_layer = refs + layers * 4;
    let has_objects = empty_layer + 32;
    let table = has_objects + 32;
    let ignored = table + objects * 4;
    let target = ignored + 48;
    let mut data = vec![0; target + 0x60];
    data[..4].copy_from_slice(b"SGB1");
    put(&mut data, 8, 1);
    data[12..16].copy_from_slice(b"SCN1");
    let length = data.len() as i32 - 12;
    put(&mut data, 16, length);
    reference(&mut data, 20, 20, GROUPS);
    put(&mut data, 24, groups as i32);
    let last_group = GROUPS + (groups - 1) * 16;
    reference(&mut data, last_group + 8, last_group, refs);
    put(&mut data, last_group + 12, layers as i32);
    for i in 0..layers {
        reference(
            &mut data,
            refs + i * 4,
            refs,
            if i + 1 == layers {
                has_objects
            } else {
                empty_layer
            },
        );
    }
    reference(&mut data, has_objects + 8, has_objects, table);
    put(&mut data, has_objects + 12, objects as i32);
    for i in 0..objects {
        reference(
            &mut data,
            table + i * 4,
            table,
            if i + 1 == objects { target } else { ignored },
        );
    }
    put(&mut data, target, kind);
    put(&mut data, target + 4, 177);
    put(&mut data, target + 12, 32f32.to_bits() as i32);
    data[target + 0x54..target + 0x58].copy_from_slice(&[1, 2, 3, 4]);
    data
}

#[test]
fn stage4_marker_caps_do_not_limit_catalog_or_post_color_scans() {
    for (last, excluded) in [
        ((64, 1, 1), (65, 1, 1)),
        ((1, 256, 1), (1, 257, 1)),
        ((1, 1, 4096), (1, 1, 4097)),
    ] {
        let (g, l, o) = last;
        assert_eq!(x(&marker_at_last_slot(g, l, o, 68)), Some(32.0));
        let (g, l, o) = excluded;
        assert_eq!(x(&marker_at_last_slot(g, l, o, 68)), None);
        let light = marker_at_last_slot(g, l, o, 3);
        assert!(scan_sgb_bytes(&light, &mut Vec::new()).has_sgb_light);
        assert_eq!(light_flags(&light)[&177], [1, 2, 3, 4]);
    }
}

#[test]
fn stage4_marker_uses_first_valid_object_in_group_layer_and_file_order() {
    let mut data = fixture();
    write_marker(&mut data, 7, 7.0);
    assert_eq!(x(&data), Some(7.0), "only marker is in the second group");
    write_marker(&mut data, 3, 3.0);
    assert_eq!(x(&data), Some(3.0));
    write_marker(&mut data, 0, 0.0);
    assert_eq!(
        marker(&data).unwrap().w_axis.truncate(),
        Vec3::new(0.0, 2.0, 3.0)
    );
}

#[test]
fn stage4_invalid_references_only_hide_their_own_record() {
    for (bad_ref, valid_index) in [(GROUPS + 8, 4), (GROUP_LAYER_REFS, 2), (OBJECT_REFS, 1)] {
        let mut data = fixture();
        put(&mut data, bad_ref, i32::MAX);
        write_marker(&mut data, valid_index, 42.0);
        assert_eq!(x(&data), Some(42.0), "bad reference at {bad_ref}");
    }
    let mut data = fixture();
    let tail = data.len() - 4;
    put(&mut data, tail, 68);
    reference(&mut data, OBJECT_REFS, OBJECT_REFS, tail);
    write_marker(&mut data, 1, 42.0);
    assert_eq!(
        x(&data),
        Some(42.0),
        "truncated marker before a valid sibling"
    );
    for field in [12, 24, 36] {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut data = fixture();
            write_marker(&mut data, 0, 0.0);
            put(&mut data, object(0) + field, v.to_bits() as i32);
            write_marker(&mut data, 1, 42.0);
            assert_eq!(x(&data), Some(42.0));
        }
    }
}

#[test]
fn stage4_truncated_table_ends_that_table_and_missing_root_has_no_marker() {
    assert!(marker(&fixture()[..19]).is_none());
    let mut data = fixture();
    assert!(marker(&data).is_none());
    put(&mut data, 20, i32::MAX);
    assert!(marker(&data).is_none());
    let mut data = fixture();
    // First group's valid table entry asks for a second entry beyond EOF.
    let tail = data.len() - 4;
    reference(&mut data, GROUPS + 8, GROUPS, tail);
    reference(&mut data, tail, tail, LAYERS);
    write_marker(&mut data, 4, 14.0);
    assert_eq!(x(&data), Some(14.0));
}

#[test]
fn stage4_scanners_share_layers_but_keep_flags_overrides_and_chunk_policy() {
    let mut data = fixture();
    let light = object(4);
    put(&mut data, light, 3);
    put(&mut data, light + 4, 970);
    data[light + 0x54..light + 0x58].copy_from_slice(&[11, 22, 33, 44]);
    let group = object(5);
    put(&mut data, group, 6);
    put(&mut data, group + 4, 971);
    let sg = group + 0x30;
    put(&mut data, sg + 8, 0x40);
    put(&mut data, sg + 12, 1);
    put(&mut data, sg + 0x1c, 0x4c);
    put(&mut data, sg + 0x40, 972);
    put(&mut data, sg + 0x44, 4);
    assert!(scan_sgb_bytes(&data, &mut Vec::new()).has_sgb_light);
    assert!(!overrides(&data)[&971][&972]);
    assert_eq!(light_flags(&data)[&970], [11, 22, 33, 44]);
    // The light reader specifically requires SCN1 at +12. The catalog and overrides find later chunks.
    let mut later = data[..12].to_vec();
    later.extend_from_slice(b"TEST\x08\0\0\0");
    later.extend_from_slice(&data[12..]);
    put(&mut later, 8, 2);
    assert!(scan_sgb_bytes(&later, &mut Vec::new()).has_sgb_light);
    assert!(!overrides(&later)[&971][&972]);
    assert!(light_flags(&later).is_empty());
    let mut lgb = data;
    lgb[..4].copy_from_slice(b"LGB1");
    lgb[12..16].copy_from_slice(b"LGP1");
    put(&mut lgb, 32, 1);
    reference(&mut lgb, 36, 36, LAYERS + 64);
    assert_eq!(light_flags(&lgb)[&970], [11, 22, 33, 44]);
    assert!(!overrides(&lgb)[&971][&972]);
}
