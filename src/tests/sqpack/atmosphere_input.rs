use super::{OverlayFrameTiming, overlay, record_user_render_edit};
use crate::assets::GameAssets;
use crate::editor::document::{AtmosphereSettings, PresetDocument};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::housing_scene::ids::HouseSize;
use crate::launch::PreviewOverrides;
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::settings::AppSettings;
use crate::tests::fixtures::{NATIVE_WINDOW_TEST, game_dir};
use crate::ui::UiOverlay;
use crate::window::arbitration::{ArbitrationEvent, WorkspaceMode};
use crate::window::wndproc::InputEvent;
use crate::window::{EditorRuntime, NativeWindow, SettingsWriter, WindowState};
use anyhow::Result;

fn verify_keys(
    state: &mut WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
) {
    for (vk, light, hour) in [
        (u16::from(b'L'), 4, 17.5),
        (u16::from(b'T'), 3, 0.0),
        (0xDB, 3, 16.5),
        (0xDD, 3, 18.5),
    ] {
        let authored = state.editor.session.document.atmosphere;
        state.options.atmosphere.light_level = 3;
        state.options.atmosphere.eorzea_hour = 17.5;
        for down in [true, false] {
            crate::window::actions::apply(
                state,
                window,
                renderer,
                assets,
                InputEvent::Key {
                    vk,
                    down,
                    repeat: false,
                    modifiers: [false; 3],
                },
            );
        }
        let mut expected = authored;
        if vk == u16::from(b'L') {
            expected.light_level = light;
        } else {
            expected.eorzea_hour = hour;
        }
        assert_eq!(
            state.editor.session.document.atmosphere, expected,
            "Atmosphere key {vk:#x} must author only its field"
        );
        assert!(
            state.editor.active_toast().is_some(),
            "Atmosphere key {vk:#x} must show feedback toast"
        );
        assert!(state.editor.session.is_dirty());
        state.editor.session.undo().unwrap();
        assert_eq!(state.editor.session.document.atmosphere, authored);
        assert!(!state.editor.session.is_dirty());
    }
}

fn verify_slider(state: &mut WindowState, renderer: &mut Renderer, assets: &mut GameAssets) {
    use crate::ui::panels::{RenderDrawerArgs, RenderDrawerFrame, SyncUiLocks};
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let weather = Default::default();
    let authored = state.editor.session.document.atmosphere;
    let before = state.options;
    let mut pos = egui::Pos2::ZERO;
    let mut edits = Vec::new();
    for step in 0..3 {
        let events = if step == 0 {
            vec![]
        } else {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 1,
                    modifiers: Default::default(),
                },
            ]
        };
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 850.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::ui::draw_render_drawer_with_edits(
                        ui,
                        &mut RenderDrawerArgs {
                            frame: RenderDrawerFrame {
                                weather_catalog: &weather,
                                telemetry: None,
                            },
                            options: &mut state.options,
                            active_scope: crate::housing_scene::ids::ZoneScope::Interior,
                            locks: SyncUiLocks::default(),
                            ui_lang: crate::i18n::UiLanguage::En,
                        },
                        &state.camera,
                        &mut edits,
                    );
                });
            },
        );
        if step == 0 {
            assert!(edits.is_empty());
            let label = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Indoor Lighting" => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .expect("brightness slider visible");
            pos = egui::pos2(152.0, label.center().y);
        }
    }
    let after = state.options;
    assert_ne!(
        before.atmosphere.light_level, after.atmosphere.light_level,
        "real slider changed"
    );
    assert_eq!(edits.len(), 1, "one click must produce one authored edit");
    for (old, new) in edits {
        record_user_render_edit(state, renderer, assets, old.options, new.options, true);
    }
    assert_eq!(
        state.editor.session.document.atmosphere,
        AtmosphereSettings {
            light_level: after.atmosphere.light_level,
            ..authored
        }
    );
    state.editor.session.undo().unwrap();
    assert_eq!(state.editor.session.document.atmosphere, authored);
    assert!(!state.editor.session.is_dirty());
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
fn apply_comparison_preview(state: &mut WindowState, renderer: &Renderer) {
    use crate::debug_compare::ffxiv_sync::{
        SyncedCameraSample, options::apply_client_options_to_app,
    };
    let sample = SyncedCameraSample {
        pos: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y_rad: 1.0,
        aspect: 1.5,
        roll_deg: 0.0,
        camera_index: 0,
        near_plane: 0.1,
        far_plane: 100.0,
        eorzea_hour: Some(9.0),
        weather_id: None,
        light_level: Some(2),
        housing_ssao: Some(false),
        client_time: None,
        env: None,
        weather: None,
        graphics: None,
        indoor: None,
        territory: None,
    };
    apply_client_options_to_app(&sample, &mut state.options, renderer.weather_catalog());
    assert_eq!(
        (
            state.options.atmosphere.eorzea_hour,
            state.options.atmosphere.light_level
        ),
        (9.0, 2)
    );
}

