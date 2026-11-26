use anyhow::Result;

use crate::assets::GameAssets;
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::Renderer;
use crate::scene::Scene;
use crate::scene::ids::{HouseSize, SceneOwner, ZoneScope};
use crate::tests::fixtures::game_dir;

fn owner_effects(renderer: &Renderer, owner: SceneOwner) -> (Vec<f32>, [usize; 4]) {
    let lights = renderer
        .scene_gpu
        .scene_lights
        .iter()
        .filter(|l| l.owner == owner)
        .map(|l| l.position.y)
        .collect();
    let vfx = &renderer.vfx;
    (
        lights,
        [
            vfx.parent_anims
                .iter()
                .filter(|p| p.alive && p.owner == owner)
                .count(),
            vfx.model_draws.iter().filter(|d| d.owner == owner).count(),
            vfx.quad_emitters
                .iter()
                .filter(|d| d.owner == owner)
                .count(),
            vfx.decal_draws.iter().filter(|d| d.owner == owner).count(),
        ],
    )
}

fn compare_appearance_edit(
    assets: &mut GameAssets,
    renderer: &mut Renderer,
    doc: &PresetDocument,
) -> Result<()> {
    use crate::editor::EditorSession;
    use crate::editor::command::EditOp;
    let mut session = EditorSession::new(doc.clone());
    let row = &doc.interior.furniture[0];
    let op = EditOp::SetCustomData {
        scope: ZoneScope::Interior,
        id: row.id,
        material_item_key: 1,
        sgb_state: 1,
        object_data: row.object_data.clone(),
    };
    let deltas = session.history.execute(
        &mut session.document,
        &session.selection,
        "Change appearance",
        None,
        10,
        vec![op],
    )?;
    assert!(matches!(deltas.as_slice(), [SceneDelta::ReplaceObject(_)]));
    renderer.apply_scene_deltas(assets, &deltas, None)?;
    let scene = Scene::build_from_input(assets, &SceneInput::from_preset(&session.document))?;
    let fresh = Renderer::new_interactive(None, 80, 48, assets, &scene)?;
    let owner = SceneOwner::Placed(row.id);
    let (after, slots) = owner_effects(renderer, owner);
    let (expected, expected_slots) = owner_effects(&fresh, owner);
    assert_eq!(slots, expected_slots);
    assert_eq!(after.len(), expected.len());
    assert!(
        after
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-4)
    );
    fresh.finish_gpu()?;
    let restored = session.undo()?;
    renderer.apply_scene_deltas(assets, &restored, None)
}

#[test]
fn stage3_retained_low_effects_follow_the_next_animation_frame() -> Result<()> {
    use crate::renderer::RenderOptions;
    use crate::scene::AnimChainStep;
    use crate::scene::sgb_timeline::{SgTransformController, SgTransformTimer};
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut doc = PresetDocument::default();
    doc.shell.territory_override = Some(342);
    let id = doc.allocate_object_id();
    let owner = SceneOwner::Placed(id);
    doc.interior.furniture.push(PlacedObject {
        id,
        catalog_id: 766,
        transform: Transform3D {
            pos: [0.0, -20.0, 0.0],
            rotation_rad: 0.0,
        },
        ..Default::default()
    });
    let mut scene = Scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let track = AnimChainStep {
        base_pos: [0.0; 3],
        base_rot: [0.0; 3],
        base_scale: [1.0; 3],
        base_visible: true,
        transform_ctrl: Some(SgTransformController {
            loop_anim: false,
            rotation: None,
            scale: None,
            translation: Some(SgTransformTimer {
                target: [0.0, 25.0, 0.0],
                random_range: 0.0,
                period1_sec: 1.0,
                period2_sec: 0.0,
                repeat_mode: 0,
                curve_mode: 0,
            }),
        }),
        tmfc_tracks: Vec::new(),
        rotation_ctrl: None,
        clock_hand: None,
        color_ctrl: None,
        move_path: None,
        emissive: None,
        light_active: None,
        visibility: None,
        vfx_active: None,
    };
    let light = scene
        .point_lights
        .iter_mut()
        .find(|l| l.owner == owner)
        .expect("low light retained");
    light.anim_chain = vec![track.clone()];
    light.root_world = light.world;
    let vfx = scene
        .vfx_instances
        .iter_mut()
        .find(|v| v.owner == owner)
        .expect("low VFX retained");
    vfx.anim_chain = vec![track];
    vfx.root_world = vfx.world;
    let mut renderer = Renderer::new_interactive(None, 80, 48, &mut assets, &scene)?;
    let options = RenderOptions {
        enable_sgb_anim: true,
        ..Default::default()
    };
    for (time, below) in [(0.0, true), (1.0, false)] {
        renderer
            .scene_gpu
            .update_animated_instances(time, false, options);
        renderer.vfx.update_animated_transforms(time, 12.0, true);
        let light = renderer
            .scene_gpu
            .scene_lights
            .iter()
            .find(|l| l.owner == owner)
            .unwrap();
        let parent = renderer
            .vfx
            .parent_anims
            .iter()
            .find(|p| p.owner == owner && p.alive)
            .unwrap();
        assert_eq!(light.position.y < -12.0, below);
        assert_eq!(parent.cur_eff_world.w_axis.y < -12.0, below);
    }
    let light_idx = renderer
        .scene_gpu
        .scene_lights
        .iter()
        .position(|l| l.owner == owner)
        .unwrap();
    let parent_idx = renderer
        .vfx
        .parent_anims
        .iter()
        .position(|p| p.owner == owner && p.alive)
        .unwrap();
    let light_root = renderer.scene_gpu.scene_lights[light_idx].root_world;
    let effect_root = renderer.vfx.parent_anims[parent_idx].root_world;
    for (time, valid) in [(2.0, false), (3.0, true)] {
        let invalid = glam::Mat4::from_cols_array(&[f32::NAN; 16]);
        renderer.scene_gpu.scene_lights[light_idx].root_world =
            if valid { light_root } else { invalid };
        renderer.vfx.parent_anims[parent_idx].root_world =
            if valid { effect_root } else { invalid };
        renderer
            .scene_gpu
            .update_animated_instances(time, false, options);
        renderer.vfx.update_animated_transforms(time, 12.0, true);
        let light = &renderer.scene_gpu.scene_lights[light_idx];
        let parent = &renderer.vfx.parent_anims[parent_idx];
        assert!(light.world.is_finite() && parent.cur_eff_world.is_finite());
        assert_eq!((light.visible, parent.visible), (valid, valid));
    }
    renderer.finish_gpu()
}

