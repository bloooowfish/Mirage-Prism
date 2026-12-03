use super::*;
use crate::editor::designs::{PlacementTarget, build_design_from_objects};
use crate::editor::document::PresetId;
use crate::housing_scene::ids::HousingDistrict;
use crate::scene::collision::ShellCollisionData;
use crate::ui::editor::{EditorUiCommand, TransformCmd};
use crate::window::editor_bridge::CommandDispatchEnv;

fn dispatch(editor: &mut EditorRuntime, ctx: &mut ViewportEnv<'_>, cmd: EditorUiCommand) {
    editor.dispatch_ui_commands(
        vec![cmd],
        CommandDispatchEnv {
            hwnd: ctx.hwnd,
            drag: ctx.drag,
            renderer: ctx.renderer,
            assets: ctx.assets,
            camera: ctx.camera,
            options: ctx.options,
            cli_render: &mut Default::default(),
            ui: ctx.ui,
            limit_inactive_fps: &mut false,
            limit_idle_fps: &mut false,
            settings: &mut AppSettings::default(),
            settings_save_now: &mut false,
            pending_window_cmd: &mut None,
            quit: &mut false,
        },
    );
}

fn check_drags(editor: &mut EditorRuntime, ctx: &mut ViewportEnv<'_>, ids: [ObjectId; 2]) {
    let before = editor.session.document.clone();
    let selection = editor.session.selection.snapshot();
    let unrelated = ObjectId::new(999).unwrap();
    editor
        .viewport
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Move));
    for inspector in [false, true] {
        editor
            .viewport
            .moved_ids_pending_wall_attach
            .extend([ids[0], ids[1], unrelated]);
        if inspector {
            dispatch(
                editor,
                ctx,
                EditorUiCommand::Transform(TransformCmd::BeginTransformGesture {
                    label: "Inspector drag".into(),
                }),
            );
            dispatch(
                editor,
                ctx,
                EditorUiCommand::Transform(TransformCmd::PreviewTransformGesture {
                    entries: ids
                        .iter()
                        .map(|&id| {
                            (
                                id,
                                Transform3D {
                                    pos: [1.5, 1.0, 1.5],
                                    rotation_rad: 1.9,
                                },
                            )
                        })
                        .collect(),
                }),
            );
        } else {
            editor.begin_gizmo_drag(GizmoHandle::AxisX, [80.0, 48.0], 7, ctx);
            editor.update_gizmo_drag(GizmoHandle::AxisX, [104.0, 48.0], 7, ctx);
        }
        assert_ne!(
            editor.session.document, before,
            "preview must move the selected furniture"
        );
        editor.session.selection.clear();
        if inspector {
            dispatch(
                editor,
                ctx,
                EditorUiCommand::Transform(TransformCmd::CommitTransformGesture),
            );
        } else {
            editor.commit_gizmo_drag(7, ctx);
        }
        assert_eq!(editor.session.document, before);
        assert_eq!(editor.session.selection.snapshot(), selection);
        assert_eq!(editor.session.history.current_revision(), 0);
        assert!(!editor.session.history.gesture_active() && !editor.session.history.can_undo());
        assert_eq!(
            editor.viewport.moved_ids_pending_wall_attach,
            [unrelated].into_iter().collect()
        );
    }
}

#[test]
fn stage2_sqpack_failed_placement_preserves_new_ghost_and_restores_both_drag_tools() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)?;
    let catalog_id = *housing
        .yard_objects
        .keys()
        .filter(|&&id| {
            housing
                .yard_object_sgb_path(id)
                .is_some_and(|p| assets.exists(&p))
        })
        .min()
        .expect("installed outdoor furnishing");
    let mut doc = PresetDocument::default();
    doc.shell.active_scope = ZoneScope::Exterior;
    doc.shell.size = HouseSize::Small;
    doc.shell.district = HousingDistrict::Mist;
    let ids = [doc.allocate_object_id(), doc.allocate_object_id()];
    for (id, x, yaw) in [(ids[0], -0.6, -0.75), (ids[1], 0.6, 1.3)] {
        doc.scope_objects_mut(ZoneScope::Exterior)
            .push(PlacedObject {
                id,
                catalog_id,
                transform: Transform3D {
                    pos: [x, 0.5, 0.0],
                    rotation_rad: yaw,
                },
                ..Default::default()
            });
    }
    let mut scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    // A plot range disjoint from the exterior's allowed |y| <= 7.0m vertical range has no valid placement.
    scene.shell_collision = ShellCollisionData::default();
    scene
        .shell_collision
        .add_plot_range(glam::Mat4::from_translation(Vec3::Y * 100.0), Vec3::ONE);
    let mut renderer = Renderer::new_interactive(None, 160, 96, &mut assets, &scene)?;
    let mut ui = UiOverlay::new(renderer.present_ui_targets().0)?;
    let root = std::env::temp_dir().join(format!(
        "mirage-placement-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let repo = PresetRepository::open(root.clone())?;
    let mut editor =
        EditorRuntime::new(&assets, repo, doc.clone(), 160, 96, &AppSettings::default());
    editor.live.sync_from_scene(&scene);
    editor.session.select(&ids, SelectionMode::Replace, true);
    let selection = editor.session.selection.snapshot();
    let mut ctx = ViewportEnv {
        hwnd: HWND::default(),
        drag: &DragState::default(),
        renderer: &mut renderer,
        assets: &mut assets,
        camera: &mut Camera::look_at(Vec3::new(0.0, 2.0, 5.0), Vec3::ZERO),
        options: &mut RenderOptions::default(),
        ui: &mut ui,
        camera_locked: false,
    };
    ctx.options.scene.show_furniture = true;
    check_drags(&mut editor, &mut ctx, ids);
    let scope = editor.session.active_scope();
    let design = build_design_from_objects(
        PresetId::new("snap")?,
        "Snap".into(),
        scope,
        doc.scope_objects(scope),
        0,
    )?;
    for target in [
        PlacementTarget::Furniture {
            scope,
            catalog_id,
            item_id: 0,
        },
        PlacementTarget::Design(Box::new(design)),
    ] {
        editor.viewport.placement_target = Some(target.clone());
        let ghost = GhostState {
            yaw_rad: 0.4,
            elev_y: 0.0,
            surface_snap: false,
        };
        editor.place_ghost([80.0, 48.0], ghost, false, &mut ctx);
        assert!(
            editor.viewport.ghost_hover.is_some(),
            "the click must resolve to a valid plane hit before collision rejection"
        );
        assert_eq!(editor.session.document, doc);
        assert_eq!(editor.session.selection.snapshot(), selection);
        assert_eq!(editor.session.history.current_revision(), 0);
        assert!(editor.active_ghost().is_some());
        let retained = editor.viewport.placement_target.as_ref().unwrap();
        match target {
            PlacementTarget::Furniture { .. } => assert!(matches!(retained,
                PlacementTarget::Furniture { scope: actual, catalog_id: id, .. }
                if *actual == scope && *id == catalog_id)),
            PlacementTarget::Design(design) => assert!(retained.is_design(&design.id)),
        }
    }
    renderer.finish_gpu()?;
    std::fs::remove_dir_all(root)?;
    Ok(())
}
