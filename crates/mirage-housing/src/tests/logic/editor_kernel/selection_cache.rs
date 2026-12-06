use crate::editor::selection::{SelectionGroupSummary, SelectionMode};
use crate::editor::selection_cache::{SelectionSummary, SelectionSummaryCache};
use crate::editor::transforms::selection_centroid;

use super::*;

fn spawn_three(session: &mut EditorSession) -> [crate::housing_scene::ids::ObjectId; 3] {
    let positions = [[0.0, 0.0, 0.0], [4.0, 2.0, 0.0], [1.0, 1.0, 3.0]];
    let mut ids = Vec::new();
    for (i, pos) in positions.into_iter().enumerate() {
        let (id, _) = session
            .spawn_object(
                i as u16 + 1,
                i as u32 + 10,
                Transform3D {
                    pos,
                    rotation_rad: 0.0,
                },
                10 + i as u64,
            )
            .unwrap();
        ids.push(id);
    }
    [ids[0], ids[1], ids[2]]
}

#[test]
fn selection_summary_matches_direct_derivations() {
    let mut session = blank_session(HouseSize::Large);
    let [a, b, c] = spawn_three(&mut session);
    session.document.interior.furniture[1].locked = true;
    session.select(&[c, b, a], SelectionMode::Replace, true);

    let summary = SelectionSummary::compute(&session);
    let scope = ZoneScope::Interior;
    let (editable, locked) = session
        .selection
        .partition_editable(&session.document, scope);
    assert_eq!(summary.editable, editable);
    assert_eq!(summary.locked_count, locked);
    assert_eq!(
        summary.groups,
        SelectionGroupSummary::from_selection(
            &session.document,
            scope,
            session.selection.ordered_ids()
        )
    );
    let objects = session.document.scope_objects(scope);
    let centroid = summary.centroid(objects).expect("slots are fresh");
    let direct = selection_centroid(&session.document, scope, session.selection.ordered_ids());
    assert_eq!(
        centroid.map(|p| p.map(f32::to_bits)),
        direct.map(|p| p.map(f32::to_bits))
    );
    let editable_scope_order: Vec<_> = summary
        .editable_objects(objects)
        .expect("slots are fresh")
        .map(|o| o.id)
        .collect();
    assert_eq!(editable_scope_order, vec![a, c]);
}

#[test]
fn selection_summary_cache_follows_selection_and_object_changes() {
    let mut session = blank_session(HouseSize::Large);
    let [a, b, _c] = spawn_three(&mut session);
    let mut cache = SelectionSummaryCache::default();

    session.select(&[a], SelectionMode::Replace, true);
    let gen_a = session.selection.generation();
    assert_eq!(cache.get(&session).editable, vec![a]);

    session.select(&[b], SelectionMode::Add, true);
    assert_ne!(session.selection.generation(), gen_a);
    assert_eq!(cache.get(&session).editable, vec![a, b]);

    // Live transform edits are read through the slots, never cached.
    session.document.interior.furniture[0].transform.pos = [10.0, 0.0, 0.0];
    let objects = session.document.scope_objects(ZoneScope::Interior);
    let centroid = cache.get(&session).centroid(objects).unwrap().unwrap();
    assert_eq!(centroid, [7.0, 1.0, 0.0]);

    // A reorder without a revision bump invalidates the slots instead of misreading them.
    session.document.interior.furniture.swap(0, 2);
    let objects = session.document.scope_objects(ZoneScope::Interior);
    let summary = cache.get(&session);
    let ids: Vec<_> = summary
        .editable_objects(objects)
        .unwrap()
        .map(|o| o.id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&a) && ids.contains(&b));
}
