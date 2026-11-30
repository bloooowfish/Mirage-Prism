use super::{CommandDispatchEnv, EditorRuntime};
use crate::assets::GameAssets;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::editor::selection::SelectionMode;
use crate::housing_scene::ids::{HouseSize, ObjectId, SceneOwner};
use crate::renderer::dynamic_scene::test_failures::{FailurePoint, fail_next};
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::settings::AppSettings;
use crate::tests::fixtures::game_dir;
use crate::ui::{UiOverlay, editor::EditorUiCommand};
use anyhow::{Result, anyhow};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct FixtureDirectory(std::path::PathBuf);

impl Drop for FixtureDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct EditFixture {
    _directory: FixtureDirectory,
    editor: EditorRuntime,
    renderer: Renderer,
    assets: GameAssets,
    options: RenderOptions,
    camera: Camera,
    settings: AppSettings,
    ui: UiOverlay,
}

impl EditFixture {
    fn new() -> Result<Self> {
        Self::with_window(None)
    }

    fn with_window(hwnd: Option<windows::Win32::Foundation::HWND>) -> Result<Self> {
        let mut assets = GameAssets::open(game_dir())?;
        let mut doc = PresetDocument::default();
        doc.shell.size = HouseSize::Small;
        doc.shell.territory_override = Some(342);
        for x in [0., 2.] {
            let id = doc.allocate_object_id();
            let mut object = PlacedObject {
                id,
                catalog_id: 1,
                item_id: 6601,
                ..Default::default()
            };
            object.transform.pos[0] = x;
            doc.interior.furniture.push(object);
        }
        let scene =
            crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
        let renderer = Renderer::new_interactive(hwnd, 160, 96, &mut assets, &scene)?;
        let ui = UiOverlay::new(renderer.present_ui_targets().0)?;
        let settings = AppSettings::default();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = std::env::temp_dir().join(format!(
            "mirage-stage3-publish-{}-{stamp}",
            std::process::id()
        ));
        let directory = FixtureDirectory(root.clone());
        let repo = PresetRepository::open(root)?;
        let mut editor = EditorRuntime::new(&assets, repo, doc, 160, 96, &settings);
        editor
            .live
            .set_fixture_mounts(crate::housing_scene::fixture_mounts(&scene));
        let ids = editor
            .session
            .document
            .interior
            .furniture
            .iter()
            .map(|o| o.id)
            .collect::<Vec<_>>();
        editor.session.select(&ids, SelectionMode::Replace, true);
        for id in &ids {
            assert!(
                renderer
                    .owner_world_aabb(SceneOwner::Placed(*id).to_owner_tag())
                    .is_some(),
                "live fixture must contain each selected owner"
            );
        }
        Ok(Self {
            _directory: directory,
            editor,
            renderer,
            assets,
            options: RenderOptions::default(),
            camera: Camera::default(),
            settings,
            ui,
        })
    }

