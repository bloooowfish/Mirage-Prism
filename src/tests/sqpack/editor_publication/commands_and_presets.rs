use super::EditFixture;
use crate::editor::document::PresetDocument;
use crate::housing_scene::ids::HouseSize;
use crate::tests::fixtures::game_dir;
use crate::ui::editor::{AppearanceCmd, EditorUiCommand, PresetCmd, SettingsCmd, WorkspaceCmd};
use anyhow::Result;
use std::time::{Duration, Instant};

#[test]
fn opening_external_rmp_preset_preserves_out_of_bounds_without_auto_snap_and_warns() -> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    let catalog = crate::catalog::HousingCatalog::build_from_sqpack(&f.assets.fast_sqpack(), None)?;
    let indoor_item = catalog
        .furniture
        .iter()
        .find(|e| e.domain == crate::housing_scene::ids::ZoneScope::Interior)
        .expect("sqpack must provide an indoor furniture entry");
    let tmp_path = f._directory.0.join("external_rmp.json");
    let rmp_json = format!(
        r#"{{
        "houseSize": "Large",
        "interiorScale": 100.0,
        "interiorFurniture": [
            {{
                "itemId": {},
                "name": "",
                "transform": {{
                    "location": [6500.0, 0.0, 125.0],
                    "rotation": [0.0, 0.0, 0.0, 1.0],
                    "scale": [1.0, 1.0, 1.0]
                }}
            }}
        ],
        "exteriorFurniture": []
    }}"#,
        indoor_item.item_id
    );
    std::fs::write(&tmp_path, rmp_json)?;

    let before_count = f.editor.session.document.interior.furniture.len();
    assert_eq!(before_count, 2);

    let preset_input = crate::editor::makeplace::PresetInput::read(&tmp_path)?;
    let doc = preset_input.resolve(Some(&catalog))?;
    f.with_env(|editor, mut env| {
        assert!(editor.activate_preset(doc, true, Some(1_700_000_000), &mut env));
    });

    let loaded_objs = &f.editor.session.document.interior.furniture;
    assert_eq!(loaded_objs.len(), 1);
    assert_eq!(loaded_objs[0].transform.pos, [65.0, 1.25, 0.0]);
    assert!(f.editor.cached_validation.has_errors());
    assert_eq!(f.editor.cached_validation.error_object_count, 1);

    let (toast_msg, is_warning) = f
        .editor
        .active_toast()
        .expect("loading invalid external preset should raise warning toast");
    assert!(is_warning);
    assert!(
        toast_msg.contains("자동 보정 없음")
            || toast_msg.contains("no auto-snap")
            || toast_msg.contains("自動補正なし")
    );

    f.renderer.finish_gpu()?;
    Ok(())
}

fn seed_scope_matrix_presets_and_rmp_file(
    f: &mut EditFixture,
    catalog: &crate::catalog::HousingCatalog,
) -> Result<(
    crate::editor::document::PresetId,
    crate::editor::document::PresetId,
    crate::editor::document::PresetId,
    std::path::PathBuf,
)> {
    use crate::housing_scene::ids::ZoneScope;

    let indoor_item = catalog
        .furniture
        .iter()
        .find(|e| e.domain == ZoneScope::Interior)
        .expect("sqpack indoor item");
    let outdoor_item = catalog
        .furniture
        .iter()
        .find(|e| e.domain == ZoneScope::Exterior)
        .expect("sqpack outdoor item");

    let mut baseline_doc = f.editor.session.document.clone();
    f.editor
        .library
        .repo
        .save_with_catalog(&mut baseline_doc, Some(catalog), 1_700_000_050)?;

    let mut ext_saved_doc = PresetDocument::new_blank(
        crate::editor::document::PresetId::new("ext-saved")?,
        "Ext Saved".to_owned(),
        HouseSize::Large,
        crate::housing_scene::ids::HousingDistrict::Mist,
        1_700_000_060,
    );
    ext_saved_doc.shell.active_scope = ZoneScope::Exterior;
    f.editor
        .library
        .repo
        .save_with_catalog(&mut ext_saved_doc, Some(catalog), 1_700_000_060)?;

    let mut apt_doc = PresetDocument::new_blank(
        crate::editor::document::PresetId::new("apt-room")?,
        "Apt Room".to_owned(),
        HouseSize::Apartment,
        crate::housing_scene::ids::HousingDistrict::Mist,
        1_700_000_070,
    );
    f.editor
        .library
        .repo
        .save_with_catalog(&mut apt_doc, Some(catalog), 1_700_000_070)?;

    let rmp_path = f._directory.0.join("MyMediumSukiya.json");
    let rmp_json = format!(
        r#"{{
        "houseSize": "Medium",
        "interiorScale": 1.0,
        "exteriorScale": 1.0,
        "interiorFixture": [
            {{"level": "Main", "type": "Window", "name": "数寄屋造御殿壁", "itemId": 38955}},
            {{"level": "Main", "type": "Door", "name": "数寄屋造御殿壁", "itemId": 38955}},
            {{"level": "", "type": "District", "name": "Mist", "itemId": 0}}
        ],
        "exteriorFixture": [
            {{"level": "", "type": "Exterior Wall", "name": "数寄屋造屋敷壁", "itemId": 38954}}
        ],
        "interiorFurniture": [
            {{"name": "", "itemId": {}, "transform": {{"location": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}, "properties": {{}}, "attachments": []}}
        ],
        "exteriorFurniture": [
            {{"name": "", "itemId": {}, "transform": {{"location": [0.0, 5.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]}}, "properties": {{}}, "attachments": []}}
        ]
    }}"#,
        indoor_item.item_id, outdoor_item.item_id
    );
    std::fs::write(&rmp_path, rmp_json)?;

    Ok((
        baseline_doc.meta.id,
        ext_saved_doc.meta.id,
        apt_doc.meta.id,
        rmp_path,
    ))
}

