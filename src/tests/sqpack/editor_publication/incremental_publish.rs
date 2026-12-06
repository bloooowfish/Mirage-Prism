use super::EditFixture;
use crate::housing_scene::ids::SceneOwner;
use crate::renderer::RenderOptions;
use crate::renderer::dynamic_scene::test_failures::{FailurePoint, fail_next};
use crate::tests::fixtures::game_dir;
use crate::ui::editor::{EditorUiCommand, SelectionCmd, TransformCmd, WorkspaceCmd};
use anyhow::{Result, anyhow};
use std::time::{Duration, Instant};

#[test]
fn stage3_incremental_command_and_redo_publish_cpu_only_after_every_gpu_delta_succeeds()
-> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    let original = f.editor.session.document.clone();
    let selection = f.editor.session.selection.clone();
    let original_owners = f.owners();
    let staged_id = original.clone().allocate_object_id();
    let before = f.editor.session.history.current_revision();
    let options = f.options;
    fail_next(FailurePoint::Delta(2));
    f.command(EditorUiCommand::Selection(SelectionCmd::DuplicateSelected));
    assert_eq!(
        f.editor.session.document, original,
        "failed duplicate must discard its candidate document and ID cursor"
    );
    assert_eq!(f.editor.session.selection, selection);
    assert_eq!(f.editor.session.history.current_revision(), before);
    assert!(!f.editor.session.history.can_undo() && !f.editor.session.is_dirty());
    assert_eq!(f.owners(), original_owners);
    assert!(
        f.renderer
            .owner_world_aabb(SceneOwner::Placed(staged_id).to_owner_tag())
            .is_none()
    );
    assert_eq!(f.options, options);
    f.expire_autosave();
    assert!(
        f.editor
            .library
            .repo
            .check_recovery(&original.meta.id)
            .is_none()
    );
    assert!(f.editor.active_toast().is_some_and(|(_, warning)| warning));
    f.command(EditorUiCommand::Selection(SelectionCmd::DuplicateSelected));
    let applied = f.editor.session.document.clone();
    assert_eq!(applied.interior.furniture.len(), 4);
    f.expire_autosave();
    let recovery = f
        .editor
        .library
        .repo
        .check_recovery(&applied.meta.id)
        .expect("confirmed revision autosaved");
    assert_eq!(recovery.document, applied);
    assert!(
        f.renderer
            .owner_world_aabb(SceneOwner::Placed(staged_id).to_owner_tag())
            .is_some()
    );
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Undo));
    let undone = f.editor.session.document.clone();
    let undone_rev = f.editor.session.history.current_revision();
    fail_next(FailurePoint::Delta(2));
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Redo));
    assert_eq!(f.editor.session.document, undone);
    assert_eq!(f.editor.session.history.current_revision(), undone_rev);
    assert!(f.editor.session.history.can_redo());
    assert_eq!(f.owners(), original_owners);
    assert!(
        f.renderer
            .owner_world_aabb(SceneOwner::Placed(staged_id).to_owner_tag())
            .is_none()
    );
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Redo));
    assert_eq!(f.editor.session.document, applied);
    f.command(EditorUiCommand::Selection(SelectionCmd::DeleteSelected));
    assert_eq!(f.editor.session.document.interior.furniture.len(), 2);
    Ok(())
}

