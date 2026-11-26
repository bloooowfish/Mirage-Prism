use super::*;
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::scene::Scene;
use crate::tests::fixtures::game_dir;
use std::cell::RefCell;

#[derive(Default)]
struct Trace {
    active: bool,
    limit: usize,
    target: Option<bool>,
    submitted: [Vec<(ApricotRenderBucket, usize)>; 2],
    maps: [usize; 2],
}
thread_local! { static TRACE: RefCell<Trace> = RefCell::default(); }
pub(super) fn override_budget() -> Option<usize> {
    TRACE.with_borrow(|t| t.active.then_some(t.limit))
}
pub(super) struct Record;
pub(super) fn enter_command(gbuffer: bool) -> Record {
    TRACE.with_borrow_mut(|t| {
        if t.active {
            t.target = Some(gbuffer)
        }
    });
    Record
}
impl Drop for Record {
    fn drop(&mut self) {
        TRACE.with_borrow_mut(|t| t.target = None);
    }
}
pub(super) fn mapped() {
    TRACE.with_borrow_mut(|t| {
        if let Some(target) = t.target {
            t.maps[usize::from(target)] += 1;
        }
    });
}
pub(super) fn issued(gbuffer: bool, bucket: ApricotRenderBucket, index: usize) {
    TRACE.with_borrow_mut(|t| {
        if t.active {
            t.submitted[usize::from(gbuffer)].push((bucket, index));
        }
    });
}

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
    let scene = Scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
    let mut renderer = Renderer::new(None, 256, 144, &mut assets, &scene)?;
    let camera = Camera::look_at(Vec3::new(0., 3.2, 10.5), Vec3::new(0., 2.5, -6.));
    let options = RenderOptions {
        is_indoor: true,
        enable_auto_exposure: false,
        ..Default::default()
    };
    let early = ApricotRenderBucket::Pass6PostComposite;
    let late = ApricotRenderBucket::Pass11MainVfx;
    assert!(
        renderer.vfx.decal_draws.len() >= 9,
        "fixture provides enough retail emitters"
    );
    for (i, d) in renderer.vfx.decal_draws.iter_mut().enumerate() {
        d.gbuffer_decal = i % 3 == 0;
        d.render_bucket = if i % 3 == 1 { early } else { late };
    }
    let device = renderer.present_ui_targets().0.clone();
    let vfx = &mut renderer.vfx;
    for d in vfx.decal_draws.iter().filter(|d| d.gbuffer_decal) {
        let req = super::submit_native::build_apricot_request(&d.desc, &d.extra, false, 0, false);
        vfx.native_apricot.prepare_variant(
            &device,
            super::native_apricot::ApricotShpkKind::GBufferDecal,
            req,
        )?;
    }
    (
        vfx.bucket_mask,
        vfx.bucket_hdr_copy_mask,
        vfx.has_gbuffer_decals_flag,
    ) = super::prepare::compute_vfx_masks(&vfx.model_draws, &vfx.quad_emitters, &vfx.decal_draws);
    renderer.set_synthetic_elapsed(Some(0.25));
    let mut draw = |limit| -> anyhow::Result<_> {
        // Use an identical current-frame visibility input in both runs.
        renderer.scene_gpu.hiz.invalidate();
        TRACE.with_borrow_mut(|t| {
            *t = Trace {
                active: true,
                limit,
                ..Default::default()
            }
        });
        renderer.render(&camera, options)?;
        renderer.finish_gpu()?;
        Ok((
            TRACE.with_borrow_mut(std::mem::take),
            renderer.decal_stats(),
        ))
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
        [14, 14],
        "one immutable parameter buffer avoids a Map for each submitted decal"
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
