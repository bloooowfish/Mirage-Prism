use anyhow::Result;

#[path = "placement_snap.rs"]
mod placement_snap;

use super::*;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::settings::AppSettings;
use crate::tests::fixtures::game_dir;
use crate::window::arbitration::EditTool;
use crate::window::native::NativeWindow;

fn click(editor: &mut EditorRuntime, ctx: &mut ViewportEnv<'_>, px: [f32; 2]) {
    for down in [true, false] {
        editor.handle_mouse_button(px, MouseBtn::Left, down, KeyMods::default(), ctx);
    }
}

fn verify_gizmo_capture(editor: &mut EditorRuntime, ctx: &mut ViewportEnv<'_>) {
    let (vp, _, size) = editor.viewport_matrices(ctx.camera);
    let basis = editor
        .compute_gizmo_basis(ctx.camera, ctx.options.scene.show_furniture)
        .unwrap();
    let px = crate::editor::gizmo::project_world_to_viewport(vp, size, basis.origin).unwrap();
    editor.handle_mouse_move(px, ctx);
    editor.refresh_idle_hover_if_dirty(
        ctx.camera,
        ctx.renderer,
        ctx.assets,
        ctx.options.scene.show_furniture,
        ctx.ui,
    );
    assert!(editor.viewport.hovered_gizmo_handle.is_some());
    let before = editor.session.document.interior.furniture.clone();
    editor.handle_mouse_button(px, MouseBtn::Left, true, KeyMods::default(), ctx);
    assert!(editor.viewport.active_gizmo_drag.is_some());
    let moved = [px[0] + 20.0, px[1]];
    editor.handle_mouse_move(moved, ctx);
    assert_ne!(editor.session.document.interior.furniture, before);
    ctx.options.scene.show_furniture = false;
    editor.handle_mouse_button(moved, MouseBtn::Left, false, KeyMods::default(), ctx);
    assert!(editor.viewport.active_gizmo_drag.is_none());
    assert_eq!(editor.session.document.interior.furniture, before);
    editor.handle_mouse_move(px, ctx);
    editor.refresh_idle_hover_if_dirty(
        ctx.camera,
        ctx.renderer,
        ctx.assets,
        ctx.options.scene.show_furniture,
        ctx.ui,
    );
    assert!(editor.viewport.hovered_gizmo_handle.is_none());
    ctx.options.scene.show_furniture = true;
}

fn verify_viewport(
    editor: &mut EditorRuntime,
    ctx: &mut ViewportEnv<'_>,
    ids: [ObjectId; 2],
) -> Result<()> {
    let center = [128.0, 72.0];
    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Select));
    editor.handle_mouse_move(center, ctx);
    editor.refresh_idle_hover_if_dirty(
        ctx.camera,
        ctx.renderer,
        ctx.assets,
        ctx.options.scene.show_furniture,
        ctx.ui,
    );
    assert!(matches!(
        editor.viewport.hovered_owner,
        Some(SceneOwner::Placed(_))
    ));
    click(editor, ctx, center);
    let first = editor.session.selection.primary().expect("first click");
    click(editor, ctx, center);
    let second = editor
        .session
        .selection
        .primary()
        .expect("overlapping click");
    assert!(ids.contains(&first) && ids.contains(&second) && first != second);

    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Move));
    for visible in [true, false, true] {
        ctx.options.scene.show_furniture = visible;
        let mut frame = editor.build_overlay_frame(ctx.camera, ctx.options.scene.show_furniture);
        assert_eq!(
            frame.selected_owners.contains(&SceneOwner::Placed(second)),
            visible
        );
        assert_eq!(frame.hovered_owner.is_some(), visible);
        assert_eq!(
            editor
                .build_gizmo_overlay_state(ctx.camera, ctx.options.scene.show_furniture)
                .is_some(),
            visible
        );
        assert_eq!(editor.session.selection.primary(), Some(second));
        // Isolate the selected outline from the hover brackets on the overlapping model.
        frame.hovered_owner = None;
        let before = editor.library.repo.root().join("before.png");
        let after = editor.library.repo.root().join("after.png");
        ctx.renderer.render(ctx.camera, *ctx.options)?;
        crate::screenshot::save_renderer_png(ctx.renderer, &before)?;
        editor.render_overlay(ctx.renderer, ctx.assets, ctx.camera, &frame)?;
        crate::screenshot::save_renderer_png(ctx.renderer, &after)?;
        assert_eq!(
            std::fs::read(before)? != std::fs::read(after)?,
            visible,
            "the selected outline must change the present texture only when furniture is visible"
        );
    }
    verify_gizmo_capture(editor, ctx);

    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Select));
    editor.session.selection.clear();
    editor.handle_mouse_button(center, MouseBtn::Left, true, KeyMods::default(), ctx);
    ctx.options.scene.show_furniture = false;
    editor.handle_mouse_button(center, MouseBtn::Left, false, KeyMods::default(), ctx);
    assert!(
        editor.session.selection.primary().is_none(),
        "hidden before mouse release"
    );
    editor.handle_mouse_move(center, ctx);
    editor.refresh_idle_hover_if_dirty(
        ctx.camera,
        ctx.renderer,
        ctx.assets,
        ctx.options.scene.show_furniture,
        ctx.ui,
    );
    assert!(
        editor.viewport.hovered_owner.is_none() && editor.viewport.hovered_gizmo_handle.is_none()
    );
    click(editor, ctx, center);
    assert!(editor.viewport.last_click_hits.is_empty());
    assert!(editor.session.selection.primary().is_none());
    assert_eq!(editor.ui_state.dock.bottom_tab, BottomDockTab::Fixtures);

    for visible in [false, true] {
        ctx.options.scene.show_furniture = visible;
        editor.handle_mouse_button([0.0, 0.0], MouseBtn::Left, true, KeyMods::default(), ctx);
        editor.handle_mouse_move([255.0, 143.0], ctx);
        editor.handle_mouse_button(
            [255.0, 143.0],
            MouseBtn::Left,
            false,
            KeyMods::default(),
            ctx,
        );
        assert!(
            ids.iter()
                .all(|id| editor.session.selection.ordered_ids().contains(id) == visible)
        );
    }
    Ok(())
}

