use super::helpers::blank_session;
use crate::editor::clipboard::{build_clipboard_payload, decode_clipboard_json};
use crate::editor::document::{ObjectGroup, PresetDocument, Transform3D};
use crate::editor::selection::SelectionMode;
use crate::housing_scene::ids::{GroupId, HouseSize, ZoneScope};

#[test]
fn selection_groups_cycle_breaking_and_lock_hide_guards() {
    let mut session = blank_session(HouseSize::Large);
    let (a, _) = session
        .spawn_object(1, 10, Transform3D::default(), 1)
        .unwrap();
    let (b, _) = session
        .spawn_object(2, 20, Transform3D::default(), 2)
        .unwrap();
    let (c, _) = session
        .spawn_object(3, 30, Transform3D::default(), 3)
        .unwrap();

    let parent_gid = session.document.allocate_group_id();
    let child_gid = session.document.allocate_group_id();
    session.document.interior.groups.push(ObjectGroup {
        id: parent_gid,
        name: "Parent".to_owned(),
        ..ObjectGroup::default()
    });
    session.document.interior.groups.push(ObjectGroup {
        id: child_gid,
        name: "Child".to_owned(),
        parent_id: Some(parent_gid),
        ..ObjectGroup::default()
    });
    session.document.interior.furniture[0].group_id = Some(parent_gid);
    session.document.interior.furniture[1].group_id = Some(child_gid);
    session.document.interior.furniture[2].group_id = Some(child_gid);
    session.document.interior.furniture[2].hidden = true;

    // Group expansion pulls visible siblings across root group, skipping hidden `c`.
    session.select(&[a], SelectionMode::Replace, false);
    assert!(session.selection.contains(a));
    assert!(session.selection.contains(b));
    assert!(!session.selection.contains(c));

    // Drill-down selects only the targeted object; test Add, Toggle, Remove modes and ungroup.
    session.select(&[a], SelectionMode::Replace, true);
    assert_eq!(session.selection.ordered_ids(), &[a]);
    session.select(&[b], SelectionMode::Add, true);
    assert_eq!(session.selection.primary(), Some(b));
    session.select(&[b], SelectionMode::Toggle, true);
    assert_eq!(session.selection.ordered_ids(), &[a]);
    session.select(&[b], SelectionMode::Toggle, true);
    session.select(&[a], SelectionMode::Remove, true);
    assert_eq!(session.selection.ordered_ids(), &[b]);

    session.ungroup_selected(9).unwrap();
    assert_eq!(session.document.interior.furniture[1].group_id, None);
    session.undo().unwrap();
    assert_eq!(
        session.document.interior.furniture[1].group_id,
        Some(child_gid)
    );

    // Item lock + group lock guard delete/dye/translate.
    session.document.interior.furniture[0].locked = true;
    session.document.interior.groups[1].locked = true;
    session.select(&[a, b], SelectionMode::Replace, true);
    let (deleted, skipped, _) = session.delete_selected(10).unwrap();
    assert_eq!((deleted, skipped), (0, 2));
    assert!(session.dye_selected(5, 11).unwrap().is_empty());

    // Unlocking group allows deleting `b` while `a` stays protected.
    session.document.interior.groups[1].locked = false;
    let (deleted, skipped, _) = session.delete_selected(12).unwrap();
    assert_eq!((deleted, skipped), (1, 1));
    assert_eq!(session.document.interior.furniture.len(), 2);
    assert!(!session.selection.contains(b));
    // Redo of delete must not resurrect deleted `b` into selection.
    session.undo().unwrap();
    session.redo().unwrap();
    assert!(!session.selection.contains(b));

    // Cycle breaking in validate_and_sanitize.
    let g1 = GroupId::new(10).unwrap();
    let g2 = GroupId::new(11).unwrap();
    let g3 = GroupId::new(12).unwrap();
    let g4 = GroupId::new(13).unwrap();
    let g_root = GroupId::new(14).unwrap();
    let g_ok = GroupId::new(15).unwrap();
    let mut cyclic_doc = PresetDocument::default();
    cyclic_doc.interior.groups = vec![
        ObjectGroup {
            id: g1,
            parent_id: Some(g1),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g2,
            parent_id: Some(g3),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g3,
            parent_id: Some(g2),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g4,
            parent_id: Some(g2),
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g_root,
            parent_id: None,
            ..ObjectGroup::default()
        },
        ObjectGroup {
            id: g_ok,
            parent_id: Some(g_root),
            ..ObjectGroup::default()
        },
    ];
    cyclic_doc.validate_and_sanitize().unwrap();
    assert_eq!(cyclic_doc.interior.groups[0].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[1].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[2].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[3].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[4].parent_id, None);
    assert_eq!(cyclic_doc.interior.groups[5].parent_id, Some(g_root));
}