fn verify_sukiya_lock_and_scope_matrix(
    f: &mut EditFixture,
    sukiya_ext: &crate::db::StoredHouseExterior,
    ext_saved_id: &crate::editor::document::PresetId,
    apt_id: &crate::editor::document::PresetId,
) {
    use crate::housing_scene::ids::ZoneScope;

    // Independent interior Window/Door edits stay locked while Sukiya-zukuri is active.
    let mut bad_int = f.editor.session.document.interior.fixtures.clone();
    bad_int.window_style = 2561;
    bad_int.door_style = 513;
    f.command(EditorUiCommand::Appearance(
        AppearanceCmd::SetInteriorFixtures {
            fixtures: Box::new(bad_int),
        },
    ));
    assert_eq!(
        f.editor.session.document.interior.fixtures.window_style,
        sukiya_ext.windows_id as u16
    );
    assert_eq!(
        f.editor.session.document.interior.fixtures.door_style,
        sukiya_ext.door_id as u16
    );

    // Dyeing the united exterior syncs interior window/door stain atomically and undoes together.
    let mut dyed = sukiya_ext.clone();
    for kind in crate::housing_scene::ids::ExteriorFixtureKind::ALL {
        dyed.set_part_stain(kind, 31);
    }
    f.command(EditorUiCommand::Appearance(
        AppearanceCmd::SetExteriorFixtures {
            fixtures: Box::new(dyed),
        },
    ));
    assert_eq!(f.editor.session.document.interior.fixtures.window_stain, 31);
    assert_eq!(f.editor.session.document.interior.fixtures.door_stain, 31);
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Undo));
    assert_eq!(f.editor.session.document.interior.fixtures.window_stain, 0);
    assert_eq!(
        f.editor
            .session
            .document
            .exterior
            .as_ref()
            .unwrap()
            .fixtures
            .walls_stain,
        0
    );

    // Opening an exterior-saved preset while inside keeps Interior; single-room Apartment forces Interior.
    assert!(!f.editor.session.is_dirty());
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::SetActiveScope(
        ZoneScope::Interior,
    )));
    f.command(EditorUiCommand::Preset(PresetCmd::OpenPreset(
        ext_saved_id.clone(),
    )));
    assert_eq!(f.editor.session.document.meta.id, *ext_saved_id);
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Interior);
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::SetActiveScope(
        ZoneScope::Exterior,
    )));
    f.command(EditorUiCommand::Preset(PresetCmd::OpenPreset(
        apt_id.clone(),
    )));
    assert_eq!(f.editor.session.document.meta.id, *apt_id);
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Interior);
}