#[test]
fn stage2_view_keys_and_slider_author_only_their_field_and_preview_frames_stay_clean() -> Result<()>
{
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(342);
    doc.atmosphere = AtmosphereSettings {
        light_level: 1,
        eorzea_hour: 5.0,
        weather_id: Some(8),
        enable_ssao: true,
    };
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new_interactive(None, 480, 320, &mut assets, &scene)?;
    let _class = NATIVE_WINDOW_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let mut window = NativeWindow::create_with_mode(480, 320, false, (480, 320))?;
    let root = std::env::temp_dir().join(format!(
        "mirage-stage2-atmo-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&root)?;
    let repo = PresetRepository::open(root.clone())?;
    let settings = AppSettings::default();
    let mut editor = EditorRuntime::new(&assets, repo, doc, 480, 320, &settings);
    editor.live.sync_from_scene(&scene);
    let flags = [
        "--eorzea-time",
        "17.5",
        "--light-level",
        "3",
        "--weather",
        "2",
    ];
    editor.preview = PreviewOverrides::from_cli(
        &crate::cli::parse_args(flags.into_iter().map(str::to_owned))?,
        false,
    );
    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetMode(WorkspaceMode::View));
    let mut options = RenderOptions::default();
    editor.preview.apply_atmosphere(
        editor.session.document.atmosphere,
        renderer.weather_catalog(),
        renderer.default_weather_id(),
        &mut options,
    );
    let device = renderer.present_ui_targets().0;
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
        camera: Camera::default(),
        sprint: Default::default(),
        options,
        cli_render: Default::default(),
        settings_writer: SettingsWriter::new(&settings, false),
        settings,
        previous_window: (false, None),
        settings_save_now: false,
        last_title: String::new(),
        last_toast_id: None,
        force_redraw: true,
        screenshot_requested: false,
        pending_window_cmd: None,
        ui: UiOverlay::new(device)?,
        editor,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: crate::debug_compare::DebugCompareState::new(device, Default::default())?,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
    };
    let authored = state.editor.session.document.atmosphere;
    assert_eq!(
        (
            state.options.atmosphere.eorzea_hour,
            state.options.atmosphere.light_level
        ),
        (17.5, 3)
    );
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    apply_comparison_preview(&mut state, &renderer);
    for _ in 0..3 {
        overlay(
            &mut state,
            &mut renderer,
            &mut assets,
            &mut window,
            OverlayFrameTiming {
                dt: 1.0 / 60.0,
                display_fps: 60.0,
                display_ms: 16.7,
            },
        )?;
    }
    assert_eq!(state.editor.session.document.atmosphere, authored);
    assert!(!state.editor.session.is_dirty() && !state.editor.session.history.can_undo());
    verify_keys(&mut state, &window, &mut renderer, &mut assets);
    state
        .editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetMode(WorkspaceMode::Edit));
    verify_keys(&mut state, &window, &mut renderer, &mut assets);
    verify_slider(&mut state, &mut renderer, &mut assets);
    renderer.finish_gpu()?;
    std::fs::remove_dir_all(root)?;
    Ok(())
}
