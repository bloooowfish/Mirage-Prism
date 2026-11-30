use std::collections::BTreeSet;

use crate::assets::GameAssets;
use crate::assets::avfx::{AvfxParticleKind, parse_avfx};
use crate::housing_scene::{self, InteriorOverrides};
use crate::renderer::vfx::plan_model_draws_for_test;
use crate::renderer::vfx::sim::EmitterPoolState;
use crate::tests::fixtures::{db_path, game_dir};

#[test]
fn retail_models_emit_a_draw_for_each_visible_simulated_particle() {
    let mut assets = GameAssets::open(game_dir()).unwrap();
    let scene = housing_scene::build_estate(
        &mut assets,
        Some(db_path()),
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
            let cmds_len = plan_model_draws_for_test(desc, &pool, 1., 2048);
            assert!(cmds_len <= pool.particles.len());
            if pool.particles.len() > 1 {
                multi += 1;
            }
            let expected: usize = pool
                .particles
                .iter()
                .map(|p| {
                    let mut single = pool.clone();
                    single.particles = vec![p.clone()];
                    plan_model_draws_for_test(desc, &single, 1., 2048)
                })
                .sum();
            assert_eq!(cmds_len, expected, "{path}");
        }
    }
    println!(
        "AVFX estate assets={} models={models} multi={multi} peak={max_alive}",
        paths.len()
    );
    assert!(multi > 0 && max_alive > 1);
}