#[test]
fn duplicate_and_clipboard_json_remap_object_and_group_ids() {
    let mut session = blank_session(HouseSize::Large);
    let (a, _) = session
        .spawn_object(
            11,
            101,
            Transform3D {
                pos: [1.0, 0.0, 2.0],
                rotation_rad: 0.5,
            },
            1,
        )
        .unwrap();
    let (b, _) = session
        .spawn_object(
            12,
            102,
            Transform3D {
                pos: [3.0, 0.0, 4.0],
                rotation_rad: -0.5,
            },
            2,
        )
        .unwrap();
    session.select(&[a, b], SelectionMode::Replace, true);
    let root_gid = session
        .group_selected("Root".to_owned(), 3)
        .unwrap()
        .unwrap();
    let child_gid = session.document.allocate_group_id();
    session.document.interior.groups.push(ObjectGroup {
        id: child_gid,
        name: "Child".to_owned(),
        parent_id: Some(root_gid),
        ..ObjectGroup::default()
    });
    session.document.interior.furniture[1].group_id = Some(child_gid);
    session.document.interior.furniture[0].locked = true;

    let payload = build_clipboard_payload(&session.document, ZoneScope::Interior, &[a, b]).unwrap();
    assert_eq!(payload.pivot, [2.0, 0.0, 3.0]);
    assert_eq!(payload.groups.len(), 2);

    let json = serde_json::to_string(&payload).unwrap();
    let decoded = decode_clipboard_json(&json).unwrap();
    assert_eq!(decoded, payload);
    assert!(
        decode_clipboard_json(
            r#"{"format":"wrong","source_scope":"interior","pivot":[0,0,0],"objects":[]}"#
        )
        .is_err()
    );

    session
        .paste_payload(&decoded, [10.0, 0.0, 0.0], 4)
        .unwrap();
    assert_eq!(session.document.interior.furniture.len(), 4);
    assert_eq!(session.document.interior.groups.len(), 4);

    let copy_a = &session.document.interior.furniture[2];
    let copy_b = &session.document.interior.furniture[3];
    assert_ne!(copy_a.id, a);
    assert_ne!(copy_b.id, b);
    assert!(!copy_a.locked);
    assert_eq!(copy_a.transform.pos, [11.0, 0.0, 2.0]);
    assert_eq!(copy_b.transform.pos, [13.0, 0.0, 4.0]);

    let new_root = copy_a.group_id.unwrap();
    let new_child = copy_b.group_id.unwrap();
    assert_ne!(new_root, root_gid);
    assert_ne!(new_child, child_gid);
    let child_grp = session
        .document
        .interior
        .groups
        .iter()
        .find(|g| g.id == new_child)
        .unwrap();
    assert_eq!(child_grp.parent_id, Some(new_root));

    // Duplicate selected creates another disjoint pair.
    session.duplicate_selected([0.0, 1.0, 0.0], 5).unwrap();
    assert_eq!(session.document.interior.furniture.len(), 6);
}

#[test]
fn stage2_clipboard_rejects_indoor_catalog_key_one_in_yard_before_allocating() {
    let mut session = blank_session(HouseSize::Medium);
    let (inside, _) = session
        .spawn_object(1, 6601, Transform3D::default(), 1)
        .unwrap();
    let payload =
        build_clipboard_payload(&session.document, ZoneScope::Interior, &[inside]).unwrap();
    let payload = decode_clipboard_json(&serde_json::to_string(&payload).unwrap()).unwrap();
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
    let _ = session
        .spawn_object(1, 6686, Transform3D::default(), 2)
        .unwrap();
    let before = session.document.clone();
    let revision = session.history.current_revision();
    let selection = session.selection.clone();
    assert!(
        session
            .paste_payload(&payload, [0.25, 0.0, 0.25], 3)
            .is_err()
    );
    assert_eq!(session.document, before);
    assert_eq!(session.history.current_revision(), revision);
    assert_eq!(session.selection, selection);
}

