use crate::assets::{
    GameAssets,
    avfx::{AvfxParticleDesc, AvfxParticleKind, ColorInheritance, EmitterColor, ParentColorSource},
};
use crate::renderer::{
    culling::Frustum,
    gpu_cache::GpuCache,
    gpu_context::GpuDeviceAndTargets,
    vfx::{
        DecalPass, DecalView, VfxDecalDraw, VfxExtraTexSrvs, VfxRenderer, sim::EmitterPoolState,
    },
};
use crate::scene::OwnerTag;
use crate::tests::core_fixtures::game_dir;
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::sync::Arc;

fn with_renderer(f: impl FnOnce(&mut VfxRenderer)) -> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let graphics = GpuDeviceAndTargets::new(None, 64, 64, None, &crate::diag::NoopDiagSink, None)?;
    let mut gpu = GpuCache::new(&graphics.device)?;
    let mut vfx = VfxRenderer::new(&graphics.device, &mut assets, &mut gpu, &[], 64, 64)?;
    f(&mut vfx);
    Ok(())
}

fn decal(vfx: &VfxRenderer, count: u8, gbuffer: bool, persistent: bool) -> VfxDecalDraw {
    let mut desc = AvfxParticleDesc {
        kind: AvfxParticleKind::Decal {
            gbuffer_decal: gbuffer,
            scaling_scale: 1,
        },
        ..Default::default()
    };
    desc.resolved.spawn_on_start = !persistent;
    desc.resolved.emit_count = count;
    desc.resolved.emit.create_prob = 100.0;
    desc.curves.life_frames = 120.0;
    desc.render.scale = [1.; 2];
    let pool = EmitterPoolState::new_prewarmed(&desc, 1, 123);
    assert_eq!(pool.is_persistent, persistent);
    VfxDecalDraw {
        owner: OwnerTag::WORLD,
        local_in_owner: Mat4::IDENTITY,
        base_world: Mat4::IDENTITY,
        inst_world: Mat4::IDENTITY,
        world_origin: Vec3::ZERO,
        bound_radius: 1.,
        gbuffer_decal: gbuffer,
        scaling_scale: 1.,
        tc1_srv: vfx.white_srv.clone(),
        extra: VfxExtraTexSrvs::default(),
        render_bucket: desc.render.render_bucket,
        tint_rgba: [1.; 4],
        from_furniture: false,
        is_chandelier: false,
        parent_anim_idx: None,
        binder_vec: Vec3::ZERO,
        static_emit_mat: Mat4::IDENTITY,
        base_visible: true,
        editor_hidden: false,
        visible: true,
        phase: 0.,
        seed: 123,
        pool,
        desc,
        cached_variant: None,
    }
}

fn collect(vfx: &mut VfxRenderer, gbuffer: bool) {
    let frustum = Frustum::from_view_proj(Mat4::IDENTITY);
    vfx.collect_decals(
        DecalView {
            camera_pos: Vec3::ZERO,
            frustum: &frustum,
            hiz: None,
            level_scale: 1.,
            elapsed_sec: 0.,
            show_furniture: true,
        },
        if gbuffer {
            DecalPass::GBuffer
        } else {
            DecalPass::Hdr(None)
        },
    );
}

#[test]
fn stage4_sqpack_decal_pools_have_zero_one_two_per_pass_and_one_persistent_projection() -> Result<()>
{
    with_renderer(|vfx| {
        let mut counts = Vec::new();
        for gbuffer in [false, true] {
            for n in [0, 1, 2] {
                let draw = decal(vfx, n, gbuffer, false);
                assert_eq!(draw.pool.particles.len(), usize::from(n));
                vfx.decal_draws = vec![draw];
                collect(vfx, gbuffer);
                counts.push(vfx.decal_cmd_scratch.len());
            }
            let mut draw = decal(vfx, 1, gbuffer, true);
            draw.pool.particles.clear();
            vfx.decal_draws = vec![draw];
            collect(vfx, gbuffer);
            counts.push(vfx.decal_cmd_scratch.len());
        }
        assert_eq!(counts, [0, 1, 2, 1, 0, 1, 2, 1]);
    })
}

#[test]
fn stage4_sqpack_decal_particle_transform_color_age_and_birth_inheritance_are_individual()
-> Result<()> {
    with_renderer(|vfx| {
        let mut draw = decal(vfx, 2, false, false);
        let mut color = EmitterColor::default();
        color.alpha.keys = vec![(0., 0.), (10., 1.)];
        color.rgb.keys = vec![(0., [1., 0., 0.]), (10., [0., 0., 1.])];
        draw.desc.resolved.parent_colors = vec![ParentColorSource {
            mode: ColorInheritance::AtBirth,
            color: Arc::new(color),
            start: 0.,
            loop_start: 0.,
            loop_end: 0.,
        }];
        draw.pool.emitter_age_frames = 9.;
        draw.base_world = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        for (i, p) in draw.pool.particles.iter_mut().enumerate() {
            p.pos_local = Vec3::new(0.2 * i as f32, 0., 0.5);
            p.rot = Vec3::Y * (0.3 * i as f32);
            p.scale_mul = 1. + i as f32;
            p.age_sec = (3. + i as f32) / 30.;
            p.emitter_frame_at_birth = 2. + 4. * i as f32;
        }
        let expected_worlds: Vec<_> = draw
            .pool
            .particles
            .iter()
            .map(|p| {
                draw.base_world
                    * Mat4::from_translation(p.pos_local)
                    * Mat4::from_rotation_y(p.rot.y)
                    * Mat4::from_scale(Vec3::splat(p.scale_mul))
            })
            .collect();
        vfx.decal_draws = vec![draw];
        collect(vfx, false);
        assert_eq!(vfx.decal_cmd_scratch.len(), 2);
        for (i, cmd) in vfx.decal_cmd_scratch.iter().enumerate() {
            assert!(
                cmd.world_mat.abs_diff_eq(expected_worlds[i], 1e-4),
                "{:?}",
                cmd.world_mat
            );
            assert!((cmd.frame - (3. + i as f32)).abs() < 1e-4);
            let phase = 0.2 + 0.4 * i as f32;
            assert!(
                (cmd.color_sqrt[0] - (1. - phase)).abs() < 1e-4
                    && (cmd.color_sqrt[2] - phase).abs() < 1e-4,
                "{:?}",
                cmd.color_sqrt
            );
            assert!(
                (cmd.color_sqrt[3] - (0.2 + 0.4 * i as f32)).abs() < 1e-4,
                "{:?}",
                cmd.color_sqrt
            );
        }
    })
}

