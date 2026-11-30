use std::collections::HashMap;
use std::f32::consts::FRAC_PI_4;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use glam::{Mat4, Vec3};

use crate::db::{
    AquariumObjectState, FurnitureObjectData, StoredHouseExterior, StoredHouseInterior,
};
use crate::editor::delta::{SceneDelta, ShellRebuildReason};
use crate::editor::document::{
    CameraBookmark, ExteriorSection, ObjectGroup, PlacedObject, PresetDocument, PresetId,
    Transform3D,
};
use crate::editor::history::MAX_UNDO_DEPTH;
use crate::editor::interchange::{
    NativeMprismCodec, PresetCodec, build_shopping_list, export_shopping_csv,
    export_shopping_markdown,
};
use crate::editor::picking::{
    BVH_TRIANGLE_THRESHOLD, PickInstance, PickMesh, PickRay, marquee_select, pick_sorted,
};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::editor::selection::SelectionMode;
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot};
use crate::editor::{BudgetPolicy, EditorSession};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ObjectId, SceneOwner, ZoneScope};
use crate::renderer::camera::Camera;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let cand = std::env::temp_dir().join(format!(
                "mirage-prism-{prefix}-{}-{seq}",
                std::process::id()
            ));
            match fs::create_dir(&cand) {
                Ok(()) => break cand,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create temp dir {}: {e}", cand.display()),
            }
        };
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_exterior_fixtures() -> StoredHouseExterior {
    StoredHouseExterior {
        roof_id: 101,
        walls_id: 202,
        windows_id: 303,
        door_id: 404,
        roof_fixture_id: 505,
        wall_fixture_id: 606,
        above_door_banner_id: 707,
        fence_id: 808,
        roof_stain: 11,
        walls_stain: 22,
        windows_stain: 33,
        door_stain: 44,
        roof_fixture_stain: 55,
        wall_fixture_stain: 66,
        above_door_banner_stain: 77,
        fence_stain: 88,
    }
}

fn populate_rich_exterior(doc: &mut PresetDocument) {
    let ext_root_grp = doc.allocate_group_id();
    let ext_sub_grp = doc.allocate_group_id();
    let yard_obj1 = doc.allocate_object_id();
    let yard_obj2 = doc.allocate_object_id();
    let yard_obj3 = doc.allocate_object_id();
    doc.exterior = Some(ExteriorSection {
        fixtures: sample_exterior_fixtures(),
        entrance: crate::housing_scene::ids::ExteriorEntrance::FrontCenter,
        surroundings: crate::housing_scene::ids::ExteriorSurroundings::FlatStudio,
        plot_index: Some(15),
        furniture: vec![
            PlacedObject {
                id: yard_obj1,
                catalog_id: 51,
                item_id: 30051,
                transform: Transform3D {
                    pos: [4.25, 0.0, -3.5],
                    rotation_rad: 1.25,
                },
                stain: 73,
                material_item_key: 0,
                sgb_state: 1,
                object_data: FurnitureObjectData {
                    aquarium: None,
                    npc_variant: None,
                    values: vec![7],
                    param_a: vec![9],
                    param_b: Vec::new(),
                    param_c: Vec::new(),
                },
                group_id: Some(ext_root_grp),
                locked: true,
                hidden: false,
                vfx_disabled: false,
                label: "Lantern Gate".to_owned(),
            },
            PlacedObject {
                id: yard_obj2,
                catalog_id: 51,
                item_id: 30051,
                transform: Transform3D {
                    pos: [-4.25, 0.0, -3.5],
                    rotation_rad: -1.25,
                },
                stain: 73,
                group_id: Some(ext_sub_grp),
                label: "Lantern Twin".to_owned(),
                ..PlacedObject::default()
            },
            PlacedObject {
                id: yard_obj3,
                catalog_id: 98,
                item_id: 30098,
                transform: Transform3D {
                    pos: [0.0, 0.25, 6.0],
                    rotation_rad: 0.0,
                },
                stain: 0,
                group_id: Some(ext_sub_grp),
                hidden: true,
                label: "Garden Gazebo".to_owned(),
                ..PlacedObject::default()
            },
        ],
        groups: vec![
            ObjectGroup {
                id: ext_root_grp,
                name: "Courtyard Front".to_owned(),
                parent_id: None,
                color_rgb: Some([90, 180, 120]),
                locked: false,
                hidden: false,
                collapsed: false,
            },
            ObjectGroup {
                id: ext_sub_grp,
                name: "West Path".to_owned(),
                parent_id: Some(ext_root_grp),
                color_rgb: Some([120, 210, 160]),
                locked: false,
                hidden: false,
                collapsed: true,
            },
        ],
    });
}