#[test]
fn sqpack_758_viewport_visibility_matches_mouse_input_and_editor_overlays() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)?;
    let (&catalog_id, _) = housing
        .furniture
        .iter()
        .filter(|(_, row)| {
            row.employment_npc_list_id().is_none()
                && row.model_key > 0
                && assets.exists(&row.sgb_path())
        })
        .min_by_key(|(id, row)| (row.model_key, **id))
        .expect("installed indoor furniture");
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(342);
    let ids = [doc.allocate_object_id(), doc.allocate_object_id()];
    for id in ids {
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id,
            ..Default::default()
        });
    }
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new_interactive(None, 256, 144, &mut assets, &scene)?;
    let (min, max) = renderer
        .owner_world_aabb(SceneOwner::Placed(ids[0]).to_owner_tag())
        .expect("placed model");
    let target = (min + max) * 0.5;
    let mut camera = Camera::look_at(target + Vec3::new(0.0, 3.0, 3.0), target);
    let mut options = RenderOptions {
        atmosphere: crate::renderer::AtmosphereOptions {
            is_indoor: true,
            ..Default::default()
        },
        ..Default::default()
    };
    renderer.render(&camera, options)?;
    let _class = crate::tests::fixtures::NATIVE_WINDOW_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let window = NativeWindow::create_with_mode(256, 144, false, (256, 144))?;
    let mut ui = UiOverlay::new(renderer.present_ui_targets().0)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "mirage-viewport-visibility-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&root)?;
    let repo = PresetRepository::open(root.clone())?;
    let mut editor = EditorRuntime::new(&assets, repo, doc, 256, 144, &AppSettings::default());
    editor.live.sync_from_scene(&scene);
    verify_viewport(
        &mut editor,
        &mut ViewportEnv {
            hwnd: window.hwnd,
            drag: &DragState::default(),
            renderer: &mut renderer,
            assets: &mut assets,
            camera: &mut camera,
            options: &mut options,
            ui: &mut ui,
            camera_locked: false,
        },
        ids,
    )?;
    renderer.finish_gpu()?;
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn stage2_sqpack_context_switch_publishes_ghost_and_hit_reset_only_on_success() -> Result<()> {
    use crate::window::editor_bridge::CommandDispatchEnv;
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(342);
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new_interactive(None, 176, 96, &mut assets, &scene)?;
    let _class = crate::tests::fixtures::NATIVE_WINDOW_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let window = NativeWindow::create_with_mode(176, 96, false, (176, 96))?;
    let mut ui = UiOverlay::new(renderer.present_ui_targets().0)?;
    let mut camera = Camera::look_at(Vec3::new(0.0, 2.0, 4.0), Vec3::ZERO);
    let mut options = RenderOptions::default();
    let mut settings = AppSettings::default();
    let root = std::env::temp_dir().join(format!(
        "mirage-stage2-context-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let repo = PresetRepository::open(root.clone())?;
    let mut editor = EditorRuntime::new(&assets, repo, doc, 176, 96, &settings);
    editor.live.sync_from_scene(&scene);
    let other = editor.library.repo.create_blank(
        "Other".into(),
        HouseSize::Small,
        editor.session.document.shell.district,
        5,
    )?;
    let mut dispatch = |editor: &mut EditorRuntime, cmd| {
        editor.dispatch_ui_commands(
            vec![cmd],
            CommandDispatchEnv {
                hwnd: window.hwnd,
                drag: &DragState::default(),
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
    let (failed_preserved, switched_clean, resized_clean) =
        verify_pointer_transition(&mut editor, &mut dispatch, &other.meta.id)?;
    verify_design_history_and_resume(&mut editor, &mut dispatch)?;
    let mut state = crate::window::WindowState {
        quit: false,
        window_active: true,
        limit_inactive_fps: false,
        limit_idle_fps: false,
        last_user_activity: std::time::Instant::now(),
        idle_fps_active: false,
        ambient_only_frame: false,
        ambient_fps_active: false,
        size_explicit: true,
        camera,
        sprint: Default::default(),
        options,
        cli_render: Default::default(),
        settings_writer: crate::window::SettingsWriter::new(&settings, false),
        settings,
        previous_window: (false, None),
        settings_save_now: false,
        last_title: String::new(),
        last_toast_id: None,
        force_redraw: true,
        screenshot_requested: false,
        pending_window_cmd: None,
        ui,
        editor,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pair_capture_requested: false,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        debug_compare: crate::debug_compare::DebugCompareState::new(
            renderer.present_ui_targets().0,
            Default::default(),
        )?,
        #[cfg(any(debug_assertions, feature = "debug-compare"))]
        pending_dropped_ref: None,
    };
    verify_context_shortcuts(&mut state, &window, &mut renderer, &mut assets);

    renderer.finish_gpu()?;
    std::fs::remove_dir_all(root)?;
    assert!(
        failed_preserved && switched_clean && resized_clean,
        "failed transition retained state={failed_preserved}, successful open cleared UI resume/hits={switched_clean}, SetShellSizeDistrict cleared ghost={resized_clean}"
    );
    Ok(())
}

fn verify_pointer_transition(
    editor: &mut EditorRuntime,
    dispatch: &mut impl FnMut(&mut EditorRuntime, crate::ui::editor::EditorUiCommand),
    other: &crate::editor::document::PresetId,
) -> Result<(bool, bool, bool)> {
    use crate::housing_scene::ids::ZoneScope;
    use crate::ui::editor::{AppearanceCmd, CatalogCmd, EditorUiCommand, PresetCmd, WorkspaceCmd};
    let arm = || {
        EditorUiCommand::Catalog(CatalogCmd::ArmPlacementGhost {
            scope: ZoneScope::Interior,
            catalog_id: 1,
            item_id: 6601,
        })
    };
    dispatch(editor, arm());
    assert!(editor.active_ghost().is_some());
    let hit = ObjectId::new(1).unwrap();
    editor.viewport.last_click_hits.push(hit);
    editor.ui_state.outliner.last_clicked_id = Some(hit);
    editor
        .session
        .history
        .begin_gesture("in progress", &editor.session.selection)?;
    let document = editor.session.document.clone();
    dispatch(
        editor,
        EditorUiCommand::Workspace(WorkspaceCmd::SetActiveScope(ZoneScope::Exterior)),
    );
    let failed_preserved = editor.active_ghost().is_some()
        && editor.session.document == document
        && editor.ui_state.outliner.last_clicked_id == Some(hit)
        && editor.viewport.last_click_hits == [hit];
    editor
        .session
        .history
        .cancel_gesture(&mut editor.session.document, &mut editor.session.selection)?;
    dispatch(editor, arm());
    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::MouseDown {
            btn: MouseBtn::Left,
            px: [10.0; 2],
            mods: KeyMods::default(),
            ui_wants_pointer: true,
            gizmo_hit: None,
            object_hit: None,
            orbit_pivot: [0.0; 3],
            orbit_distance: 5.0,
        });
    dispatch(
        editor,
        EditorUiCommand::Preset(PresetCmd::OpenPreset(other.clone())),
    );
    assert_eq!(editor.session.document.meta.id, *other);
    let effects = editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::MouseUp {
            btn: MouseBtn::Left,
            px: [10.0; 2],
            mods: KeyMods::default(),
        });
    let switched_clean = editor.active_ghost().is_none()
        && editor.ui_state.outliner.last_clicked_id.is_none()
        && editor.viewport.last_click_hits.is_empty()
        && !effects
            .iter()
            .any(|effect| matches!(effect, ArbitrationEffect::GhostResume(_)));
    dispatch(editor, arm());
    let district = editor.session.document.shell.district;
    dispatch(
        editor,
        EditorUiCommand::Appearance(AppearanceCmd::SetShellSizeDistrict {
            size: HouseSize::Apartment,
            district,
        }),
    );
    let resized_clean = editor.session.document.shell.size == HouseSize::Apartment
        && editor.active_ghost().is_none();
    Ok((failed_preserved, switched_clean, resized_clean))
}

fn verify_design_history_and_resume(
    editor: &mut EditorRuntime,
    dispatch: &mut impl FnMut(&mut EditorRuntime, crate::ui::editor::EditorUiCommand),
) -> Result<()> {
    use crate::editor::designs::build_design_from_objects;
    use crate::editor::document::PresetId;
    use crate::housing_scene::ids::ZoneScope;
    use crate::ui::editor::{DesignCmd, EditorUiCommand, WorkspaceCmd};
    let obj = PlacedObject {
        catalog_id: 1,
        item_id: 6601,
        ..Default::default()
    };
    let mut design = build_design_from_objects(
        PresetId::new("indoor-chair")?,
        "Chair".into(),
        ZoneScope::Interior,
        &[obj],
        1,
    )?;
    editor.library.design_repo.save(&design)?;
    let valid = design.id.clone();
    design.id = PresetId::new("mismatched")?;
    design.items[0].item_id = 6686;
    editor.library.design_repo.save(&design)?;
    dispatch(
        editor,
        EditorUiCommand::Design(DesignCmd::ArmDesignGhost(design.id.clone())),
    );
    assert!(editor.active_ghost().is_none());
    design.id = PresetId::new("yard-furniture")?;
    design.scope = ZoneScope::Exterior;
    editor.library.design_repo.save(&design)?;
    dispatch(
        editor,
        EditorUiCommand::Design(DesignCmd::ArmDesignGhost(design.id)),
    );
    assert!(editor.active_ghost().is_none());
    dispatch(
        editor,
        EditorUiCommand::Design(DesignCmd::ArmDesignGhost(valid.clone())),
    );
    assert!(editor.active_ghost().is_some());
    for (undo, expected) in [(true, HouseSize::Small), (false, HouseSize::Apartment)] {
        dispatch(
            editor,
            EditorUiCommand::Design(DesignCmd::ArmDesignGhost(valid.clone())),
        );
        editor
            .viewport
            .arbitrator
            .handle(ArbitrationEvent::MouseDown {
                btn: MouseBtn::Middle,
                px: [10.0; 2],
                mods: KeyMods::default(),
                ui_wants_pointer: false,
                gizmo_hit: None,
                object_hit: None,
                orbit_pivot: [0.0; 3],
                orbit_distance: 5.0,
            });
        dispatch(
            editor,
            if undo {
                EditorUiCommand::Workspace(WorkspaceCmd::Undo)
            } else {
                EditorUiCommand::Workspace(WorkspaceCmd::Redo)
            },
        );
        assert_eq!(editor.session.document.shell.size, expected);
        let effects = editor
            .viewport
            .arbitrator
            .handle(ArbitrationEvent::MouseUp {
                btn: MouseBtn::Middle,
                px: [10.0; 2],
                mods: KeyMods::default(),
            });
        assert!(
            editor.active_ghost().is_none()
                && !effects
                    .iter()
                    .any(|effect| matches!(effect, ArbitrationEffect::GhostResume(_)))
        );
        assert!(editor.library.designs.iter().any(|d| d.id == valid));
    }
    Ok(())
}

fn verify_context_shortcuts(
    state: &mut crate::window::WindowState,
    window: &NativeWindow,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
) {
    use crate::ui::editor::{DesignCmd, EditorUiCommand};
    use crate::window::{actions, frame, wndproc::InputEvent};
    for (key, shift, expected) in [
        (b'Z', false, HouseSize::Small),
        (b'Y', false, HouseSize::Apartment),
        (b'Z', false, HouseSize::Small),
        (b'Z', true, HouseSize::Apartment),
    ] {
        let id = crate::editor::document::PresetId::new("indoor-chair").unwrap();
        frame::dispatch_editor_commands(
            state,
            window,
            renderer,
            assets,
            vec![EditorUiCommand::Design(DesignCmd::ArmDesignGhost(id))],
        );
        state.editor.library.designs.clear();
        state.camera.pos.x += 42.0;
        for down in [true, false] {
            actions::apply(
                state,
                window,
                renderer,
                assets,
                InputEvent::Key {
                    vk: u16::from(key),
                    down,
                    repeat: false,
                    modifiers: [shift, true, false],
                },
            );
        }
        assert_eq!(state.editor.session.document.shell.size, expected);
        assert!(state.editor.active_ghost().is_none() && !state.editor.library.designs.is_empty());
        assert_eq!(state.camera.pos, Camera::default().pos);
    }
}