#[test]
fn stage3_uncertain_scene_refuses_new_edits_until_the_confirmed_revision_rebuilds() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    f.command(EditorUiCommand::Selection(SelectionCmd::DuplicateSelected));
    f.editor.save_active_preset();
    f.editor.flush_pending_preset_io();
    let saved = f.editor.session.document.clone();
    let owners = f.owners();
    let rev = f.editor.session.history.current_revision();
    let options = f.options;
    fail_next(FailurePoint::Rebuild);
    f.with_env(|editor, mut env| {
        editor.restore_scene_after_failed_preset(
            &mut env,
            anyhow!("replacement was already published before import failed"),
        )
    });
    f.command(EditorUiCommand::Selection(SelectionCmd::DeleteSelected));
    assert_eq!(
        f.editor.session.document, saved,
        "edits must remain blocked after an unsuccessful restoration"
    );
    assert_eq!(f.editor.session.history.current_revision(), rev);
    assert_eq!(f.editor.library.repo.load(&saved.meta.id)?, saved);
    assert!(
        f.editor
            .library
            .repo
            .check_recovery(&saved.meta.id)
            .is_none()
    );
    fail_next(FailurePoint::Rebuild);
    let later = Instant::now() + Duration::from_secs(20);
    f.editor
        .retry_scene_if_due(&mut f.renderer, &mut f.assets, later);
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Undo));
    assert_eq!(f.editor.session.document, saved);
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.editor.retry_scene_if_due(
        &mut f.renderer,
        &mut f.assets,
        later + Duration::from_secs(20),
    );
    assert_eq!(f.owners(), owners);
    assert_eq!(f.options, options);
    f.command(EditorUiCommand::Selection(SelectionCmd::DeleteSelected));
    assert_eq!(f.editor.session.document.interior.furniture.len(), 2);
    Ok(())
}

#[test]
fn stage3_failed_transform_preview_releases_both_gesture_owners_and_keeps_autosave_confirmed()
-> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    f.editor.save_active_preset();
    f.editor.flush_pending_preset_io();
    let saved = f.editor.session.document.clone();
    let selection = f.editor.session.selection.clone();
    let owners = f.owners();
    let id = saved.interior.furniture[0].id;
    let rev = f.editor.session.history.current_revision();
    f.command(EditorUiCommand::Transform(
        TransformCmd::BeginTransformGesture {
            label: "move".into(),
        },
    ));
    let mut moved = saved.interior.furniture[0].transform;
    moved.pos[1] += 1.;
    f.command(EditorUiCommand::Transform(
        TransformCmd::PreviewTransformGesture {
            entries: vec![(id, moved)],
        },
    ));
    assert_ne!(f.editor.session.document, saved);
    f.editor.save_active_preset();
    f.editor.flush_pending_preset_io();
    let persisted = f.editor.library.repo.load(&saved.meta.id)?;
    assert_eq!(
        persisted.interior, saved.interior,
        "saving during preview writes only the last confirmed transforms"
    );
    let saved = persisted;
    fail_next(FailurePoint::Delta(1));
    moved.pos[1] += 2.;
    f.command(EditorUiCommand::Transform(
        TransformCmd::PreviewTransformGesture {
            entries: vec![(id, moved)],
        },
    ));
    assert_eq!(
        f.editor.session.document, saved,
        "rejected drag must return to its last committed revision"
    );
    assert_eq!(f.editor.session.selection, selection);
    assert_eq!(f.owners(), owners);
    assert!(!f.editor.session.history.gesture_active());
    assert!(
        f.editor.viewport.active_gesture_ids.is_empty()
            && f.editor.viewport.active_gizmo_drag.is_none()
    );
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.editor.tick(&mut f.assets);
    assert!(
        f.editor
            .library
            .repo
            .check_recovery(&saved.meta.id)
            .is_none()
    );
    f.command(EditorUiCommand::Transform(
        TransformCmd::CommitTransformGesture,
    ));
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.command(EditorUiCommand::Selection(SelectionCmd::DuplicateSelected));
    assert_eq!(f.editor.session.document.interior.furniture.len(), 4);
    Ok(())
}

