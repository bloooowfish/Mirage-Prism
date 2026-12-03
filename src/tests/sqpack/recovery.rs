use super::*;
use crate::editor::document::{ExteriorSection, PlacedObject};
use crate::renderer::Renderer;

#[test]
fn stage2_recovery_prompt_counts_the_outdoor_furniture_before_any_edit() -> anyhow::Result<()> {
    let assets = GameAssets::open(crate::tests::fixtures::game_dir())?;
    let root = std::env::temp_dir().join(format!(
        "mirage-recovery-prompt-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let repo = PresetRepository::open(root.clone())?;
    let saved = PresetDocument::default();
    let mut unsaved = saved.clone();
    let id = unsaved.allocate_object_id();
    unsaved.exterior = Some(ExteriorSection {
        furniture: vec![PlacedObject {
            id,
            catalog_id: 1,
            item_id: 6686,
            ..Default::default()
        }],
        ..Default::default()
    });
    repo.write_autosave(&unsaved, 100)?;
    let editor = EditorRuntime::new(&assets, repo, saved, 256, 144, &AppSettings::default());
    let actual = editor
        .ui_state
        .modals
        .recovery_prompt
        .as_ref()
        .map(|prompt| prompt.object_count);
    drop(editor);
    std::fs::remove_dir_all(root)?;
    assert_eq!(actual, Some(1));
    Ok(())
}

#[test]
fn stage2_dirty_recovery_requires_a_decision_and_keeps_the_restored_copy_on_disk()
-> anyhow::Result<()> {
    use crate::editor::scene_adapter::SceneInput;
    use crate::ui::editor::{EditorUiCommand, PresetCmd};
    let mut assets = GameAssets::open(crate::tests::fixtures::game_dir())?;
    let root = std::env::temp_dir().join(format!(
        "mirage-dirty-recovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let repo = PresetRepository::open(root.clone())?;
    let saved = PresetDocument::default();
    let mut draft = saved.clone();
    let id = draft.meta.id.clone();
    draft.meta.description = "offered recovery".into();
    for scope in [ZoneScope::Interior, ZoneScope::Exterior] {
        let object_id = draft.allocate_object_id();
        let item = PlacedObject {
            id: object_id,
            catalog_id: 1,
            item_id: if scope == ZoneScope::Interior {
                6601
            } else {
                6686
            },
            ..Default::default()
        };
        match scope {
            ZoneScope::Interior => draft.interior.furniture.push(item),
            ZoneScope::Exterior => draft
                .exterior
                .get_or_insert_with(Default::default)
                .furniture
                .push(item),
        }
    }
    repo.write_autosave(&draft, 100)?;
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&saved))?;
    let mut renderer = Renderer::new_interactive(None, 256, 144, &mut assets, &scene)?;
    let mut ui = UiOverlay::new(renderer.present_ui_targets().0)?;
    let mut settings = AppSettings::default();
    let mut editor = EditorRuntime::new(&assets, repo, saved, 256, 144, &settings);
    editor.live.sync_from_scene(&scene);
    assert_eq!(
        editor
            .ui_state
            .modals
            .recovery_prompt
            .as_ref()
            .unwrap()
            .object_count,
        2
    );
    let mut edited = editor.session.document.atmosphere;
    edited.eorzea_hour = 4.0;
    editor.session.set_atmosphere(edited, false, 32)?;
    let active = editor.session.document.clone();
    let mut camera = Camera::look_at(glam::Vec3::Z, glam::Vec3::ZERO);
    let mut options = RenderOptions::default();
    let mut send = |rt: &mut EditorRuntime, cmd| {
        rt.dispatch_ui_commands(
            vec![cmd],
            CommandDispatchEnv {
                hwnd: Default::default(),
                drag: &Default::default(),
                renderer: &mut renderer,
                assets: &mut assets,
                camera: &mut camera,
                options: &mut options,
                cli_render: &mut Default::default(),
                limit_inactive_fps: &mut false,
                limit_idle_fps: &mut false,
                settings: &mut settings,
                settings_save_now: &mut false,
                pending_window_cmd: &mut None,
                ui: &mut ui,
                quit: &mut false,
            },
        );
    };
    send(
        &mut editor,
        EditorUiCommand::Preset(PresetCmd::RestoreRecovery(id.clone())),
    );
    assert_eq!(editor.session.document, active);
    assert!(
        matches!(&editor.ui_state.modals.unsaved_prompt, Some(PendingUnsavedAction::RestoreRecovery(p)) if p == &id)
    );
    assert!(editor.ui_state.dismiss_top_modal());
    assert!(editor.ui_state.modals.recovery_prompt.is_some());
    send(
        &mut editor,
        EditorUiCommand::Preset(PresetCmd::RestoreRecovery(id.clone())),
    );
    let action = editor.ui_state.modals.unsaved_prompt.take().unwrap();
    send(
        &mut editor,
        EditorUiCommand::Preset(PresetCmd::ResolveUnsaved {
            action,
            save_first: false,
        }),
    );
    assert!(editor.session.is_dirty());
    assert_eq!(
        editor.session.document.meta.description,
        draft.meta.description
    );
    assert_eq!(
        editor
            .library
            .repo
            .check_recovery(&id)
            .unwrap()
            .document
            .meta
            .description,
        draft.meta.description
    );
    drop(editor);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
