use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{RawInput, Rect, TextureId, Vec2};

use crate::catalog::CatalogLoadState;
use crate::catalog::HousingCatalog;
use crate::catalog::employment_npc::{
    EmploymentNpcRaceOption, EmploymentNpcVariantChoice, resolve_permit_variant_in_options,
};
use crate::catalog::types::{CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::housing_assets::npc::{
    EmploymentNpcListTable, EmploymentNpcSubrow, ResolvedEmploymentNpcEntry, clean_race_label,
    deterministic_idle_phase, resolve_enpc_in_list,
};
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
use crate::model::{EmploymentNpcVariant, FurnitureObjectData};
use crate::ui::editor::inspector_panel::{build_npc_permit_custom_data_cmd, draw_inspector_panel};
use crate::ui::editor::{AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState};
use crate::ui::icon_atlas::IconAtlasCache;
use mirage_housing::editor::EditorSession;
use mirage_housing::editor::delta::SceneDelta;
use mirage_housing::editor::document::{PlacedObject, PresetDocument, PresetId, Transform3D};
use mirage_housing::editor::makeplace::{decode_preset_json, encode_makeplace_json};
use mirage_housing::editor::modes::{EditTool, WorkspaceMode};
use mirage_housing::editor::repo::PresetRepository;
use mirage_housing::editor::transforms::{CoordSpace, SnapSettings};

static TEMP_NPC_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRepoDir(PathBuf);

impl TempRepoDir {
    fn new(tag: &str) -> Self {
        let seq = TEMP_NPC_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mirage_prism_npc_logic_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempRepoDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mock_permit_entry(
    catalog_id: u16,
    item_id: u32,
    npc_list_id: u32,
    name: &str,
) -> FurnitureEntry {
    FurnitureEntry {
        domain: ZoneScope::Interior,
        catalog_id,
        item_id,
        model_key: 243,
        category: PlacementCategory::Floor,
        sub_tags: 0,
        role_mask: CatalogRole::FunctionalNpc.bit(),
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: SpecialBehavior::NpcPermit { npc_list_id },
        pile_limit_id: 0,
        dye_count: 0,
        destroy_on_removal: false,
        allow_storeroom: false,
        icon_id: 0,
        sort_key: 0,
        name: name.to_owned(),
        description: String::new(),
        alias_name: String::new(),
        name_folded: name.to_ascii_lowercase(),
        alias_folded: String::new(),
        chosung: String::new(),
    }
}

fn mock_employment_catalog() -> HousingCatalog {
    let mut catalog = HousingCatalog::from_furniture_and_pile_limits(
        vec![
            mock_permit_entry(243, 6689, 1, "Material Supplier Permit"),
            mock_permit_entry(768, 23_875, 21, "Namazu Permit"),
            mock_permit_entry(733, 22_538, 17, "Allagan Resupply Node Permit"),
        ],
        Vec::new(),
    );

    catalog.employment_npc_lists.insert(
        1,
        vec![
            EmploymentNpcRaceOption {
                subrow_id: 0,
                race_id: 0,
                race_name: "Hyur".to_owned(),
                male: Some(EmploymentNpcVariantChoice {
                    gender: 0,
                    enpc_base_id: 1_008_837,
                }),
                female: Some(EmploymentNpcVariantChoice {
                    gender: 1,
                    enpc_base_id: 1_008_838,
                }),
            },
            EmploymentNpcRaceOption {
                subrow_id: 5,
                race_id: 5,
                race_name: "Au Ra".to_owned(),
                male: Some(EmploymentNpcVariantChoice {
                    gender: 0,
                    enpc_base_id: 1_013_117,
                }),
                female: Some(EmploymentNpcVariantChoice {
                    gender: 1,
                    enpc_base_id: 1_013_118,
                }),
            },
        ],
    );

    catalog.employment_npc_lists.insert(
        21,
        vec![
            EmploymentNpcRaceOption {
                subrow_id: 0,
                race_id: 9,
                race_name: "Namazu".to_owned(),
                male: Some(EmploymentNpcVariantChoice {
                    gender: 0,
                    enpc_base_id: 1_025_717,
                }),
                female: None,
            },
            EmploymentNpcRaceOption {
                subrow_id: 1,
                race_id: 10,
                race_name: "Festive Namazu".to_owned(),
                male: Some(EmploymentNpcVariantChoice {
                    gender: 0,
                    enpc_base_id: 1_026_169,
                }),
                female: None,
            },
        ],
    );

    catalog.employment_npc_lists.insert(
        17,
        vec![EmploymentNpcRaceOption {
            subrow_id: 0,
            race_id: 7,
            race_name: "Allagan node".to_owned(),
            male: Some(EmploymentNpcVariantChoice {
                gender: 0,
                enpc_base_id: 1_025_039,
            }),
            female: None,
        }],
    );

    catalog
}

#[test]
fn quick_no_assets_employment_npc_object_data_json_and_makeplace_roundtrip() {
    // Empty FurnitureObjectData remains empty and emits zero npc_variant JSON
    let empty = FurnitureObjectData::default();
    assert!(empty.is_empty());
    let empty_json = serde_json::to_string(&empty).expect("serialize empty");
    assert!(!empty_json.contains("npc_variant"));

    // Populated npc_variant flips is_empty() to false and omits enpc_base_id when 0
    let with_race = FurnitureObjectData {
        npc_variant: Some(EmploymentNpcVariant {
            race_id: 5,
            gender: 1,
            enpc_base_id: 0,
        }),
        ..FurnitureObjectData::default()
    };
    assert!(!with_race.is_empty());
    let with_race_json = serde_json::to_string(&with_race).expect("serialize race");
    assert!(with_race_json.contains("\"npc_variant\""));
    assert!(!with_race_json.contains("enpc_base_id"));
    let parsed: FurnitureObjectData = serde_json::from_str(&with_race_json).expect("deserialize");
    assert_eq!(parsed, with_race);

    // Legacy JSON without npc_variant deserializes cleanly to None
    let legacy: FurnitureObjectData = serde_json::from_str(
        r#"{"aquarium":null,"values":[],"param_a":[],"param_b":[],"param_c":[]}"#,
    )
    .expect("legacy deserialize");
    assert!(legacy.is_empty());
    assert_eq!(legacy.npc_variant, None);

    // PresetDocument v1 + MakePlace properties["miragePrism"] roundtrip
    let catalog = mock_employment_catalog();
    let mut doc = PresetDocument::new_blank(
        PresetId::new("npc-permit-roundtrip").expect("valid id"),
        "NPC Permit Test".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        1_700_000_000,
    );
    let npc_oid = doc.allocate_object_id();
    let chair_oid = doc.allocate_object_id();
    let variant = EmploymentNpcVariant {
        race_id: 10,
        gender: 0,
        enpc_base_id: 1_026_169,
    };
    doc.interior.furniture.push(PlacedObject {
        id: npc_oid,
        catalog_id: 768,
        item_id: 23_875,
        object_data: FurnitureObjectData {
            npc_variant: Some(variant),
            ..FurnitureObjectData::default()
        },
        ..PlacedObject::default()
    });
    doc.interior.furniture.push(PlacedObject {
        id: chair_oid,
        catalog_id: 1,
        item_id: 6500,
        ..PlacedObject::default()
    });

    // Direct PresetDocument JSON roundtrip
    let preset_json = serde_json::to_string(&doc).expect("preset json");
    let decoded_preset: PresetDocument = serde_json::from_str(&preset_json).expect("decode preset");
    assert_eq!(
        decoded_preset.interior.furniture[0].object_data.npc_variant,
        Some(variant)
    );
    assert_eq!(
        decoded_preset.interior.furniture[1].object_data.npc_variant,
        None
    );

    // MakePlace JSON roundtrip preserves npc_variant for permit and omits object_data for non-permit
    let mp_json = encode_makeplace_json(&doc, Some(&catalog)).expect("encode makeplace");
    assert!(mp_json.contains("\"npc_variant\""));
    assert!(mp_json.contains("1026169"));
    let decoded_mp =
        decode_preset_json(&mp_json, Some("fallback"), Some(&catalog)).expect("decode makeplace");
    assert_eq!(
        decoded_mp.interior.furniture[0].object_data.npc_variant,
        Some(variant)
    );
    assert!(decoded_mp.interior.furniture[1].object_data.is_empty());
}

#[test]
fn quick_no_assets_employment_npc_deterministic_resolution_and_clamping() {
    assert_eq!(clean_race_label("Hyur."), "Hyur");
    assert_eq!(clean_race_label("Festive Namazu."), "Festive Namazu");
    assert_eq!(clean_race_label("ナマズオ族。"), "ナマズオ族");

    // Deterministic idle phase is strictly inside [0.0, 2.5) and varies across adjacent IDs
    let p1 = deterministic_idle_phase(1);
    let p2 = deterministic_idle_phase(2);
    let p3 = deterministic_idle_phase(3);
    for p in [p1, p2, p3] {
        assert!((0.0..2.5).contains(&p), "phase {p} out of [0, 2.5)");
    }
    assert_ne!(p1, p2);
    assert_ne!(p2, p3);
    assert_eq!(p1, deterministic_idle_phase(1));

    let human_subrows = vec![
        EmploymentNpcSubrow {
            subrow_id: 0,
            race_id: 0,
            male_enpc: 1_008_837,
            female_enpc: 1_008_838,
        },
        EmploymentNpcSubrow {
            subrow_id: 5,
            race_id: 5,
            male_enpc: 1_013_117,
            female_enpc: 1_013_118,
        },
    ];
    let namazu_subrows = vec![
        EmploymentNpcSubrow {
            subrow_id: 0,
            race_id: 9,
            male_enpc: 1_025_717,
            female_enpc: 0,
        },
        EmploymentNpcSubrow {
            subrow_id: 1,
            race_id: 10,
            male_enpc: 1_026_169,
            female_enpc: 0,
        },
    ];

    // Default fallback -> subrow 0, gender 0
    assert_eq!(
        resolve_enpc_in_list(&human_subrows, None, None, 0),
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: 0,
            race_id: 0,
            gender: 0,
            enpc_base_id: 1_008_837,
        })
    );

    // Explicit race + gender
    assert_eq!(
        resolve_enpc_in_list(&human_subrows, Some(5), Some(1), 0),
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: 5,
            race_id: 5,
            gender: 1,
            enpc_base_id: 1_013_118,
        })
    );

    // Stale race_id falls back cleanly to subrow 0 while preserving gender when available
    assert_eq!(
        resolve_enpc_in_list(&human_subrows, Some(99), Some(1), 0),
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: 0,
            race_id: 0,
            gender: 1,
            enpc_base_id: 1_008_838,
        })
    );

    // Explicit enpc_base_id pin wins over stale race/gender
    assert_eq!(
        resolve_enpc_in_list(&namazu_subrows, Some(0), Some(1), 1_026_169),
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: 1,
            race_id: 10,
            gender: 0,
            enpc_base_id: 1_026_169,
        })
    );

    // Non-human gender=1 clamps cleanly to gender=0
    assert_eq!(
        resolve_enpc_in_list(&namazu_subrows, Some(9), Some(1), 0),
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: 0,
            race_id: 9,
            gender: 0,
            enpc_base_id: 1_025_717,
        })
    );

    let mut table = EmploymentNpcListTable {
        lists: HashMap::new(),
    };
    table.lists.insert(1, human_subrows);
    table.lists.insert(21, namazu_subrows);
    assert_eq!(table.len(), 2);
    assert_eq!(
        table
            .resolve(21, Some(10), Some(1), 0)
            .map(|r| r.enpc_base_id),
        Some(1_026_169)
    );

    let catalog = mock_employment_catalog();
    let resolved_opt =
        resolve_permit_variant_in_options(catalog.employment_npc_options(21), None).expect("opt");
    assert_eq!(resolved_opt.enpc_base_id, 1_025_717);
    assert_eq!(resolved_opt.race_name, "Namazu");
}

