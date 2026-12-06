use std::collections::BTreeMap;

use crate::renderer::batches::KeyGrouper;

/// (mtrl, mdl, mesh, value) pushes with repeated and interleaved keys.
const PUSHES: &[(&str, &str, usize, u32)] = &[
    ("bg/b.mtrl", "bg/x.mdl", 1, 0),
    ("bg/a.mtrl", "bg/y.mdl", 0, 1),
    ("bg/b.mtrl", "bg/x.mdl", 0, 2),
    ("bg/a.mtrl", "bg/x.mdl", 0, 3),
    ("bg/b.mtrl", "bg/x.mdl", 1, 4),
    ("bg/a.mtrl", "bg/y.mdl", 0, 5),
    ("bg/a.mtrl", "bg/x.mdl", 2, 6),
    ("bg/b.mtrl", "bg/x.mdl", 1, 7),
];

#[test]
fn groups_match_btreemap_order_and_push_order() {
    let mut expected: BTreeMap<(String, String, usize), Vec<u32>> = BTreeMap::new();
    let mut grouper = KeyGrouper::<Vec<u32>>::default();
    for &(mtrl, mdl, mesh, value) in PUSHES {
        expected
            .entry((mtrl.to_owned(), mdl.to_owned(), mesh))
            .or_default()
            .push(value);
        let slot = grouper.slot(mtrl, mdl, mesh);
        grouper.group_at_mut(slot).push(value);
    }
    let got = grouper.finish();
    let expected: Vec<_> = expected.into_iter().collect();
    assert_eq!(got, expected);
}

#[test]
fn same_path_text_from_different_strings_shares_a_group() {
    let a = String::from("bg/a.mtrl");
    let b = String::from("bg/a.mtrl");
    let mut grouper = KeyGrouper::<Vec<u32>>::default();
    let first = grouper.slot(&a, "m.mdl", 0);
    grouper.group_at_mut(first).push(1);
    let second = grouper.slot(&b, "m.mdl", 0);
    assert_eq!(first, second);
    grouper.group_at_mut(second).push(2);
    let got = grouper.finish();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, [1, 2]);
}

#[test]
fn empty_grouper_finishes_empty() {
    assert!(KeyGrouper::<Vec<u32>>::default().finish().is_empty());
}

#[test]
fn a_kept_slot_keeps_addressing_its_group_as_others_are_added() {
    let mut grouper = KeyGrouper::<Vec<u32>>::default();
    let kept = grouper.slot("bg/z.mtrl", "bg/x.mdl", 0);
    grouper.group_at_mut(kept).push(1);
    for (i, mtrl) in ["bg/a.mtrl", "bg/b.mtrl", "bg/c.mtrl"]
        .into_iter()
        .enumerate()
    {
        let slot = grouper.slot(mtrl, "bg/x.mdl", i);
        grouper.group_at_mut(slot).push(10 + i as u32);
        grouper.group_at_mut(kept).push(2 + i as u32);
    }
    let got = grouper.finish();
    let z = got
        .iter()
        .find(|(k, _)| k.0 == "bg/z.mtrl")
        .expect("kept group");
    assert_eq!(z.1, [1, 2, 3, 4]);
    assert_eq!(got.len(), 4);
}