#[test]
fn group_merge_detach_and_empty_group_cleanup_are_atomic_and_undoable() {
    let mut session = blank_session(HouseSize::Small);
    let mut ids = Vec::new();
    for i in 0..5u16 {
        let (id, _) = session
            .spawn_object(
                i + 1,
                700 + u32::from(i),
                Transform3D::default(),
                u64::from(i) + 1,
            )
            .unwrap();
        ids.push(id);
    }
    let [a, b, c, d, e] = [ids[0], ids[1], ids[2], ids[3], ids[4]];

    // Ungroup on ungrouped selection is a clean no-op (no undo record).
    session.select(&[a, b], SelectionMode::Replace, true);
    let rev_before = session.history.current_revision();
    session.ungroup_selected(10).unwrap();
    assert_eq!(session.history.current_revision(), rev_before);

    // Grouping ungrouped {a, b} creates Group A; repeating group on {a, b} is a no-op.
    let gid_a = session
        .group_selected("Group A".into(), 11)
        .unwrap()
        .unwrap();
    let rev_after_a = session.history.current_revision();
    assert_eq!(
        session.group_selected("Dup".into(), 12).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.history.current_revision(), rev_after_a);
    assert_eq!(session.document.interior.groups.len(), 1);

    // Merging Group A + ungrouped c absorbs c into Group A, keeping Group A's name/id.
    session.select(&[a, b, c], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 13).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.document.interior.groups.len(), 1);
    assert_eq!(session.document.interior.groups[0].name, "Group A");
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[2].group_id, None);
    session.redo().unwrap();
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));

    // Create Group B on {d, e}, then merge Group A + Group B into Group A and remove emptied Group B.
    session.select(&[d, e], SelectionMode::Replace, true);
    let gid_b = session
        .group_selected("Group B".into(), 14)
        .unwrap()
        .unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);
    session.select(&[a, b, c, d, e], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 15).unwrap(),
        Some(gid_a)
    );
    assert_eq!(session.document.interior.groups.len(), 1);
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| o.group_id == Some(gid_a))
    );
    session.undo().unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);
    assert_eq!(session.document.interior.furniture[3].group_id, Some(gid_b));
    assert_eq!(session.document.interior.furniture[4].group_id, Some(gid_b));

    // Ungrouping Group A + Group B together clears all memberships and deletes BOTH groups.
    session.select(&[a, b, c, d, e], SelectionMode::Replace, true);
    session.ungroup_selected(16).unwrap();
    assert!(session.document.interior.groups.is_empty());
    assert!(
        session
            .document
            .interior
            .furniture
            .iter()
            .all(|o| o.group_id.is_none())
    );
    session.undo().unwrap();
    assert_eq!(session.document.interior.groups.len(), 2);

    // Drill-down select {a} inside Group A ({a, b, c}) -> ungroup detaches only `a`.
    session.select(&[a], SelectionMode::Replace, true);
    session.ungroup_selected(17).unwrap();
    assert_eq!(session.document.interior.furniture[0].group_id, None);
    assert_eq!(session.document.interior.furniture[1].group_id, Some(gid_a));
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid_a));
    assert_eq!(session.document.interior.groups.len(), 2);
}

#[test]
fn group_selected_clears_hidden_when_merging_visible_object_into_hidden_group() {
    let mut session = blank_session(HouseSize::Small);
    let (a, _) = session
        .spawn_object(1, 710, Transform3D::default(), 1)
        .unwrap();
    let (b, _) = session
        .spawn_object(2, 711, Transform3D::default(), 2)
        .unwrap();
    let (visible, _) = session
        .spawn_object(3, 712, Transform3D::default(), 3)
        .unwrap();

    session.select(&[a, b], SelectionMode::Replace, true);
    let gid = session
        .group_selected("Hidden Group".into(), 10)
        .unwrap()
        .unwrap();
    // Stale `group.hidden == true` (e.g. from legacy saved state) while member `a` is visible.
    session.document.interior.furniture[1].hidden = true;
    session.document.interior.groups[0].hidden = true;

    // Merging visible object `visible` with visible member `a` clears stale `group.hidden`.
    session.select(&[a, visible], SelectionMode::Replace, true);
    assert_eq!(
        session.group_selected("Ignored".into(), 11).unwrap(),
        Some(gid)
    );
    assert!(!session.document.interior.groups[0].hidden);
    assert_eq!(session.document.interior.furniture[2].group_id, Some(gid));

    session.undo().unwrap();
    assert!(session.document.interior.groups[0].hidden);
    assert_eq!(session.document.interior.furniture[2].group_id, None);
}