fn build_rich_dual_scope_document(id: PresetId, now_unix: u64) -> PresetDocument {
    let mut doc = PresetDocument::new_blank(
        id,
        "M4 Dual Scope Estate".to_owned(),
        HouseSize::Large,
        HousingDistrict::LavenderBeds,
        now_unix,
    );
    doc.meta.description = "Interior + Phase 2 Exterior preservation test".to_owned();
    doc.meta.tags = vec!["m4".to_owned(), "phase2".to_owned()];
    doc.shell.renovation_row_id = 18;
    doc.interior.fixtures = StoredHouseInterior {
        renovation_row_id: 18,
        window_style: 12,
        window_stain: 31,
        door_style: 19,
        door_stain: 42,
        ground_walls: 1001,
        ground_floor: 1002,
        ground_chandelier: 1003,
        top_walls: 1004,
        top_floor: 1005,
        top_chandelier: 1006,
        cellar_walls: 1007,
        cellar_floor: 1008,
        cellar_chandelier: 1009,
        grand_chandelier: 1010,
    };

    let int_group_id = doc.allocate_group_id();
    doc.interior.groups.push(ObjectGroup {
        id: int_group_id,
        name: "Atrium Lounge".to_owned(),
        parent_id: None,
        color_rgb: Some([210, 160, 80]),
        locked: false,
        hidden: false,
        collapsed: false,
    });
    let int_obj1 = doc.allocate_object_id();
    let int_obj2 = doc.allocate_object_id();
    doc.interior.furniture.push(PlacedObject {
        id: int_obj1,
        catalog_id: 140,
        item_id: 20140,
        transform: Transform3D {
            pos: [1.5, 0.0, -2.0],
            rotation_rad: 0.5,
        },
        stain: 31,
        material_item_key: 15,
        sgb_state: 1,
        object_data: FurnitureObjectData {
            aquarium: Some(AquariumObjectState {
                trim_item_id: 3001,
                water_param: 2,
                fish_item_ids: [4001, 4002, 0, 0],
                fish_params: [1, 2, 0, 0],
            }),
            npc_variant: None,
            values: vec![10, 20],
            param_a: vec![1],
            param_b: vec![2],
            param_c: vec![3],
        },
        group_id: Some(int_group_id),
        locked: false,
        hidden: false,
        vfx_disabled: false,
        label: "Grand Aquarium".to_owned(),
    });
    doc.interior.furniture.push(PlacedObject {
        id: int_obj2,
        catalog_id: 140,
        item_id: 20140,
        transform: Transform3D {
            pos: [-1.5, 0.0, 2.0],
            rotation_rad: -0.5,
        },
        stain: 31,
        group_id: Some(int_group_id),
        label: "Companion Display".to_owned(),
        ..PlacedObject::default()
    });
    populate_rich_exterior(&mut doc);
    doc.cameras.push(CameraBookmark {
        id: 1,
        name: "Entry Hero".to_owned(),
        pos: [0.0, 3.0, 9.0],
        yaw_rad: 0.1,
        pitch_rad: -0.2,
        hfov_deg: 72.3,
    });
    doc
}

