use anyhow::Result;
use glam::Vec3;

use crate::assets::GameAssets;
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::scene_adapter::SceneInput;
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::tests::fixtures::game_dir;

fn fixture(
    with_water: bool,
) -> Result<(
    GameAssets,
    Renderer,
    HousingLiveRuntime,
    PresetDocument,
    Camera,
)> {
    let mut assets = GameAssets::open(game_dir())?;
    let housing = crate::housing_assets::HousingAssetTables::load(&assets)?;
    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(342);
    let catalog_id = housing
        .furniture
        .iter()
        .filter(|(_, row)| row.model_key == 1 && assets.exists(&row.sgb_path()))
        .map(|(id, _)| *id)
        .min()
        .expect("retail table model 1");
    for x in [0.0, 1.0] {
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id,
            transform: Transform3D {
                pos: [x, 0.0, 0.0],
                ..Default::default()
            },
            ..Default::default()
        });
    }
    if with_water {
        // Retail furniture 49 has a water.shpk surface in fun_b0_m0049_0c.mtrl.
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id: 49,
            ..Default::default()
        });
    }
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let live = HousingLiveRuntime::new(&assets, &scene)?;
    let renderer = Renderer::new_interactive(None, 160, 96, &mut assets, &scene)?;
    let camera = Camera::look_at(Vec3::new(0.0, 4.0, 9.0), Vec3::ZERO);
    Ok((assets, renderer, live, doc, camera))
}

#[test]
fn stage3_water_static_edits_reject_fast_and_late_occlusion_results() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let (mut assets, mut renderer, mut live, doc, camera) = fixture(true)?;
    assert!(renderer.stage3_water_draw_wanted(&camera, false));
    renderer.stage3_check_pending_water_query(&camera)?;
    let scope = ZoneScope::Interior;
    let a = &doc.interior.furniture[0];
    let b = &doc.interior.furniture[1];
    let changes = [
        (
            "move",
            SceneDelta::SetTransform {
                scope,
                id: a.id,
                transform: Transform3D {
                    pos: [-1.0, 0.0, 0.0],
                    ..Default::default()
                },
                teleport: false,
            },
        ),
        (
            "hide",
            SceneDelta::SetHidden {
                scope,
                id: a.id,
                hidden: true,
            },
        ),
        (
            "replace",
            SceneDelta::ReplaceObject(Box::new(ObjectBuildSpec::from_placed(scope, a))),
        ),
        (
            "remove shared instance",
            SceneDelta::RemoveObject { scope, id: a.id },
        ),
        (
            "remove last instance",
            SceneDelta::RemoveObject { scope, id: b.id },
        ),
    ];
    let mut stale = Vec::new();
    for (i, (label, change)) in changes.into_iter().enumerate() {
        renderer.stage3_queue_water_probe(&camera)?;
        // Even-numbered edits have a previously accepted negative. Odd-numbered
        // edits arrive before the pending query is read from the immediate context.
        if i % 2 == 0 {
            renderer.finish_gpu()?;
            assert!(
                renderer.stage3_read_water_probe(&camera, true),
                "{label}: control query"
            );
            assert!(
                !renderer.stage3_water_draw_wanted(&camera, true),
                "{label}: negative control"
            );
            assert!(
                renderer.stage3_water_draw_wanted(&camera, false),
                "{label}: no Hi-Z"
            );
        }
        live.apply_scene_deltas(&mut renderer, &mut assets, &[change], None)?;
        renderer.finish_gpu()?;
        renderer.stage3_read_water_probe(&camera, false);
        assert!(renderer.stage3_water_draw_wanted(&camera, false));
        if renderer.stage3_read_water_probe(&camera, true)
            || !renderer.stage3_water_draw_wanted(&camera, true)
        {
            stale.push(label);
        }
    }
    assert!(
        stale.is_empty(),
        "first valid Hi-Z reused occlusion from before {stale:?}"
    );
    Ok(())
}

#[test]
fn stage3_ao_disabled_or_velocity_only_frames_cold_start_each_depth_source() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let (_, mut renderer, _, _, camera) = fixture(false)?;
    for wet in [false, true] {
        renderer.stage3_reset_ao();
        assert_eq!(renderer.stage3_ao(&camera, 0, true, wet)?, "pack");
        assert_eq!(renderer.stage3_ao(&camera, 1, true, !wet)?, "temporal");
        assert_eq!(renderer.stage3_bound_depth_is_wet(), Some(wet));
        for frame in 2..=3 {
            assert_eq!(renderer.stage3_ao(&camera, frame, false, wet)?, "velocity");
        }
        assert_eq!(renderer.stage3_ao(&camera, 4, true, wet)?, "pack");
        assert_eq!(renderer.stage3_ao(&camera, 5, true, !wet)?, "temporal");
        assert_eq!(renderer.stage3_bound_depth_is_wet(), Some(wet));
        renderer.stage3_idle_ao(&camera, 6)?;
        assert_eq!(renderer.stage3_ao(&camera, 7, true, wet)?, "pack");
        assert_eq!(
            renderer.stage3_ao(&camera, 10, true, wet)?,
            "pack",
            "skipped frame indices"
        );
    }
    Ok(())
}

#[test]
fn stage3_ao_failed_constants_keep_last_output_and_restart_cold() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let (_, mut renderer, _, _, camera) = fixture(false)?;
    assert_eq!(renderer.stage3_ao(&camera, 0, true, true)?, "pack");
    renderer.stage3_fail_ao(&camera, 1)?;
    assert_eq!(
        renderer.stage3_ao(&camera, 1, true, false)?,
        "pack",
        "same-index retry"
    );
    assert_eq!(renderer.stage3_ao(&camera, 2, true, false)?, "temporal");
    assert_eq!(renderer.stage3_ao(&camera, 3, true, false)?, "temporal");
    renderer.resize(192, 112)?;
    assert_eq!(renderer.stage3_ao(&camera, 4, true, false)?, "pack");
    Ok(())
}

#[test]
fn stage3_ao_camera_cut_and_resize_start_with_a_cold_frame() -> Result<()> {
    use crate::renderer::{GtaoQuality, PostFxOptions, RenderOptions};
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let (_, mut renderer, _, _, start) = fixture(false)?;
    let options = RenderOptions {
        postfx: PostFxOptions {
            enable_gtao: true,
            enable_taa: true,
            gtao_quality: GtaoQuality::High,
            ..Default::default()
        },
        ..Default::default()
    };
    let cut = Camera::look_at(start.pos + Vec3::X * 4.0, Vec3::ZERO);
    for (camera, temporal) in [(&start, false), (&start, true), (&cut, false), (&cut, true)] {
        renderer.render(camera, options)?;
        assert_eq!(renderer.stage3_bound_depth_is_wet().is_some(), temporal);
    }
    renderer.resize(190, 110)?;
    for temporal in [false, true] {
        renderer.render(&cut, options)?;
        assert_eq!(renderer.stage3_bound_depth_is_wet().is_some(), temporal);
    }
    Ok(())
}