#[test]
fn stage4_sqpack_decal_particles_inside_view_survive_remote_emitter_culling_and_sleep() -> Result<()>
{
    with_renderer(|vfx| {
        let mut draw = decal(vfx, 1, false, false);
        let origin = Vec3::new(85., 0., 0.5);
        draw.base_world = Mat4::from_translation(origin);
        draw.inst_world = draw.base_world;
        draw.world_origin = origin;
        draw.pool.particles[0].pos_local = Vec3::new(-85., 0., 0.);
        vfx.decal_draws = vec![draw];
        collect(vfx, false);
        let submitted = vfx.decal_cmd_scratch.len();
        let before = vfx.decal_draws[0].pool.particles[0].age_sec;
        vfx.step_simulation(1. / 60., Vec3::ZERO, true, 1.);
        let advanced = vfx.decal_draws[0].pool.particles[0].age_sec > before;
        assert_eq!((submitted, advanced), (1, true));
    })
}

#[test]
fn stage4_sqpack_decal_singular_parent_is_excluded_before_inverse() -> Result<()> {
    with_renderer(|vfx| {
        let mut draw = decal(vfx, 1, false, false);
        draw.base_world = Mat4::from_scale(Vec3::new(1., 0., 1.));
        draw.inst_world = draw.base_world;
        vfx.decal_draws = vec![draw];
        collect(vfx, false);
        assert!(vfx.decal_cmd_scratch.is_empty());
        assert_eq!(vfx.decal_stats().hdr.invalid_transform, 1);
        assert_eq!(vfx.decal_stats().hdr.excluded, 1);
    })
}

#[test]
fn stage4_sqpack_decal_spawn_and_rewind_keep_authored_burst_and_persistent_fallback() -> Result<()>
{
    with_renderer(|vfx| {
        let persistent = decal(vfx, 7, false, true);
        let burst = decal(vfx, 2, true, false);
        assert_eq!(persistent.pool.particles.len(), 1);
        let original: Vec<_> = burst
            .pool
            .particles
            .iter()
            .map(|p| (p.spawn_order, p.seed, p.pos_local, p.age_sec))
            .collect();
        assert_eq!(original.len(), 2);
        vfx.decal_draws = vec![persistent, burst];
        vfx.step_simulation(1., Vec3::ZERO, true, 1.);
        for draw in &mut vfx.decal_draws {
            draw.pool.particles.clear();
        }
        vfx.step_simulation(0., Vec3::ZERO, true, 1.);
        assert_eq!(vfx.decal_draws[0].pool.particles.len(), 1);
        let replay: Vec<_> = vfx.decal_draws[1]
            .pool
            .particles
            .iter()
            .map(|p| (p.spawn_order, p.seed, p.pos_local, p.age_sec))
            .collect();
        assert_eq!(replay, original);
        for (gbuffer, count) in [(false, 1), (true, 2)] {
            collect(vfx, gbuffer);
            assert_eq!(vfx.decal_cmd_scratch.len(), count);
        }
    })
}

#[test]
fn stage4_sqpack_decal_frustum_and_distance_use_projector_extent() -> Result<()> {
    with_renderer(|vfx| {
        let mut draw = decal(vfx, 1, true, false);
        draw.base_world = Mat4::from_translation(Vec3::new(12., 0., 0.5));
        draw.world_origin = draw.base_world.w_axis.truncate();
        let particle = &mut draw.pool.particles[0];
        particle.pos_local = Vec3::new(-12., 0., 0.);
        particle.rot = Vec3::ZERO;
        particle.scale_mul = 1.;
        vfx.decal_draws = vec![draw];
        collect(vfx, true);
        assert_eq!(
            vfx.decal_cmd_scratch.len(),
            1,
            "emitter was outside the frustum"
        );
        // The centre is 69 m away, but the edge of this projector intersects the 68 m volume.
        let draw = &mut vfx.decal_draws[0];
        draw.base_world = Mat4::from_translation(Vec3::new(69., 0., 0.5));
        draw.world_origin = draw.base_world.w_axis.truncate();
        draw.pool.particles[0].pos_local = Vec3::ZERO;
        draw.pool.particles[0].scale_mul = 3.;
        let wide = Frustum::from_view_proj(Mat4::from_scale(Vec3::splat(0.01)));
        vfx.collect_decals(
            DecalView {
                camera_pos: Vec3::ZERO,
                frustum: &wide,
                hiz: None,
                level_scale: 1.,
                elapsed_sec: 0.,
                show_furniture: true,
            },
            DecalPass::GBuffer,
        );
        assert_eq!(vfx.decal_cmd_scratch.len(), 1);
    })
}
