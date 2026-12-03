use glam::Vec3;

use crate::assets::avfx::ApricotRenderBucket;
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::vfx::decal_trace;
use crate::renderer::{AtmosphereOptions, PostFxOptions, RenderOptions, Renderer, camera::Camera};
use crate::tests::fixtures::game_dir;

#[test]
fn stage4_actual_hdr_buckets_share_two_draws_and_gbuffer_has_its_own_two() -> anyhow::Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = crate::assets::GameAssets::open(game_dir())?;
    let mut doc = PresetDocument::default();
    for n in 0..3 {
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id: 1547,
            transform: Transform3D {
                pos: [n as f32 * 0.3, 0., -2.],
                rotation_rad: 0.,
            },
            ..Default::default()
        });
    }
    let scene =
        crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new(None, 256, 144, &mut assets, &scene)?;
    let camera = Camera::look_at(Vec3::new(0., 3.2, 10.5), Vec3::new(0., 2.5, -6.));
    let options = RenderOptions {
        atmosphere: AtmosphereOptions {
            is_indoor: true,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_auto_exposure: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let early = ApricotRenderBucket::Pass6PostComposite;
    let late = ApricotRenderBucket::Pass11MainVfx;
    renderer.stage4_prepare_mixed_decal_budget_test(early, late)?;
    renderer.set_synthetic_elapsed(Some(0.25));
    let mut draw = |limit| -> anyhow::Result<_> {
        // Use an identical current-frame visibility input in both runs.
        renderer.invalidate_hiz_for_test();
        decal_trace::start(limit);
        renderer.render(&camera, options)?;
        renderer.finish_gpu()?;
        Ok((decal_trace::take(), renderer.decal_stats()))
    };
    let (uncapped, _) = draw(usize::MAX)?;
    assert!(
        uncapped.submitted[0].iter().any(|(b, _)| *b == early)
            && uncapped.submitted[0].iter().any(|(b, _)| *b == late)
    );
    assert!(uncapped.submitted.iter().all(|pass| pass.len() > 2));
    let (trace, stats) = draw(2)?;
    let counts = trace.submitted.each_ref().map(Vec::len);
    assert_eq!(
        counts,
        [2, 2],
        "actual HDR (all buckets) and G-buffer DrawIndexed counts, mapped={:?}",
        trace.maps
    );
    assert_eq!(
        trace.maps,
        [8, 8],
        "immutable cb_ps_decal_specific plus VfxCbCache deduplication cut two-decal maps to 5 + 3"
    );
    for (i, pass) in [stats.hdr, stats.gbuffer].into_iter().enumerate() {
        assert_eq!((pass.submitted, pass.cb_maps), (counts[i], trace.maps[i]));
        assert_eq!(pass.eligible, uncapped.submitted[i].len());
        assert_eq!(pass.budget_dropped, pass.eligible - 2);
    }
    assert!(
        trace.submitted[0].windows(2).all(|pair| pair[0] <= pair[1]),
        "retained HDR draws keep their blend/bucket order"
    );
    Ok(())
}