fn verify_shopping_exports(doc: &PresetDocument) {
    let int_list = build_shopping_list(doc, ZoneScope::Interior);
    assert_eq!(int_list.scope, ZoneScope::Interior);
    assert!(
        int_list
            .items
            .iter()
            .any(|r| r.catalog_id == 140 && r.count == 2)
    );
    assert!(int_list.stains.get(&31).copied().unwrap_or(0) >= 2);
    let int_csv = export_shopping_csv(
        &int_list,
        |cat, _| format!("Indoor, Item #{cat}"),
        |s| format!("Stain \"{s}\""),
    );
    assert!(int_csv.starts_with("kind,id,item_id,stain_id,name,stain_name,count\n"));
    assert!(int_csv.contains("\"Indoor, Item #140\""));
    assert!(int_csv.contains("\"Stain \"\"31\"\"\""));
    assert!(int_csv.contains("dye,31,0,31,"));
    let int_md = export_shopping_markdown(
        &int_list,
        |cat, _| format!("Indoor #{cat}"),
        |s| format!("Dye {s}"),
    );
    assert!(int_md.contains("Shopping List (Interior)"));
    assert!(int_md.contains("| Indoor #140 | Dye 31 | 2 |"));

    let ext_list = build_shopping_list(doc, ZoneScope::Exterior);
    assert_eq!(ext_list.scope, ZoneScope::Exterior);
    assert_eq!(ext_list.items.len(), 2);
    assert!(
        ext_list
            .items
            .iter()
            .any(|r| r.catalog_id == 51 && r.stain == 73 && r.count == 2)
    );
    assert!(
        ext_list
            .items
            .iter()
            .any(|r| r.catalog_id == 98 && r.stain == 0 && r.count == 1)
    );
    assert_eq!(ext_list.stains.get(&73), Some(&2));
    let ext_csv = export_shopping_csv(
        &ext_list,
        |cat, _| format!("Yard #{cat}"),
        |s| format!("YardDye {s}"),
    );
    assert!(ext_csv.contains("furniture,51,30051,73,Yard #51,YardDye 73,2"));
    assert!(ext_csv.contains("furniture,98,30098,0,Yard #98,YardDye 0,1"));
    assert!(ext_csv.contains("dye,73,0,73,YardDye 73,YardDye 73,2"));
    let ext_md = export_shopping_markdown(
        &ext_list,
        |cat, _| format!("Yard #{cat}"),
        |s| format!("YardDye {s}"),
    );
    assert!(ext_md.contains("Shopping List (Exterior)"));
    assert!(ext_md.contains("| Yard #51 | YardDye 73 | 2 |"));
    assert!(ext_md.contains("| Yard #98 | - | 1 |"));

    let encoded = NativeMprismCodec.encode(doc).unwrap();
    let decoded = NativeMprismCodec.decode(&encoded).unwrap();
    assert_eq!(decoded.exterior, doc.exterior);
}

fn verify_size_migration_and_trash(
    reopened: &mut PresetRepository,
    id: &PresetId,
    large_path: &Path,
    autosave_path: &Path,
    recovered_doc: PresetDocument,
    expected_exterior: &ExteriorSection,
) -> PresetDocument {
    // 3. Migrate shell.size Large -> Medium -> Large with zero stale files.
    let mut recovered_session = EditorSession::new(recovered_doc);
    let mut medium_shell = recovered_session.document.shell.clone();
    medium_shell.size = HouseSize::Medium;
    let mig_deltas = recovered_session
        .set_shell_config(medium_shell, None, 2_000)
        .unwrap();
    assert!(matches!(
        mig_deltas.as_slice(),
        [SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged
        }]
    ));
    let medium_path = reopened
        .save(&mut recovered_session.document, 1_700_100_100)
        .unwrap();
    assert_eq!(medium_path, reopened.preset_path_for(id, HouseSize::Medium));
    assert!(medium_path.is_file());
    assert!(
        !large_path.exists(),
        "stale large/ preset file must be deleted"
    );
    assert!(
        !autosave_path.exists(),
        "autosave file must be cleaned up on save"
    );
    assert!(reopened.check_recovery(id).is_none());
    assert_eq!(
        reopened.load(id).unwrap().exterior.as_ref(),
        Some(expected_exterior)
    );

    let mut back_to_large = recovered_session.document.shell.clone();
    back_to_large.size = HouseSize::Large;
    recovered_session
        .set_shell_config(back_to_large, None, 2_500)
        .unwrap();
    let migrated_back = reopened
        .save(&mut recovered_session.document, 1_700_100_200)
        .unwrap();
    assert_eq!(migrated_back, large_path);
    assert!(large_path.is_file());
    assert!(
        !medium_path.exists(),
        "stale medium/ preset file must be deleted"
    );
    assert_eq!(
        reopened.load(id).unwrap().exterior.as_ref(),
        Some(expected_exterior)
    );

    // 4. Soft-delete into trash/large/ and restore_from_trash losslessly.
    let trash_entry = reopened.soft_delete(id, 1_700_100_300).unwrap();
    assert_eq!(trash_entry.size, HouseSize::Large);
    assert!(!large_path.exists());
    assert!(
        reopened
            .root()
            .join("trash")
            .join("large")
            .join(&trash_entry.file_name)
            .is_file()
    );
    assert!(reopened.get_summary(id).is_none());

    let restored = reopened
        .restore_from_trash(trash_entry.size, &trash_entry.file_name, 1_700_100_400)
        .unwrap();
    assert_eq!(&restored.meta.id, id);
    assert!(large_path.is_file());
    assert!(reopened.list_trash().unwrap().is_empty());
    reopened.load(id).unwrap()
}

