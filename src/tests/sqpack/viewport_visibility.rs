use anyhow::Result;

use super::*;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::scene::Scene;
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
        .compute_gizmo_basis(ctx.camera, ctx.options.show_furniture)
        .unwrap();
    let px = crate::editor::gizmo::project_world_to_viewport(vp, size, basis.origin).unwrap();
    editor.handle_mouse_move(px, ctx);
    assert!(editor.hovered_gizmo_handle.is_some());
    let before = editor.session.document.interior.furniture.clone();
    editor.handle_mouse_button(px, MouseBtn::Left, true, KeyMods::default(), ctx);
    assert!(editor.active_gizmo_drag.is_some());
    let moved = [px[0] + 20.0, px[1]];
    editor.handle_mouse_move(moved, ctx);
    assert_ne!(editor.session.document.interior.furniture, before);
    ctx.options.show_furniture = false;
    editor.handle_mouse_button(moved, MouseBtn::Left, false, KeyMods::default(), ctx);
    assert!(editor.active_gizmo_drag.is_none());
    assert_eq!(editor.session.document.interior.furniture, before);
    editor.handle_mouse_move(px, ctx);
    assert!(editor.hovered_gizmo_handle.is_none());
    ctx.options.show_furniture = true;
}

fn verify_viewport(
    editor: &mut EditorRuntime,
    ctx: &mut ViewportEnv<'_>,
    ids: [ObjectId; 2],
) -> Result<()> {
    let center = [128.0, 72.0];
    editor
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Select));
    editor.handle_mouse_move(center, ctx);
    assert!(matches!(editor.hovered_owner, Some(SceneOwner::Placed(_))));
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
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Move));
    for visible in [true, false, true] {
        ctx.options.show_furniture = visible;
        let mut frame =
            editor.build_overlay_frame(ctx.camera, ctx.renderer, ctx.options.show_furniture);
        assert_eq!(
            frame.selected_owners.contains(&SceneOwner::Placed(second)),
            visible
        );
        assert_eq!(frame.hovered_owner.is_some(), visible);
        assert_eq!(
            editor
                .build_gizmo_overlay_state(ctx.camera, ctx.options.show_furniture)
                .is_some(),
            visible
        );
        assert_eq!(editor.session.selection.primary(), Some(second));
        // Isolate the selected outline from the hover brackets on the overlapping model.
        frame.hovered_owner = None;
        let before = editor.repo.root().join("before.png");
        let after = editor.repo.root().join("after.png");
        ctx.renderer.render(ctx.camera, *ctx.options)?;
        ctx.renderer.save_png(&before)?;
        ctx.renderer
            .render_editor_overlay(ctx.assets, ctx.camera, &frame)?;
        ctx.renderer.save_png(&after)?;
        assert_eq!(
            std::fs::read(before)? != std::fs::read(after)?,
            visible,
            "the selected outline must change the present texture only when furniture is visible"
        );
    }
    verify_gizmo_capture(editor, ctx);

    editor
        .arbitrator
        .handle(ArbitrationEvent::SetTool(EditTool::Select));
    editor.session.selection.clear();
    editor.handle_mouse_button(center, MouseBtn::Left, true, KeyMods::default(), ctx);
    ctx.options.show_furniture = false;
    editor.handle_mouse_button(center, MouseBtn::Left, false, KeyMods::default(), ctx);
    assert!(
        editor.session.selection.primary().is_none(),
        "hidden before mouse release"
    );
    editor.handle_mouse_move(center, ctx);
    assert!(editor.hovered_owner.is_none() && editor.hovered_gizmo_handle.is_none());
    click(editor, ctx, center);
    assert!(editor.last_click_hits.is_empty());
    assert!(editor.session.selection.primary().is_none());
    assert_eq!(editor.ui_state.bottom_tab, BottomDockTab::Fixtures);

    for visible in [false, true] {
        ctx.options.show_furniture = visible;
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
    if !game_dir().exists() {
        return Ok(());
    }
    let mut assets = GameAssets::open(game_dir())?;
    let (&catalog_id, _) = assets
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
    let scene = Scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new_interactive(None, 256, 144, &mut assets, &scene)?;
    let (min, max) = renderer
        .owner_world_aabb(SceneOwner::Placed(ids[0]))
        .expect("placed model");
    let target = (min + max) * 0.5;
    let mut camera = Camera::look_at(target + Vec3::new(0.0, 3.0, 3.0), target);
    let mut options = RenderOptions {
        is_indoor: true,
        ..Default::default()
    };
    renderer.render(&camera, options)?;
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
    let mut editor =
        EditorRuntime::new(&assets, repo, doc, None, 256, 144, &AppSettings::default());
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