#[test]
fn stage3_failed_atmosphere_edit_keeps_launch_override_and_authored_weather() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    f.editor.preview = crate::launch::PreviewOverrides::from_cli(
        &crate::cli::parse_args(["--light-level", "4"].into_iter().map(str::to_owned))?,
        true,
    );
    let before = RenderOptions {
        atmosphere: crate::renderer::AtmosphereOptions {
            light_level: 4,
            eorzea_hour: 18.0,
            ..f.options.atmosphere
        },
        ..f.options
    };
    let after = RenderOptions {
        atmosphere: crate::renderer::AtmosphereOptions {
            light_level: 3,
            ..before.atmosphere
        },
        ..before
    };
    let old = f.editor.session.document.clone();
    fail_next(FailurePoint::Delta(1));
    assert!(
        !f.editor
            .edit_atmosphere(&mut f.renderer, &mut f.assets, before, after, false)
    );
    assert_eq!(f.editor.session.document, old);
    assert!(!f.editor.session.history.can_undo());
    assert_eq!(f.editor.preview.scene_input(&old, true).light_level, 4);
    assert!(
        f.editor
            .edit_atmosphere(&mut f.renderer, &mut f.assets, before, after, false)
    );
    assert_eq!(f.editor.session.document.atmosphere.light_level, 3);
    assert_eq!(
        f.editor.session.document.atmosphere.eorzea_hour,
        old.atmosphere.eorzea_hour
    );
    assert_eq!(
        f.editor.session.document.atmosphere.weather_id,
        old.atmosphere.weather_id
    );
    Ok(())
}

#[test]
fn stage3_device_recovery_builds_new_renderer_and_ui_for_the_same_window_and_revision() -> Result<()>
{
    use crate::window::{NativeWindow, SettingsWriter, WindowState};
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let _lock = crate::tests::fixtures::NATIVE_WINDOW_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut window = NativeWindow::create_with_mode(160, 96, false, (160, 96))?;
    let mut f = EditFixture::with_window(Some(window.hwnd))?;
    f.command(EditorUiCommand::Selection(SelectionCmd::DuplicateSelected));
    let saved = f.editor.session.document.clone();
    let rev = f.editor.session.history.current_revision();
    let before = f.owners();
    f.settings.camera.move_speed = 23.;
    f.camera.move_speed = 23.;
    f.options.scene.max_fps = 72;
    let old_settings = f.settings.clone();
    let old_options = f.options;
    let old_device = f.renderer.present_ui_targets().0.clone();
    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: false,
        limit_idle_fps: false,
        last_user_activity: std::time::Instant::now(),
        idle_fps_active: false,
        ambient_only_frame: false,
        ambient_fps_active: false,
        size_explicit: true,
        settings_writer: SettingsWriter::new(&f.settings, false),
        settings: f.settings,
        options: f.options,
        cli_render: Default::default(),
        camera: f.camera,
        editor: f.editor,
        ui: f.ui,
        sprint: Default::default(),
        previous_window: (false, None),
        settings_save_now: false,
        last_title: String::new(),
        last_toast_id: None,
        force_redraw: true,
        screenshot_requested: false,
        pending_window_cmd: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: crate::debug_compare::DebugCompareState::new(
            &old_device,
            Default::default(),
        )?,
    };
    super::recovery_diagnostics::exercise_frame_recovery(
        &mut state,
        &window,
        &mut f.renderer,
        &mut f.assets,
    )?;
    assert!(state.editor.scene_ready());
    assert_ne!(&old_device, f.renderer.present_ui_targets().0);
    assert_eq!(state.settings, old_settings);
    assert_eq!(state.options, old_options);
    assert_eq!(state.camera.move_speed, 23.);
    assert_eq!(state.editor.session.history.current_revision(), rev);
    assert_eq!(state.editor.session.document, saved);
    for (id, bounds) in before {
        assert_eq!(
            f.renderer
                .owner_world_aabb(SceneOwner::Placed(id).to_owner_tag()),
            bounds
        );
    }
    f.renderer.render(&state.camera, state.options)?;
    crate::window::frame::overlay(
        &mut state,
        &mut f.renderer,
        &mut f.assets,
        &mut window,
        crate::window::frame::OverlayFrameTiming {
            dt: 1. / 60.,
            display_fps: 60.,
            display_ms: 16.7,
        },
    )?;
    f.renderer.present(false)?;
    f.renderer.finish_gpu()?;
    super::recovery_diagnostics::check_exit_settings_failure(&mut state, &window)?;
    Ok(())
}