#[test]
fn m4_lifecycle_crash_recovery_size_migration_trash_and_export_preserve_exterior() {
    let tmp = TempDir::new("m4-lifecycle");
    let root = tmp.path().join("presets");
    let mut repo = PresetRepository::open(root.clone()).unwrap();

    let id = PresetId::new("m4-grand-estate").unwrap();
    let mut doc = build_rich_dual_scope_document(id.clone(), 1_700_100_000);
    let expected_exterior = doc.exterior.clone().expect("exterior must be populated");

    // 1. Portable save into `<root>/large/<id>.json` and clean reload.
    let large_path = repo.save(&mut doc, 1_700_100_010).unwrap();
    assert_eq!(large_path, repo.preset_path_for(&id, HouseSize::Large));
    assert!(large_path.is_file());
    let reloaded = PresetRepository::open(root.clone())
        .unwrap()
        .load(&id)
        .unwrap();
    assert_eq!(reloaded, doc);
    assert_eq!(reloaded.exterior.as_ref(), Some(&expected_exterior));

    // 2. Edit interior in EditorSession, write autosave snapshot, simulate crash recovery.
    let mut session = EditorSession::new(reloaded);
    let (spawned_id, _) = session
        .spawn_object(
            255,
            20255,
            Transform3D {
                pos: [0.5, 0.0, 0.75],
                rotation_rad: 0.25,
            },
            1_000,
        )
        .unwrap();
    session.dye_selected(45, 1_100).unwrap();
    session
        .translate_selected([1.0, 0.0, -0.5], CoordSpace::World, false, 1_200)
        .unwrap();
    assert!(session.is_dirty());
    let autosave_path = repo
        .write_autosave(&session.document, 1_700_100_050)
        .unwrap();
    assert!(autosave_path.is_file());

    let mut reopened = PresetRepository::open(root.clone()).unwrap();
    let recovery = reopened
        .check_recovery(&id)
        .expect("crash-recovery snapshot must be discovered");
    assert_eq!(recovery.autosaved_at_unix, 1_700_100_050);
    assert!(
        recovery
            .document
            .interior
            .furniture
            .iter()
            .any(|o| o.id == spawned_id)
    );
    assert_eq!(
        recovery.document.exterior.as_ref(),
        Some(&expected_exterior)
    );

    let final_loaded = verify_size_migration_and_trash(
        &mut reopened,
        &id,
        &large_path,
        &autosave_path,
        recovery.document,
        &expected_exterior,
    );
    assert_eq!(final_loaded.exterior.as_ref(), Some(&expected_exterior));
    assert_eq!(final_loaded.interior.furniture.len(), 3);
    assert!(
        final_loaded
            .interior
            .furniture
            .iter()
            .any(|o| o.id == spawned_id && o.stain == 45)
    );

    // 5. ShoppingList CSV + Markdown + Codec round-trip across both scopes.
    verify_shopping_exports(&final_loaded);
}