#[test]
fn preset_load_preserves_view_scope_and_syncs_united_exterior_window_door() -> Result<()> {
    use crate::housing_scene::ids::ZoneScope;

    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while f.editor.assets.catalog.is_none() && Instant::now() < deadline {
        f.editor.tick(&mut f.assets);
        std::thread::sleep(Duration::from_millis(10));
    }
    let catalog = f
        .editor
        .assets
        .catalog
        .clone()
        .expect("background catalog loader must hydrate in test");

    let (baseline_id, ext_saved_id, apt_id, rmp_path) =
        seed_scope_matrix_presets_and_rmp_file(&mut f, &catalog)?;

    // Start in Large Exterior, then import Medium RMP JSON containing Medium Sukiya (38954) and Large Window/Door (38955).
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::SetActiveScope(
        ZoneScope::Exterior,
    )));
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Exterior);
    f.with_env(|editor, mut env| {
        editor.request_preset(&rmp_path, Some(1_700_000_100), &mut env);
    });
    assert!(!f.editor.has_pending_preset());
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Exterior);
    let imported_id = f.editor.session.document.meta.id.clone();
    let sukiya_ext = f
        .editor
        .session
        .document
        .exterior
        .as_ref()
        .expect("medium exterior section")
        .fixtures
        .clone();
    let active_united = catalog
        .active_united_exterior(&sukiya_ext, HouseSize::Medium)
        .expect("medium Sukiya-zukuri House Walls must resolve");
    assert_eq!(active_united.item_id, 38954);
    assert_eq!(
        f.editor.session.document.interior.fixtures.window_style,
        sukiya_ext.windows_id as u16
    );
    assert_eq!(
        f.editor.session.document.interior.fixtures.door_style,
        sukiya_ext.door_id as u16
    );

    // Reopening from Large Exterior keeps Exterior and Sukiya-zukuri intact.
    f.command(EditorUiCommand::Preset(PresetCmd::OpenPreset(baseline_id)));
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Exterior);
    f.command(EditorUiCommand::Preset(PresetCmd::OpenPreset(imported_id)));
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Exterior);
    let reopened_ext = &f
        .editor
        .session
        .document
        .exterior
        .as_ref()
        .unwrap()
        .fixtures;
    assert_eq!(
        catalog
            .active_united_exterior(reopened_ext, HouseSize::Medium)
            .map(|u| u.item_id),
        Some(38954)
    );

    verify_sukiya_lock_and_scope_matrix(&mut f, &sukiya_ext, &ext_saved_id, &apt_id);

    f.renderer.finish_gpu()?;
    Ok(())
}

#[test]
fn dispatch_routes_keybinds_and_extra_game_dir_commands() -> Result<()> {
    use crate::assets::exd_fast::ExhLang;
    use crate::keybinds::{KeyCombo, ShortcutAction};
    use std::path::PathBuf;

    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;

    let custom_combo = KeyCombo::ctrl(b'K' as u16);
    f.command(EditorUiCommand::Settings(SettingsCmd::SetKeyBinding(
        ShortcutAction::SavePreset,
        custom_combo,
    )));
    assert_eq!(
        f.settings.keybinds.combo(ShortcutAction::SavePreset),
        Some(custom_combo)
    );
    assert_eq!(
        f.editor
            .ui_state
            .prefs
            .keybinds
            .combo(ShortcutAction::SavePreset),
        Some(custom_combo)
    );

    f.command(EditorUiCommand::Settings(SettingsCmd::ClearKeyBinding(
        ShortcutAction::SavePreset,
    )));
    assert_eq!(f.settings.keybinds.combo(ShortcutAction::SavePreset), None);

    f.command(EditorUiCommand::Settings(SettingsCmd::ResetKeyBinding(
        ShortcutAction::SavePreset,
    )));
    assert!(
        f.settings
            .keybinds
            .combo(ShortcutAction::SavePreset)
            .is_some()
    );

    let extra_path = PathBuf::from(r"E:\KR-Client\game");
    f.settings.extra_game_dirs.push(extra_path.clone());
    f.editor
        .ui_state
        .infra
        .extra_game_dirs
        .push((extra_path.clone(), vec![ExhLang::Ko]));
    f.command(EditorUiCommand::Settings(SettingsCmd::RemoveExtraGameDir(
        extra_path,
    )));
    assert!(f.settings.extra_game_dirs.is_empty());
    assert!(f.editor.ui_state.infra.extra_game_dirs.is_empty());

    f.renderer.finish_gpu()?;
    Ok(())
}