    fn with_env(&mut self, f: impl FnOnce(&mut EditorRuntime, CommandDispatchEnv<'_>)) {
        f(
            &mut self.editor,
            CommandDispatchEnv {
                hwnd: Default::default(),
                drag: &Default::default(),
                renderer: &mut self.renderer,
                assets: &mut self.assets,
                camera: &mut self.camera,
                options: &mut self.options,
                cli_render: &mut Default::default(),
                limit_inactive_fps: &mut false,
                settings: &mut self.settings,
                settings_save_now: &mut false,
                pending_window_cmd: &mut None,
                ui: &mut self.ui,
                quit: &mut false,
            },
        );
    }

    fn command(&mut self, command: EditorUiCommand) {
        self.with_env(|editor, env| editor.dispatch_ui_commands(vec![command], env));
    }

    fn expire_autosave(&mut self) {
        let past = Instant::now() - Duration::from_secs(90);
        self.editor.autosave.last_seen_rev = self.editor.session.history.current_revision();
        self.editor.autosave.last_edit_at = Some(past);
        self.editor.autosave.first_dirty_at = Some(past);
        self.editor.tick(&mut self.assets);
    }

    fn owners(&self) -> Vec<(ObjectId, Option<(glam::Vec3, glam::Vec3)>)> {
        self.editor
            .session
            .document
            .interior
            .furniture
            .iter()
            .map(|o| {
                (
                    o.id,
                    self.renderer
                        .owner_world_aabb(SceneOwner::Placed(o.id).to_owner_tag()),
                )
            })
            .collect()
    }
}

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
    f.command(EditorUiCommand::DuplicateSelected);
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
    assert!(f.editor.repo.check_recovery(&original.meta.id).is_none());
    assert!(
        f.editor
            .status_toast
            .as_ref()
            .is_some_and(|(_, warning, _)| *warning)
    );
    f.command(EditorUiCommand::DuplicateSelected);
    let applied = f.editor.session.document.clone();
    assert_eq!(applied.interior.furniture.len(), 4);
    f.expire_autosave();
    let recovery = f
        .editor
        .repo
        .check_recovery(&applied.meta.id)
        .expect("confirmed revision autosaved");
    assert_eq!(recovery.document, applied);
    assert!(
        f.renderer
            .owner_world_aabb(SceneOwner::Placed(staged_id).to_owner_tag())
            .is_some()
    );
    f.command(EditorUiCommand::Undo);
    let undone = f.editor.session.document.clone();
    let undone_rev = f.editor.session.history.current_revision();
    fail_next(FailurePoint::Delta(2));
    f.command(EditorUiCommand::Redo);
    assert_eq!(f.editor.session.document, undone);
    assert_eq!(f.editor.session.history.current_revision(), undone_rev);
    assert!(f.editor.session.history.can_redo());
    assert_eq!(f.owners(), original_owners);
    assert!(
        f.renderer
            .owner_world_aabb(SceneOwner::Placed(staged_id).to_owner_tag())
            .is_none()
    );
    f.command(EditorUiCommand::Redo);
    assert_eq!(f.editor.session.document, applied);
    f.command(EditorUiCommand::DeleteSelected);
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
    f.command(EditorUiCommand::DuplicateSelected);
    f.editor.save_active_preset();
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
    f.command(EditorUiCommand::DeleteSelected);
    assert_eq!(
        f.editor.session.document, saved,
        "edits must remain blocked after an unsuccessful restoration"
    );
    assert_eq!(f.editor.session.history.current_revision(), rev);
    assert_eq!(f.editor.repo.load(&saved.meta.id)?, saved);
    assert!(f.editor.repo.check_recovery(&saved.meta.id).is_none());
    fail_next(FailurePoint::Rebuild);
    let later = Instant::now() + Duration::from_secs(20);
    f.editor
        .retry_scene_if_due(&mut f.renderer, &mut f.assets, later);
    f.command(EditorUiCommand::Undo);
    assert_eq!(f.editor.session.document, saved);
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.editor.retry_scene_if_due(
        &mut f.renderer,
        &mut f.assets,
        later + Duration::from_secs(20),
    );
    assert_eq!(f.owners(), owners);
    assert_eq!(f.options, options);
    f.command(EditorUiCommand::DeleteSelected);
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
    let saved = f.editor.session.document.clone();
    let selection = f.editor.session.selection.clone();
    let owners = f.owners();
    let id = saved.interior.furniture[0].id;
    let rev = f.editor.session.history.current_revision();
    f.command(EditorUiCommand::BeginTransformGesture {
        label: "move".into(),
    });
    let mut moved = saved.interior.furniture[0].transform;
    moved.pos[1] += 1.;
    f.command(EditorUiCommand::PreviewTransformGesture {
        entries: vec![(id, moved)],
    });
    assert_ne!(f.editor.session.document, saved);
    f.editor.save_active_preset();
    let persisted = f.editor.repo.load(&saved.meta.id)?;
    assert_eq!(
        persisted.interior, saved.interior,
        "saving during preview writes only the last confirmed transforms"
    );
    let saved = persisted;
    fail_next(FailurePoint::Delta(1));
    moved.pos[1] += 2.;
    f.command(EditorUiCommand::PreviewTransformGesture {
        entries: vec![(id, moved)],
    });
    assert_eq!(
        f.editor.session.document, saved,
        "rejected drag must return to its last committed revision"
    );
    assert_eq!(f.editor.session.selection, selection);
    assert_eq!(f.owners(), owners);
    assert!(!f.editor.session.history.gesture_active());
    assert!(f.editor.active_gesture_ids.is_empty() && f.editor.active_gizmo_drag.is_none());
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.editor.tick(&mut f.assets);
    assert!(f.editor.repo.check_recovery(&saved.meta.id).is_none());
    f.command(EditorUiCommand::CommitTransformGesture);
    assert_eq!(f.editor.session.history.current_revision(), rev);
    f.command(EditorUiCommand::DuplicateSelected);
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
        light_level: 4,
        eorzea_hour: 18.0,
        ..f.options
    };
    let after = RenderOptions {
        light_level: 3,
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
    f.command(EditorUiCommand::DuplicateSelected);
    let saved = f.editor.session.document.clone();
    let rev = f.editor.session.history.current_revision();
    let before = f.owners();
    f.settings.camera.move_speed = 23.;
    f.camera.move_speed = 23.;
    f.options.max_fps = 72;
    let old_settings = f.settings.clone();
    let old_options = f.options;
    let old_device = f.renderer.present_ui_targets().0.clone();
    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: false,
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
    recovery_diagnostics::exercise_frame_recovery(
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
    recovery_diagnostics::check_exit_settings_failure(&mut state, &window)?;
    Ok(())
}

#[test]
fn stage5_housing_ssao_reset_and_explicit_display_preserve_cli_and_preferences() -> Result<()> {
    use crate::launch::{LaunchRenderOverrides, PreviewOverrides};
    use crate::ui::WindowCommand;
    use crate::window::{NativeWindow, SettingsWriter, WindowState, frame};
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let _lock = crate::tests::fixtures::NATIVE_WINDOW_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut window = NativeWindow::create_with_mode(320, 180, false, (320, 180))?;
    let mut f = EditFixture::with_window(Some(window.hwnd))?;
    let cli = crate::cli::parse_args(
        [
            "--empty-room",
            "--no-vfx",
            "--no-housing-ssao",
            "--max-fps",
            "144",
            "--fov",
            "105",
        ]
        .into_iter()
        .map(str::to_owned),
    )?;
    let cli_render = LaunchRenderOverrides::from_cli(&cli);
    f.editor.preview = PreviewOverrides::from_cli(&cli, f.settings.graphics.enable_housing_ssao);
    cli_render.apply_to_options(&mut f.options, true);
    f.editor.preview.apply_atmosphere(
        f.editor.session.document.atmosphere,
        f.renderer.weather_catalog(),
        f.renderer.default_weather_id(),
        &mut f.options,
    );
    f.camera.set_hfov_deg(105.0);

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let device = f.renderer.present_ui_targets().0.clone();
    let mut state = WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: false,
        size_explicit: true,
        settings_writer: SettingsWriter::new(&f.settings, false),
        settings: f.settings,
        options: f.options,
        cli_render,
        camera: f.camera,
        editor: f.editor,
        ui: f.ui,
        sprint: Default::default(),
        previous_window: (false, None),
        settings_save_now: false,
        screenshot_requested: false,
        pending_window_cmd: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: crate::debug_compare::DebugCompareState::new(&device, Default::default())?,
    };

    let before = state.options;
    let after = RenderOptions {
        enable_housing_ssao: true,
        ..before
    };
    state.options = after;
    frame::record_user_render_edit(
        &mut state,
        &mut f.renderer,
        &mut f.assets,
        before,
        after,
        false,
    );
    assert!(
        !state.editor.session.is_dirty() && !state.editor.session.history.can_undo(),
        "Options Modal Housing SSAO must not dirty PresetDocument"
    );
    assert!(state.settings.graphics.enable_housing_ssao);
    assert!(!state.cli_render.no_housing_ssao && state.cli_render.empty_room);

    // Editing atmosphere and resetting preferences keeps unedited CLI flags intact.
    let light_after = RenderOptions {
        light_level: 3,
        ..state.options
    };
    state.options = light_after;
    frame::record_user_render_edit(
        &mut state,
        &mut f.renderer,
        &mut f.assets,
        after,
        light_after,
        false,
    );
    assert_eq!(state.editor.session.document.atmosphere.light_level, 3);
    frame::dispatch_editor_commands(
        &mut state,
        &window,
        &mut f.renderer,
        &mut f.assets,
        vec![EditorUiCommand::Undo],
    );
    assert_eq!(state.editor.session.document.atmosphere.light_level, 0);
    assert!(!state.editor.session.is_dirty());

    frame::dispatch_editor_commands(
        &mut state,
        &window,
        &mut f.renderer,
        &mut f.assets,
        vec![EditorUiCommand::ResetAppSettings],
    );
    assert_eq!(state.settings.graphics, AppSettings::default().graphics);
    assert!(!state.options.show_furniture && !state.options.enable_vfx);
    assert_eq!(state.options.max_fps, 144);
    assert!((state.camera.hfov_deg() - 105.0).abs() < 0.01);
    assert!(state.options.enable_housing_ssao);
    assert!(state.size_explicit);
    if let Some(cmd) = state.pending_window_cmd.take() {
        window.apply_command(cmd);
    }
    crate::window::update_window_settings(&mut state, &window);
    assert_eq!(state.settings.display.windowed_width, 1600);

    crate::window::apply_user_window_command(
        &mut state,
        &mut window,
        WindowCommand::SetWindowedResolution(640, 360),
    );
    crate::window::update_window_settings(&mut state, &window);
    assert!(!state.size_explicit);
    assert_eq!(
        (
            state.settings.display.windowed_width,
            state.settings.display.windowed_height
        ),
        (640, 360)
    );
    f.renderer.finish_gpu()?;
    Ok(())
}