fn verify_exterior_slot_caps(size: HouseSize, expected_cap: usize) {
    assert_eq!(size.exterior_slot_cap(), expected_cap);
    let mut doc = PresetDocument::new_blank(
        PresetId::new(&format!("ext-cap-{}", size.dir_name())).unwrap(),
        format!("Cap {}", size.dir_name()),
        size,
        HousingDistrict::Mist,
        1_700_200_000,
    );
    doc.shell.active_scope = ZoneScope::Exterior;
    let mut session = EditorSession::new(doc);
    session.budget_policy = BudgetPolicy::EnforceLimit;

    for i in 0..expected_cap {
        let _ = session
            .spawn_object(
                10,
                1000,
                Transform3D {
                    pos: [i as f32 * 0.5, 0.0, 0.0],
                    rotation_rad: 0.0,
                },
                100 + i as u64,
            )
            .unwrap();
    }
    let at_cap = session.budget_status(ZoneScope::Exterior);
    assert_eq!(at_cap.used, expected_cap);
    assert_eq!(at_cap.limit, expected_cap);
    assert!(!at_cap.over_limit);
    assert_eq!(at_cap.near_limit, expected_cap > 0);

    // Enforced policy rejects spawning beyond the 7.58 exterior slot cap.
    assert!(
        session
            .spawn_object(10, 1000, Transform3D::default(), 9_000)
            .is_err(),
        "EnforceLimit must block exterior spawn past cap {expected_cap}"
    );

    // SoftWarn policy permits exceeding cap while flagging `over_limit`.
    session.budget_policy = BudgetPolicy::SoftWarn;
    let _ = session
        .spawn_object(10, 1000, Transform3D::default(), 9_100)
        .unwrap();
    let over = session.budget_status(ZoneScope::Exterior);
    assert_eq!(over.used, expected_cap + 1);
    assert!(over.over_limit);
}

fn run_exterior_edit_chain(session: &mut EditorSession) {
    let before_edits = session.document.exterior.clone();
    let (y1, d_spawn) = session
        .spawn_object(
            77,
            30077,
            Transform3D {
                pos: [2.0, 0.0, 3.0],
                rotation_rad: 0.0,
            },
            200,
        )
        .unwrap();
    assert!(matches!(
        d_spawn.as_slice(),
        [SceneDelta::AddObject(spec)] if spec.scope == ZoneScope::Exterior && spec.id == y1
    ));

    let d_move = session
        .translate_selected([1.5, 0.25, -1.0], CoordSpace::World, false, 300)
        .unwrap();
    assert!(matches!(
        d_move.as_slice(),
        [SceneDelta::SetTransform {
            scope: ZoneScope::Exterior,
            id,
            ..
        }] if *id == y1
    ));

    let d_rot = session
        .rotate_selected(FRAC_PI_4, RotationPivot::PrimaryObject, 400)
        .unwrap();
    assert!(matches!(
        d_rot.as_slice(),
        [SceneDelta::SetTransform {
            scope: ZoneScope::Exterior,
            ..
        }]
    ));

    let d_dye = session.dye_selected(64, 500).unwrap();
    assert!(matches!(
        d_dye.as_slice(),
        [SceneDelta::SetStain {
            scope: ZoneScope::Exterior,
            id,
            stain: 64
        }] if *id == y1
    ));

    let gid = session
        .group_selected("Yard Seating".to_owned(), 600)
        .unwrap()
        .expect("group id allocated");
    assert!(
        session
            .document
            .scope_groups(ZoneScope::Exterior)
            .iter()
            .any(|g| g.id == gid)
    );

    let mut next_ext_fix = sample_exterior_fixtures();
    next_ext_fix.roof_stain = 99;
    let d_fix = session.set_exterior_fixtures(next_ext_fix, 700).unwrap();
    assert!(matches!(
        d_fix.as_slice(),
        [SceneDelta::SetFixtureStain {
            slot: crate::housing_scene::ids::FixtureSlot::Exterior(
                crate::housing_scene::ids::ExteriorFixtureKind::Roof
            ),
            stain: 99,
        }]
    ));

    let d_dup = session.duplicate_selected([1.0, 0.0, 0.0], 800).unwrap();
    assert!(matches!(
        d_dup.as_slice(),
        [SceneDelta::AddObject(spec)] if spec.scope == ZoneScope::Exterior
    ));
    let (deleted_n, skipped_n, d_del) = session.delete_selected(900).unwrap();
    assert_eq!((deleted_n, skipped_n), (1, 0));
    assert!(matches!(
        d_del.as_slice(),
        [SceneDelta::RemoveObject {
            scope: ZoneScope::Exterior,
            ..
        }]
    ));

    let after_edits = session.document.exterior.clone();
    for _ in 0..8 {
        let _ = session.undo().unwrap();
    }
    assert_eq!(session.document.exterior, before_edits);
    for _ in 0..8 {
        let _ = session.redo().unwrap();
    }
    assert_eq!(session.document.exterior, after_edits);
}

