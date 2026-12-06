use super::EditFixture;
use crate::housing_scene::ids::HouseSize;
use crate::renderer::RenderOptions;
use crate::settings::AppSettings;
use crate::tests::fixtures::game_dir;
use crate::ui::editor::{AppearanceCmd, CatalogCmd, EditorUiCommand, SettingsCmd, WorkspaceCmd};
use anyhow::{Result, anyhow};

fn prepare_explicit_display_fixture(
    f: &mut EditFixture,
) -> Result<crate::launch::LaunchRenderOverrides> {
    use crate::launch::{LaunchRenderOverrides, PreviewOverrides};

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
    Ok(cli_render)
}

#[test]
fn stage5_housing_ssao_reset_and_explicit_display_preserve_cli_and_preferences() -> Result<()> {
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
    let cli_render = prepare_explicit_display_fixture(&mut f)?;

    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    let device = f.renderer.present_ui_targets().0.clone();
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
        cli_render,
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
        debug_compare: crate::debug_compare::DebugCompareState::new(&device, Default::default())?,
    };

    let before = state.options;
    let after = RenderOptions {
        postfx: crate::renderer::PostFxOptions {
            enable_housing_ssao: true,
            ..before.postfx
        },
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
        atmosphere: crate::renderer::AtmosphereOptions {
            light_level: 3,
            ..state.options.atmosphere
        },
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
        vec![EditorUiCommand::Workspace(WorkspaceCmd::Undo)],
    );
    assert_eq!(state.editor.session.document.atmosphere.light_level, 0);
    assert!(!state.editor.session.is_dirty());

    frame::dispatch_editor_commands(
        &mut state,
        &window,
        &mut f.renderer,
        &mut f.assets,
        vec![EditorUiCommand::Settings(SettingsCmd::ResetAppSettings)],
    );
    assert_eq!(state.settings.graphics, AppSettings::default().graphics);
    assert!(!state.options.scene.show_furniture && !state.options.scene.enable_vfx);
    assert_eq!(state.options.scene.max_fps, 144);
    assert!((state.camera.hfov_deg() - 105.0).abs() < 0.01);
    assert!(state.options.postfx.enable_housing_ssao);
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

    f.command(EditorUiCommand::Catalog(CatalogCmd::ArmPlacementGhost {
        scope: crate::housing_scene::ids::ZoneScope::Interior,
        catalog_id: 1,
        item_id: 6601,
    }));
    f.editor.viewport.active_marquee = Some(([0.0, 0.0], [20.0, 20.0]));
    f.editor.viewport.ghost_hover = Some(super::super::GhostHoverState {
        world_pos: glam::Vec3::ZERO,
        valid: true,
    });
    f.editor.viewport.ghost_hover_dirty = true;
    f.editor.device_lost(anyhow!("injected device loss"));
    assert!(f.editor.viewport.placement_target.is_none());
    assert!(f.editor.viewport.ghost_hover.is_none() && !f.editor.viewport.ghost_hover_dirty);
    assert!(f.editor.viewport.active_marquee.is_none());
    assert!(f.editor.active_ghost().is_none());

    f.editor.recovery = None;
    f.command(EditorUiCommand::Appearance(
        AppearanceCmd::ConfirmHouseSizeReset {
            size: HouseSize::Medium,
            district: f.editor.session.document.shell.district,
        },
    ));
    assert!(f.editor.session.selection.is_empty());
    f.command(EditorUiCommand::Workspace(WorkspaceCmd::Undo));
    assert_eq!(f.editor.session.selection.ordered_ids(), selected);
    f.renderer.finish_gpu()?;
    Ok(())
}