#[test]
fn stage5_device_loss_clears_ghost_and_shell_undo_preserves_selection() -> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = EditFixture::new()?;
    let selected = f.editor.session.selection.ordered_ids().to_vec();
    assert_eq!(selected.len(), 2);

    f.command(EditorUiCommand::ArmPlacementGhost {
        scope: crate::housing_scene::ids::ZoneScope::Interior,
        catalog_id: 1,
        item_id: 6601,
    });
    f.editor.active_marquee = Some(([0.0, 0.0], [20.0, 20.0]));
    f.editor.ghost_hover = Some(super::GhostHoverState {
        world_pos: glam::Vec3::ZERO,
        valid: true,
    });
    f.editor.ghost_hover_dirty = true;
    f.editor.device_lost(anyhow!("injected device loss"));
    assert!(f.editor.placement_target.is_none());
    assert!(f.editor.ghost_hover.is_none() && !f.editor.ghost_hover_dirty);
    assert!(f.editor.active_marquee.is_none());
    assert!(f.editor.active_ghost().is_none());

    f.editor.recovery = None;
    f.command(EditorUiCommand::ConfirmHouseSizeReset {
        size: HouseSize::Medium,
        district: f.editor.session.document.shell.district,
    });
    assert!(f.editor.session.selection.is_empty());
    f.command(EditorUiCommand::Undo);
    assert_eq!(f.editor.session.selection.ordered_ids(), selected);
    f.renderer.finish_gpu()?;
    Ok(())
}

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
    f.command(EditorUiCommand::SetInteriorFixtures {
        fixtures: Box::new(bad_int),
    });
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
    f.command(EditorUiCommand::SetExteriorFixtures {
        fixtures: Box::new(dyed),
    });
    assert_eq!(f.editor.session.document.interior.fixtures.window_stain, 31);
    assert_eq!(f.editor.session.document.interior.fixtures.door_stain, 31);
    f.command(EditorUiCommand::Undo);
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
    f.command(EditorUiCommand::SetActiveScope(ZoneScope::Interior));
    f.command(EditorUiCommand::OpenPreset(ext_saved_id.clone()));
    assert_eq!(f.editor.session.document.meta.id, *ext_saved_id);
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Interior);
    f.command(EditorUiCommand::SetActiveScope(ZoneScope::Exterior));
    f.command(EditorUiCommand::OpenPreset(apt_id.clone()));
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
    while f.editor.catalog.is_none() && Instant::now() < deadline {
        f.editor.tick(&mut f.assets);
        std::thread::sleep(Duration::from_millis(10));
    }
    let catalog = f
        .editor
        .catalog
        .clone()
        .expect("background catalog loader must hydrate in test");

    let (baseline_id, ext_saved_id, apt_id, rmp_path) =
        seed_scope_matrix_presets_and_rmp_file(&mut f, &catalog)?;

    // Start in Large Exterior, then import Medium RMP JSON containing Medium Sukiya (38954) and Large Window/Door (38955).
    f.command(EditorUiCommand::SetActiveScope(ZoneScope::Exterior));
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
    f.command(EditorUiCommand::OpenPreset(baseline_id));
    assert_eq!(f.editor.session.active_scope(), ZoneScope::Exterior);
    f.command(EditorUiCommand::OpenPreset(imported_id));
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
    f.command(EditorUiCommand::SetKeyBinding(
        ShortcutAction::SavePreset,
        custom_combo,
    ));
    assert_eq!(
        f.settings.keybinds.combo(ShortcutAction::SavePreset),
        Some(custom_combo)
    );
    assert_eq!(
        f.editor.ui_state.keybinds.combo(ShortcutAction::SavePreset),
        Some(custom_combo)
    );

    f.command(EditorUiCommand::ClearKeyBinding(ShortcutAction::SavePreset));
    assert_eq!(f.settings.keybinds.combo(ShortcutAction::SavePreset), None);

    f.command(EditorUiCommand::ResetKeyBinding(ShortcutAction::SavePreset));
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
        .extra_game_dirs
        .push((extra_path.clone(), vec![ExhLang::Ko]));
    f.command(EditorUiCommand::RemoveExtraGameDir(extra_path));
    assert!(f.settings.extra_game_dirs.is_empty());
    assert!(f.editor.ui_state.extra_game_dirs.is_empty());

    f.renderer.finish_gpu()?;
    Ok(())
}

#[path = "recovery_diagnostics.rs"]
mod recovery_diagnostics;
