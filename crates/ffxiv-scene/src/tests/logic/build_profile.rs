use crate::scene::build_profile::{LeafTiming, SceneBuildProfile, SceneLeafTimings};

#[test]
fn leaf_timing_delta_saturates() {
    let before = LeafTiming { ms: 5.0, count: 3 };
    let after = LeafTiming { ms: 7.5, count: 4 };
    assert_eq!(after.delta(before), LeafTiming { ms: 2.5, count: 1 });
    assert_eq!(before.delta(after), LeafTiming { ms: 0.0, count: 0 });
}

#[test]
fn build_profile_nests_only_nonempty_leaves_and_sums_top_level() {
    let mut profile = SceneBuildProfile::default();
    profile.push("lgb", 10.0);
    profile.push_with_leaves(
        "layers",
        40.0,
        SceneLeafTimings {
            sgb: LeafTiming { ms: 12.0, count: 6 },
            mdl_meta: LeafTiming::default(),
            pcb: LeafTiming { ms: 3.0, count: 2 },
        },
    );
    let labels: Vec<&str> = profile.stages.iter().map(|s| s.label).collect();
    assert_eq!(labels, ["lgb", "layers", "sgb read+parse", "pcb collision"]);
    assert_eq!(profile.stages[2].count, Some(6));
    assert!((profile.top_level_ms() - 50.0).abs() < 1e-9);
}
