use std::collections::HashMap;

use crate::scene::builder::prefetch::{SgbRefs, walk_sgb_tree};

fn refs(mdls: &[&str], children: &[&str]) -> SgbRefs {
    SgbRefs {
        mdls: mdls.iter().map(|s| (*s).to_string()).collect(),
        child_sgbs: children.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn tree() -> HashMap<&'static str, SgbRefs> {
    HashMap::from([
        ("a.sgb", refs(&["m1.mdl", "m2.mdl"], &["c.sgb", "d.sgb"])),
        ("b.sgb", refs(&["m2.mdl"], &["c.sgb"])),
        ("c.sgb", refs(&["m3.mdl"], &["a.sgb"])),
        ("d.sgb", refs(&["m4.mdl"], &["e.sgb"])),
        ("e.sgb", refs(&["m5.mdl"], &[])),
    ])
}

#[test]
fn sgb_prefetch_walk_fetches_each_sgb_once_by_level() {
    let tree = tree();
    let mut levels: Vec<Vec<String>> = Vec::new();
    let roots = [
        "/a.sgb".to_string(),
        "b.sgb".to_string(),
        "a.sgb".to_string(),
    ];
    let mdls = walk_sgb_tree(&roots, 8, |level| {
        levels.push(level.clone());
        level
            .iter()
            .filter_map(|p| tree.get(p.as_str()).cloned())
            .collect()
    });
    assert_eq!(
        levels,
        vec![
            vec!["a.sgb".to_string(), "b.sgb".to_string()],
            vec!["c.sgb".to_string(), "d.sgb".to_string()],
            vec!["e.sgb".to_string()],
        ]
    );
    assert_eq!(mdls, ["m1.mdl", "m2.mdl", "m3.mdl", "m4.mdl", "m5.mdl"]);
}

#[test]
fn sgb_prefetch_walk_stops_at_max_depth_and_skips_unreadable() {
    let tree = tree();
    let roots = ["a.sgb".to_string(), "missing.sgb".to_string()];
    let mdls = walk_sgb_tree(&roots, 1, |level| {
        level
            .iter()
            .filter_map(|p| tree.get(p.as_str()).cloned())
            .collect()
    });
    // Depth 0 (a) and depth 1 (c, d) only; e is depth 2.
    assert_eq!(mdls, ["m1.mdl", "m2.mdl", "m3.mdl", "m4.mdl"]);
}