#[test]
fn m4_phase2_exterior_scope_editing_slot_caps_and_interior_isolation() {
    let doc =
        build_rich_dual_scope_document(PresetId::new("m4-phase2-ext").unwrap(), 1_700_200_000);
    let interior_snapshot = doc.interior.clone();
    let mut session = EditorSession::new(doc);

    // Switch active_scope to ZoneScope::Exterior -> emits ActiveScopeChanged rebuild delta.
    let mut ext_shell = session.document.shell.clone();
    ext_shell.active_scope = ZoneScope::Exterior;
    let switch_deltas = session.set_shell_config(ext_shell, None, 100).unwrap();
    assert!(matches!(
        switch_deltas.as_slice(),
        [SceneDelta::RebuildShell {
            reason: ShellRebuildReason::ActiveScopeChanged
        }]
    ));
    let ext_scene_input = SceneInput::from_preset(&session.document);
    assert_eq!(ext_scene_input.scope, ZoneScope::Exterior);
    assert_eq!(
        ext_scene_input.territory_id,
        HousingDistrict::LavenderBeds.ward_territory_id()
    );
    assert_eq!(ext_scene_input.objects.len(), 3);

    run_exterior_edit_chain(&mut session);

    // Switch back to Interior and verify Interior state remained 100% untouched.
    let mut int_shell = session.document.shell.clone();
    int_shell.active_scope = ZoneScope::Interior;
    let back_deltas = session.set_shell_config(int_shell, None, 1_000).unwrap();
    assert!(matches!(
        back_deltas.as_slice(),
        [SceneDelta::RebuildShell {
            reason: ShellRebuildReason::ActiveScopeChanged
        }]
    ));
    assert_eq!(session.document.interior, interior_snapshot);
    assert_eq!(
        SceneInput::from_preset(&session.document).objects.len(),
        interior_snapshot.furniture.len()
    );

    // Verify 7.58 exterior slot caps for Small(40), Medium(60), Large(80), Apt(0), FcRoom(0).
    for (size, cap) in [
        (HouseSize::Small, 40),
        (HouseSize::Medium, 60),
        (HouseSize::Large, 80),
        (HouseSize::Apartment, 0),
        (HouseSize::FcRoom, 0),
    ] {
        verify_exterior_slot_caps(size, cap);
    }
}