#[test]
fn stage3_move_replace_spawn_and_full_build_preserve_owner_effects_at_depth() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(342);
    let mut scene = Scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new_interactive(None, 80, 48, &mut assets, &scene)?;
    for catalog_id in [766, 1194, 111] {
        let id = doc.allocate_object_id();
        let obj = PlacedObject {
            id,
            catalog_id,
            ..Default::default()
        };
        let mut spec = ObjectBuildSpec::from_placed(ZoneScope::Interior, &obj);
        let owner = SceneOwner::Placed(id);
        renderer.apply_scene_deltas(
            &mut assets,
            &[SceneDelta::AddObject(Box::new(spec.clone()))],
            None,
        )?;
        let (at_zero, slots) = owner_effects(&renderer, owner);
        println!(
            "catalog={catalog_id} lights={} parent/model/quad/decal={slots:?}",
            at_zero.len()
        );
        assert!(at_zero.len() + slots[1..].iter().sum::<usize>() > 0);
        for y in [-20.0, 0.0] {
            let transform = Transform3D {
                pos: [0.0, y, 0.0],
                rotation_rad: 0.0,
            };
            renderer.apply_scene_deltas(
                &mut assets,
                &[
                    SceneDelta::SetTransform {
                        scope: ZoneScope::Interior,
                        id,
                        transform,
                        teleport: true,
                    },
                    SceneDelta::SetStain {
                        scope: ZoneScope::Interior,
                        id,
                        stain: 1,
                    },
                ],
                None,
            )?;
            let (moved, moved_slots) = owner_effects(&renderer, owner);
            assert_eq!(moved_slots, slots);
            assert_eq!(moved.len(), at_zero.len());
            assert!(
                moved
                    .iter()
                    .zip(&at_zero)
                    .all(|(l, z)| (l - z - y).abs() < 1e-4)
            );
            spec.world = transform.to_mat4();
            for deltas in [
                vec![SceneDelta::ReplaceObject(Box::new(spec.clone()))],
                vec![
                    SceneDelta::RemoveObject {
                        scope: ZoneScope::Interior,
                        id,
                    },
                    SceneDelta::AddObject(Box::new(spec.clone())),
                ],
            ] {
                renderer.apply_scene_deltas(&mut assets, &deltas, None)?;
                let (lights, next_slots) = owner_effects(&renderer, owner);
                assert_eq!(next_slots, slots, "VFX rebuild {catalog_id} at {y}");
                assert_eq!(
                    lights.len(),
                    moved.len(),
                    "light rebuild {catalog_id} at {y}"
                );
                assert!(lights.iter().zip(&moved).all(|(l, m)| (l - m).abs() < 1e-4));
            }
            doc.interior.furniture = vec![PlacedObject {
                transform,
                ..obj.clone()
            }];
            scene = Scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
            let fresh = Renderer::new_interactive(None, 80, 48, &mut assets, &scene)?;
            let (fresh_lights, fresh_slots) = owner_effects(&fresh, owner);
            assert_eq!(fresh_lights.len(), moved.len());
            assert!(
                fresh_lights
                    .iter()
                    .zip(&moved)
                    .all(|(l, m)| (l - m).abs() < 1e-4)
            );
            assert_eq!(fresh_slots, slots);
            fresh.finish_gpu()?;
            compare_appearance_edit(&mut assets, &mut renderer, &doc)?;
        }
        renderer.apply_scene_deltas(
            &mut assets,
            &[SceneDelta::RemoveObject {
                scope: ZoneScope::Interior,
                id,
            }],
            None,
        )?;
    }
    renderer.finish_gpu()?;
    Ok(())
}