fn collect_shape_texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
    match shape {
        egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
        egui::epaint::Shape::Vec(children) => {
            for child in children {
                collect_shape_texts(child, out);
            }
        }
        _ => {}
    }
}

fn render_employment_inspector_texts(
    session: &EditorSession,
    repo: &PresetRepository,
    catalog: &HousingCatalog,
    ui_state: &mut EditorUiState,
) -> Vec<String> {
    let cat_state = CatalogLoadState::Idle;
    let mut icon_atlas = IconAtlasCache::new();
    let egui_ctx = egui::Context::default();
    let mut commands = Vec::new();
    let raw_input = RawInput {
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(360.0, 720.0),
        )),
        ..RawInput::default()
    };
    let output = egui_ctx.run(raw_input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let mut data = EditorUiContext {
                session,
                repo,
                designs: &[],
                placement_hint: None,
                catalog: Some(catalog),
                catalog_state: &cat_state,
                icon_atlas: &mut icon_atlas,
                icon_atlas_texture_id: TextureId::default(),
                frame_index: 1,
                mode: WorkspaceMode::Edit,
                tool: EditTool::Select,
                coord_space: CoordSpace::World,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: false,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: None,
                gizmo_overlay: None,
            };
            draw_inspector_panel(ui, ui_state, &mut data, &mut commands);
        });
    });
    assert!(commands.is_empty(), "idle draw must not emit commands");

    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn quick_no_assets_employment_npc_inspector_vm_and_undo_redo() {
    let catalog = mock_employment_catalog();
    let doc = PresetDocument::new_blank(
        PresetId::new("npc-inspector-vm").expect("valid id"),
        "Inspector VM".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        1_700_000_000,
    );
    let mut session = EditorSession::new(doc);
    let (human_id, _) = session
        .spawn_object(243, 6689, Transform3D::default(), 100)
        .expect("spawn human permit");
    let (namazu_id, _) = session
        .spawn_object(768, 23_875, Transform3D::default(), 101)
        .expect("spawn namazu permit");
    let (node_id, _) = session
        .spawn_object(733, 22_538, Transform3D::default(), 102)
        .expect("spawn node permit");

    // 1. Inspector command builder emits SetObjectCustomData with Au Ra Female
    let obj = session
        .document
        .interior
        .furniture
        .iter()
        .find(|o| o.id == human_id)
        .expect("human obj");
    let cmd = build_npc_permit_custom_data_cmd(obj, &catalog, 1, 5, 1)
        .expect("must emit SetObjectCustomData");
    match cmd {
        EditorUiCommand::Appearance(AppearanceCmd::SetObjectCustomData {
            id,
            material_item_key,
            sgb_state,
            object_data,
        }) => {
            assert_eq!(id, human_id);
            assert_eq!(
                object_data.npc_variant,
                Some(EmploymentNpcVariant {
                    race_id: 5,
                    gender: 1,
                    enpc_base_id: 1_013_118,
                })
            );
            // Applying through EditorSession emits Tier-2 ReplaceObject + supports Undo/Redo
            let deltas = session
                .set_custom_data(id, material_item_key, sgb_state, *object_data, 200)
                .expect("apply custom data");
            assert_eq!(deltas.len(), 1);
            assert!(matches!(&deltas[0], SceneDelta::ReplaceObject(_)));

            let _ = session.undo().expect("undo");
            assert_eq!(
                session.document.interior.furniture[0]
                    .object_data
                    .npc_variant,
                None
            );
            let _ = session.redo().expect("redo");
            assert_eq!(
                session.document.interior.furniture[0]
                    .object_data
                    .npc_variant,
                Some(EmploymentNpcVariant {
                    race_id: 5,
                    gender: 1,
                    enpc_base_id: 1_013_118,
                })
            );
        }
        other => panic!("unexpected command: {other:?}"),
    }

    // 2. Same selection is a no-op (no redundant undo entry)
    let updated_obj = &session.document.interior.furniture[0];
    assert!(build_npc_permit_custom_data_cmd(updated_obj, &catalog, 1, 5, 1).is_none());

    // 3. Headless egui draw pass for all 3 permit archetypes (Human, Namazu, Allagan Node)
    let tmp = TempRepoDir::new("inspector");
    let repo = PresetRepository::open(tmp.0.clone()).expect("open repo");
    let mut ui_state = EditorUiState::new();
    ui_state.prefs.ui_lang = crate::i18n::UiLanguage::En;

    for (oid, expected_race, expect_gender_buttons) in [
        (human_id, "Au Ra", true),
        (namazu_id, "Namazu", false),
        (node_id, "Allagan node", false),
    ] {
        session.select(
            &[oid],
            mirage_housing::editor::selection::SelectionMode::Replace,
            false,
        );
        let texts = render_employment_inspector_texts(&session, &repo, &catalog, &mut ui_state);
        assert!(
            texts.iter().any(|t| t == expected_race),
            "inspector must render active race '{expected_race}' (got {texts:?})"
        );
        assert_eq!(
            texts.iter().any(|t| t == "Male") && texts.iter().any(|t| t == "Female"),
            expect_gender_buttons,
            "gender toggle visibility mismatch for '{expected_race}' (got {texts:?})"
        );
        for redundant_footer in [
            "material supplier",
            "Namazu material supplier",
            "Allagan resupply node",
        ] {
            assert!(
                !texts.iter().any(|t| t == redundant_footer),
                "inspector must not render redundant resident footer '{redundant_footer}' (got {texts:?})"
            );
        }
    }
}