fn unit_cube_pick_mesh() -> PickMesh {
    let positions = vec![
        [-0.4, 0.0, -0.4],
        [0.4, 0.0, -0.4],
        [0.4, 0.8, -0.4],
        [-0.4, 0.8, -0.4],
        [-0.4, 0.0, 0.4],
        [0.4, 0.0, 0.4],
        [0.4, 0.8, 0.4],
        [-0.4, 0.8, 0.4],
    ];
    let indices = vec![
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    PickMesh::new(positions, indices)
}

fn subdivided_grid_pick_mesh(cells: usize) -> PickMesh {
    let mut positions = Vec::with_capacity((cells + 1) * (cells + 1));
    for z in 0..=cells {
        for x in 0..=cells {
            let fx = (x as f32 / cells as f32) * 0.8 - 0.4;
            let fz = (z as f32 / cells as f32) * 0.8 - 0.4;
            positions.push([fx, 0.4, fz]);
        }
    }
    let mut indices = Vec::with_capacity(cells * cells * 6);
    let stride = cells + 1;
    for z in 0..cells {
        for x in 0..cells {
            let i0 = (z * stride + x) as u16;
            let i1 = i0 + 1;
            let i2 = ((z + 1) * stride + x) as u16;
            let i3 = i2 + 1;
            indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
        }
    }
    let mesh = PickMesh::new(positions, indices);
    assert!(
        mesh.indices.len() / 3 > BVH_TRIANGLE_THRESHOLD,
        "high-poly test mesh must exceed BVH threshold"
    );
    assert!(
        mesh.bvh.is_some(),
        "FlatBvh must be built for >256-tri mesh"
    );
    mesh
}

fn verify_600_object_picking_and_marquee(ids: &[ObjectId]) {
    let mut meshes = HashMap::new();
    meshes.insert(1u32, unit_cube_pick_mesh());
    meshes.insert(2u32, subdivided_grid_pick_mesh(14)); // 392 tris -> FlatBvh

    let mut instances = Vec::with_capacity(ids.len() + 1);
    for (idx, &id) in ids.iter().enumerate() {
        let col = (idx % 20) as f32;
        let row = (idx / 20) as f32;
        let pos = Vec3::new((col - 9.5) * 1.2, 0.0, -(row + 1.0) * 1.2);
        let world = Mat4::from_translation(pos);
        let inv_world = world.inverse();
        instances.push(PickInstance {
            owner: SceneOwner::Placed(id),
            world,
            inv_world,
            world_aabb: (
                pos + Vec3::new(-0.4, 0.0, -0.4),
                pos + Vec3::new(0.4, 0.8, 0.4),
            ),
            mesh_id: if idx % 10 == 0 { 2 } else { 1 },
            pickable: true,
            two_sided: true,
            occludes_placed: false,
        });
    }
    // Add a second submesh for ids[0] to verify per-owner deduplication.
    let first_world = instances[0].world;
    instances.push(PickInstance {
        owner: SceneOwner::Placed(ids[0]),
        world: first_world,
        inv_world: first_world.inverse(),
        world_aabb: instances[0].world_aabb,
        mesh_id: 1,
        pickable: true,
        two_sided: true,
        occludes_placed: false,
    });

    // Ray straight down col=5 (x = -4.5 * 1.2 = -5.4), piercing all 30 rows!
    let col5_x = (5.0 - 9.5) * 1.2;
    let ray = PickRay {
        origin: Vec3::new(col5_x, 0.4, 2.0),
        dir: Vec3::NEG_Z,
    };
    let t0 = Instant::now();
    let hits = pick_sorted(&ray, &instances, &meshes);
    let pick_ms = t0.elapsed().as_millis();
    assert_eq!(hits.len(), 30, "ray along col 5 must hit all 30 rows");
    for w in hits.windows(2) {
        assert!(
            w[0].t < w[1].t,
            "pick_sorted hits must be strictly ascending"
        );
    }
    assert_eq!(hits[0].owner, SceneOwner::Placed(ids[5]));
    assert_eq!(hits[29].owner, SceneOwner::Placed(ids[29 * 20 + 5]));
    assert!(
        hits.iter().all(|h| h.world_normal.dot(ray.dir) <= 0.0),
        "all hit normals must face the ray origin"
    );
    assert!(
        pick_ms < 500,
        "pick_sorted over 600 objects took unexpectedly long: {pick_ms} ms"
    );

    // Marquee selection: full-viewport selects all 600 unique owners; tight rect selects a subset.
    let camera = Camera::look_at(Vec3::new(0.0, 26.0, 12.0), Vec3::new(0.0, 0.0, -18.0));
    let viewport = [1280.0, 720.0];
    let view_proj = camera.projection_matrix(viewport[0] / viewport[1]) * camera.view_matrix();

    let t1 = Instant::now();
    let all_selected = marquee_select(view_proj, [0.0, 0.0], viewport, viewport, &instances);
    let sub_selected = marquee_select(
        view_proj,
        [480.0, 220.0],
        [800.0, 500.0],
        viewport,
        &instances,
    );
    let marquee_ms = t1.elapsed().as_millis();

    assert_eq!(
        all_selected.len(),
        600,
        "full-viewport marquee must deduplicate and select all 600 visible objects"
    );
    assert!(
        !sub_selected.is_empty() && sub_selected.len() < 600,
        "sub-rect marquee must select a non-empty strict subset, got {}",
        sub_selected.len()
    );
    assert!(
        marquee_ms < 500,
        "marquee_select over 600 objects took unexpectedly long: {marquee_ms} ms"
    );
}

#[test]
fn m4_large_mansion_600_objects_stress_undo_eviction_and_picking() {
    let doc = PresetDocument::new_blank(
        PresetId::new("m4-stress-600").unwrap(),
        "600-Object Mansion Stress".to_owned(),
        HouseSize::Large,
        HousingDistrict::Empyreum,
        1_700_300_000,
    );
    let mut session = EditorSession::new(doc);

    // 1. Spawn 600 interior furnishings and verify 7.58 Large slot cap tracking.
    let mut ids = Vec::with_capacity(600);
    for i in 0..600usize {
        let (id, _) = session
            .spawn_object(
                (i % 200 + 1) as u16,
                10_000 + i as u32,
                Transform3D {
                    pos: [(i % 20) as f32 * 0.6, 0.0, (i / 20) as f32 * 0.6],
                    rotation_rad: (i as f32 * 0.1) % 3.0,
                },
                i as u64,
            )
            .unwrap();
        ids.push(id);
    }
    let full = session.budget_status(ZoneScope::Interior);
    assert_eq!((full.used, full.limit), (600, 600));
    assert!(full.near_limit && !full.over_limit);

    // 601st item triggers SoftWarn `over_limit`, then undo cleanly restores 600.
    let _ = session
        .spawn_object(999, 19_999, Transform3D::default(), 999)
        .unwrap();
    assert!(session.budget_status(ZoneScope::Interior).over_limit);
    session.undo().unwrap();
    assert_eq!(session.document.interior.furniture.len(), 600);

    // 2. Multi-select 60 objects + Align / Distribute / Mirror transforms.
    let batch: Vec<ObjectId> = ids[..60].to_vec();
    session.select(&batch, SelectionMode::Replace, false);

    let d_align = session
        .align_selected(Axis::X, AlignMode::Min, 10_000)
        .unwrap();
    assert_eq!(d_align.len(), 60);
    let min_x = session.document.interior.furniture[0].transform.pos[0];
    assert!(
        session.document.interior.furniture[..60]
            .iter()
            .all(|o| (o.transform.pos[0] - min_x).abs() < 1e-4)
    );

    let d_dist = session.distribute_selected(Axis::Z, 11_000).unwrap();
    assert_eq!(d_dist.len(), 60);
    let d_mirror = session.mirror_selected(Axis::Z, true, 12_000).unwrap();
    assert_eq!(d_mirror.len(), 60);

    // 3. Exact `is_dirty()` tracking within the 200-step undo window.
    session.mark_saved();
    assert!(!session.is_dirty());
    session.select(&[ids[0]], SelectionMode::Replace, false);
    for step in 0..15u64 {
        session
            .translate_selected(
                [0.1, 0.0, 0.0],
                CoordSpace::World,
                false,
                20_000 + step * 1_000,
            )
            .unwrap();
    }
    assert!(session.is_dirty());
    for _ in 0..15 {
        session.undo().unwrap();
    }
    assert!(
        !session.is_dirty(),
        "undoing back to saved_rev must clear dirty flag"
    );
    session.redo().unwrap();
    assert!(session.is_dirty());
    session.undo().unwrap();
    assert!(!session.is_dirty());

    // 4. 250-step Undo/Redo stress verifying MAX_UNDO_DEPTH = 200 bounded eviction.
    session.mark_saved();
    assert!(!session.is_dirty());
    for step in 0..250u64 {
        let stain = ((step % 109) + 1) as u8;
        session.dye_selected(stain, 100_000 + step * 1_000).unwrap();
    }
    let after_250 = session.document.clone();
    let mut undo_count = 0usize;
    while session.history.can_undo() {
        session.undo().unwrap();
        undo_count += 1;
    }
    assert_eq!(
        undo_count, MAX_UNDO_DEPTH,
        "undo depth must be strictly bounded to MAX_UNDO_DEPTH ({MAX_UNDO_DEPTH})"
    );
    assert!(
        session.is_dirty(),
        "saved_rev fell off the 200-step undo horizon so session must remain dirty"
    );

    let mut redo_count = 0usize;
    while session.history.can_redo() {
        session.redo().unwrap();
        redo_count += 1;
    }
    assert_eq!(redo_count, MAX_UNDO_DEPTH);
    assert_eq!(session.document, after_250);

    // 5. Pure-CPU `pick_sorted` and `marquee_select` speed + accuracy over 600 instances.
    verify_600_object_picking_and_marquee(&ids);
}
