use super::*;
use crate::assets::avfx::AvfxParticleKind;

fn plan(
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
    alpha: f32,
    max: usize,
) -> Vec<NativeModelDraw> {
    let camera = ModelFrame {
        elapsed_sec: 0.5,
        camera_pos: Vec3::Z,
        cam_right: Vec3::X,
        cam_up: Vec3::Y,
    };
    let model = ModelEmitter {
        index: 4,
        desc,
        pool,
        base_world: Mat4::IDENTITY,
        tint: [1.; 4],
        phase: 0.,
        alpha_scale: alpha,
        has_dist_texture: false,
    };
    let mut out = Vec::new();
    append_model_draws(&mut out, max, &camera, &model);
    out
}

impl crate::tests::logic::regressions::ModelParticles {
    pub(crate) fn particle_model_draw_counts_order_life_and_budget() {
        let desc = AvfxParticleDesc {
            life_frames: 30.,
            ..Default::default()
        };
        let mut pool = EmitterPoolState::new(&desc, 1, 1234);
        pool.is_persistent = false;
        let mut sample = pool.particles[0].clone();
        sample.life_sec = 1.;
        for n in [0, 1, 7, 2049] {
            pool.particles = (0..n)
                .map(|i| {
                    let mut p = sample.clone();
                    p.pos_local.x = i as f32;
                    p.age_sec = (i % 7) as f32 / 7.;
                    p
                })
                .collect();
            let cmds = plan(&desc, &pool, 1., 2048);
            assert_eq!(cmds.len(), n.min(2048));
            for (i, cmd) in cmds.iter().enumerate() {
                assert_eq!(cmd.world_mat.w_axis.x, i as f32);
                assert_eq!(cmd.frame, (i % 7) as f32 / 7. * 30.);
                assert_eq!(cmd.md_idx, 4);
            }
            assert!(plan(&desc, &pool, 0., 2048).is_empty());
        }
        pool.is_persistent = true;
        pool.particles.clear();
        assert_eq!(plan(&desc, &pool, 1., 2048).len(), 1);
        assert!(plan(&desc, &pool, 1., 0).is_empty());
    }
}

#[test]
fn retail_models_emit_a_draw_for_each_visible_simulated_particle() {
    use crate::{
        assets::{GameAssets, avfx::parse_avfx},
        scene::{InteriorOverrides, Scene},
    };
    use std::{collections::BTreeSet, path::Path};
    let game = Path::new(crate::cli::DEFAULT_GAME_DIR);
    let db = Path::new(crate::cli::DEFAULT_DB_PATH);
    if !game.exists() || !db.exists() {
        return;
    }
    let mut assets = GameAssets::open(game).unwrap();
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();
    let paths: BTreeSet<_> = scene.vfx_instances.iter().map(|v| &v.asset_path).collect();
    let mut models = 0;
    let mut multi = 0;
    let mut max_alive = 0;
    for path in &paths {
        let parsed = parse_avfx(&assets.read_bytes(path).unwrap());
        for desc in parsed
            .prepared_particles()
            .filter(|d| matches!(d.kind, AvfxParticleKind::Model { .. }))
        {
            models += 1;
            let mut pool = EmitterPoolState::new(desc, 1, 1234);
            for _ in 0..240 {
                pool.step_one_tick(desc);
            }
            if pool.is_persistent {
                continue;
            }
            max_alive = max_alive.max(pool.particles.len());
            let cmds = plan(desc, &pool, 1., 2048);
            assert!(cmds.len() <= pool.particles.len());
            if pool.particles.len() > 1 {
                multi += 1;
            }
            let expected: usize = pool
                .particles
                .iter()
                .map(|p| {
                    let mut single = pool.clone();
                    single.particles = vec![p.clone()];
                    plan(desc, &single, 1., 2048).len()
                })
                .sum();
            assert_eq!(cmds.len(), expected, "{path}");
        }
    }
    println!(
        "AVFX estate assets={} models={models} multi={multi} peak={max_alive}",
        paths.len()
    );
    assert!(multi > 0 && max_alive > 1);
}

#[test]
fn parent_color_snapshot_and_live_mode_use_different_owner_frames() {
    use crate::assets::avfx::{ColorInheritance, EmitterColor, ParentColorSource};
    use std::sync::Arc;
    let mut color = EmitterColor::default();
    color.alpha.keys = vec![(0., 0.), (10., 1.)];
    let source = ParentColorSource {
        mode: ColorInheritance::AtBirth,
        color: Arc::new(color),
        start: 0.,
        loop_start: 0.,
        loop_end: 0.,
    };
    let mut desc = AvfxParticleDesc {
        parent_colors: vec![source],
        ..Default::default()
    };
    let mut pool = EmitterPoolState::new(&desc, 1, 7);
    pool.emitter_age_frames = 8.;
    let mut p = pool.particles[0].clone();
    p.emitter_frame_at_birth = 2.;
    assert_eq!(
        pool.parent_tint(&desc, [1.; 4], Some(&p)),
        [1., 1., 1., 0.2]
    );
    desc.parent_colors[0].mode = ColorInheritance::Live;
    assert_eq!(
        pool.parent_tint(&desc, [1.; 4], Some(&p)),
        [1., 1., 1., 0.8]
    );
}
