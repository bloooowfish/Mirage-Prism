use crate::db::{AquariumObjectState, FurnitureObjectData};
use crate::editor::EditorSession;
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
use crate::housing_scene::ids::{HouseSize, HousingDistrict};

pub(super) fn blank_session(size: HouseSize) -> EditorSession {
    let doc = PresetDocument::new_blank(
        PresetId::new("kernel-test").unwrap(),
        "Kernel Test".to_owned(),
        size,
        HousingDistrict::Mist,
        1_700_000_000,
    );
    EditorSession::new(doc)
}

pub(super) fn assert_op_roundtrip(
    session: &mut EditorSession,
    op: EditOp,
    now_ms: u64,
) -> Vec<SceneDelta> {
    let before = session.document.clone();
    let deltas = session
        .history
        .execute(
            &mut session.document,
            &session.selection,
            "Test Op",
            None,
            now_ms,
            vec![op],
        )
        .unwrap();
    let after = session.document.clone();
    assert_ne!(after, before, "op must mutate document state");
    session.undo().unwrap();
    assert_eq!(session.document, before, "undo must restore exact state");
    session.redo().unwrap();
    assert_eq!(session.document, after, "redo must restore exact state");
    deltas
}

pub(super) fn make_placed_for_design(
    raw_id: u64,
    catalog_id: u16,
    item_id: u32,
    pos: [f32; 3],
    rotation_rad: f32,
    stain: u8,
) -> PlacedObject {
    PlacedObject {
        id: crate::housing_scene::ids::ObjectId::new(raw_id).unwrap(),
        catalog_id,
        item_id,
        transform: Transform3D { pos, rotation_rad },
        stain,
        ..PlacedObject::default()
    }
}

pub(super) fn assert_transform_close(actual: Transform3D, expected: Transform3D) {
    assert!((actual.pos[0] - expected.pos[0]).abs() < 1e-5);
    assert!((actual.pos[1] - expected.pos[1]).abs() < 1e-5);
    assert!((actual.pos[2] - expected.pos[2]).abs() < 1e-5);
    assert!((actual.rotation_rad - expected.rotation_rad).abs() < 1e-5);
}

pub(super) fn sample_aquarium_data() -> FurnitureObjectData {
    FurnitureObjectData {
        aquarium: Some(AquariumObjectState {
            trim_item_id: 16_935,
            water_param: 2,
            fish_item_ids: [4912, 0, 0, 0],
            fish_params: [1, 0, 0, 0],
        }),
        values: vec![7],
        ..FurnitureObjectData::default()
    }
}

pub(super) fn temp_design_repo_root(tag: &str) -> std::path::PathBuf {
    let uniq = format!(
        "mirage_prism_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    std::env::temp_dir().join(uniq)
}