#[test]
fn dye_selected_with_catalog_skips_undyeable_furniture_and_shopping_list_ignores_stray_stain() {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};
    use crate::editor::DyeSelectionOutcome;
    use crate::editor::shopping::build_shopping_list;

    let make_entry = |catalog_id: u16, item_id: u32, dye_count: u8, name: &str| FurnitureEntry {
        domain: ZoneScope::Interior,
        catalog_id,
        item_id,
        model_key: catalog_id,
        category: PlacementCategory::Floor,
        sub_tags: Default::default(),
        role_mask: 0,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: SpecialBehavior::None,
        pile_limit_id: 0,
        dye_count,
        destroy_on_removal: false,
        allow_storeroom: true,
        icon_id: 0,
        sort_key: catalog_id,
        name: name.to_owned(),
        description: String::new(),
        alias_name: name.to_owned(),
        name_folded: name.to_ascii_lowercase(),
        alias_folded: name.to_ascii_lowercase(),
        chosung: String::new(),
    };
    let catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            make_entry(1, 1001, 1, "Dyeable Chair"),
            make_entry(2, 1002, 0, "Fixed Statue"),
        ],
        Vec::new(),
    );

    let mut session = blank_session(HouseSize::Large);
    let (dyeable_id, _) = session
        .spawn_object(1, 1001, Transform3D::default(), 1)
        .unwrap();
    let (fixed_id, _) = session
        .spawn_object(2, 1002, Transform3D::default(), 2)
        .unwrap();

    // Selecting only non-dyeable item emits zero deltas and pushes no undo step.
    session.select(&[fixed_id], SelectionMode::Replace, true);
    let rev_before = session.history.current_revision();
    let (outcome, deltas) = session
        .dye_selected_with_catalog(17, Some(&catalog), 3)
        .unwrap();
    assert_eq!(
        outcome,
        DyeSelectionOutcome {
            applied: 0,
            skipped_undyeable: 1,
        }
    );
    assert!(deltas.is_empty());
    assert_eq!(session.history.current_revision(), rev_before);
    assert_eq!(session.document.interior.furniture[1].stain, 0);

    // Mixed selection applies stain only to the dyeable item and skips the non-dyeable one.
    session.select(&[dyeable_id, fixed_id], SelectionMode::Replace, true);
    let (outcome, deltas) = session
        .dye_selected_with_catalog(17, Some(&catalog), 4)
        .unwrap();
    assert_eq!(
        outcome,
        DyeSelectionOutcome {
            applied: 1,
            skipped_undyeable: 1,
        }
    );
    assert_eq!(deltas.len(), 1);
    assert_eq!(session.document.interior.furniture[0].stain, 17);
    assert_eq!(session.document.interior.furniture[1].stain, 0);
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture[0].stain, 0);
    assert_eq!(session.document.interior.furniture[1].stain, 0);

    // Shopping list ignores stray non-zero stain saved on a non-dyeable catalog item.
    session.document.interior.furniture[1].stain = 9;
    let shopping = build_shopping_list(&session.document, ZoneScope::Interior, Some(&catalog));
    assert!(!shopping.stains.contains_key(&9));
    // Clearing (`stain = 0`) still resets a legacy stray stain on an undyeable item.
    session.select(&[fixed_id], SelectionMode::Replace, true);
    let (clear_out, _) = session
        .dye_selected_with_catalog(0, Some(&catalog), 5)
        .unwrap();
    assert_eq!(clear_out.applied, 1);
    assert_eq!(session.document.interior.furniture[1].stain, 0);
}
