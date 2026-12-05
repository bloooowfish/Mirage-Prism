#[test]
fn r16_apricot_cb_pack_sizes_and_offsets() {
    use crate::renderer::vfx::native_apricot::{
        ApricotPowderVertex, ApricotShapeVertex, pack_apricot_decal_specific,
        pack_apricot_document_params, pack_apricot_dof_coc_param, pack_apricot_instance_extra,
        pack_apricot_mat4, pack_apricot_model_light_params, pack_apricot_model_specific,
        pack_apricot_per_instance, pack_apricot_ps_parameters, pack_apricot_shading_params,
        pack_apricot_tonemap_param, pack_apricot_uv_transform,
    };
    use glam::{Mat4, Vec3};
    use std::mem::{size_of, size_of_val};

    assert_eq!(size_of::<ApricotPowderVertex>(), 60);
    assert_eq!(size_of::<ApricotShapeVertex>(), 80);

    let m = pack_apricot_mat4(Mat4::IDENTITY);
    let inst = pack_apricot_per_instance(Mat4::IDENTITY, 0.25, [1.0; 4]);
    let doc = pack_apricot_document_params(
        1280.0,
        720.0,
        1.5,
        [1.0; 4],
        [0.0; 4],
        [0.1, 1000.0, 0.0, 1.0],
    );
    let ms_on = pack_apricot_model_specific(
        Vec3::new(1.0, 2.0, 3.0),
        true,
        2.5,
        [0.1, 0.2, 0.3, 0.4],
        [0.5, 0.6, 0.7, 0.8],
        Vec3::ZERO,
        [0.37, 0.61],
    );
    let ms_off = pack_apricot_model_specific(
        Vec3::ZERO,
        false,
        2.5,
        [0.0; 4],
        [0.0; 4],
        Vec3::ZERO,
        [0.25, 0.75],
    );
    let ml = pack_apricot_model_light_params(
        [0.2, 0.3, 0.4],
        Vec3::Y,
        [0.5, 0.6, 0.7],
        Some((Vec3::new(1.0, 2.0, 3.0), [1.1, 1.2, 1.3], 5.0)),
        Some((Vec3::new(-4.0, 5.0, 6.0), [2.1, 2.2, 2.3], 8.0)),
    );
    let uv_id = pack_apricot_uv_transform(&[], 0.0, false, false);
    let uv_decal = pack_apricot_uv_transform(&[], 0.0, false, true);
    let ps_p = pack_apricot_ps_parameters(0.15, 0.0, 0.0, 1.0);
    let shade = pack_apricot_shading_params([0.1; 3], [0.2; 3], Vec3::Z);
    let dec = pack_apricot_decal_specific([1.0; 4], [0.5; 4]);
    let tm = pack_apricot_tonemap_param(0.5, 1.0, 1.0);
    let ex = pack_apricot_instance_extra(1.0, 1.0, 1.0, 0.0, 1.0);
    let dof = pack_apricot_dof_coc_param(0.1, 0.01);

    assert_eq!(size_of_val(&m), 64);
    assert_eq!(size_of_val(&inst), 96);
    assert_eq!(size_of_val(&doc), 80);
    assert_eq!(size_of_val(&ms_on), 96);
    assert_eq!(size_of_val(&ml), 112);
    assert_eq!(size_of_val(&uv_id), 128);
    assert_eq!(size_of_val(&ps_p), 16);
    assert_eq!(size_of_val(&shade), 64);
    assert_eq!(size_of_val(&dec), 32);
    assert_eq!(size_of_val(&tm), 16);
    assert_eq!(size_of_val(&ex), 32);
    assert_eq!(size_of_val(&dof), 16);

    // Check .xyw UV transform centered [-0.5, +0.5] -> [0, 1]: (-0.25, +0.25, 1.0) -> (0.25, 0.75)
    let u = uv_id[0][0] * -0.25 + uv_id[0][1] * 0.25 + uv_id[0][3];
    let v = uv_id[1][0] * -0.25 + uv_id[1][1] * 0.25 + uv_id[1][3];
    assert!((u - 0.25).abs() < 1e-5 && (v - 0.75).abs() < 1e-5);

    // Check decal_centered: (0.0, 0.0, 1.0) -> (0.5, 0.5)
    let du = uv_decal[0][3];
    let dv = uv_decal[1][3];
    assert!((du - 0.5).abs() < 1e-5 && (dv - 0.5).abs() < 1e-5);

    // Check viewport UV & Fresnel toggle in model_specific
    assert!((ms_on[5][0] - 0.37).abs() < 1e-5 && (ms_on[5][1] - 0.61).abs() < 1e-5);
    assert!((ms_on[1][3] - 2.5).abs() < 1e-5);
    assert!((ms_off[1][3]).abs() < 1e-5);

    // Check point light slots in model_light_params
    assert_eq!(ml[3], [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(ml[4], [1.1, 1.2, 1.3, 5.0]);
    assert_eq!(ml[5], [-4.0, 5.0, 6.0, 0.0]);
    assert_eq!(ml[6], [2.1, 2.2, 2.3, 8.0]);
}

#[test]
fn r17_avfx_emitter_pool_deterministic_step() {
    use glam::Vec3;

    use crate::assets::avfx::{AvfxParticleCurves, AvfxParticleDesc, AvfxParticleKind};
    use crate::renderer::vfx::sim::{EmitterPoolState, MAX_TRAIL_POINTS, VfxClock};

    let mut clock = VfxClock::default();
    assert_eq!(clock.ticks_to_advance(0.0), (0, false));
    assert_eq!(clock.ticks_to_advance(1.0 / 30.0), (2, false));
    assert_eq!(clock.ticks_to_advance(1.0), (8, false));
    assert_eq!(clock.ticks_to_advance(0.25), (0, true));

    let mut desc = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: 30.0,
            ..Default::default()
        },
        ..Default::default()
    };
    desc.resolved.emit.create_interval.keys = vec![(0.0, 4.0)];
    desc.resolved.emit.create_count.keys = vec![(0.0, 2.0)];
    desc.resolved.emit.gravity.keys = vec![(0.0, 2.0)];
    desc.resolved.emit.inject_speed.keys = vec![(0.0, 3.0)];

    let mut pool_a = EmitterPoolState::new(&desc, 2, 42);
    let mut pool_b = EmitterPoolState::new(&desc, 2, 42);
    assert!(!pool_a.is_persistent);
    for _ in 0..60 {
        pool_a.step_one_tick(&desc);
        pool_b.step_one_tick(&desc);
    }
    assert!(!pool_a.particles.is_empty());
    assert_eq!(pool_a.particles.len(), pool_b.particles.len());
    for (pa, pb) in pool_a.particles.iter().zip(pool_b.particles.iter()) {
        assert!((pa.pos_local - pb.pos_local).length() < 1e-6);
        assert!((pa.vel_local - pb.vel_local).length() < 1e-6);
    }

    let pos_before_sleep = pool_a.particles[0].pos_local;
    pool_a.set_sleeping(true);
    for _ in 0..10 {
        pool_a.step_one_tick(&desc);
    }
    assert_eq!(pool_a.total_ticks, 60);
    assert_eq!(pool_a.particles[0].pos_local, pos_before_sleep);
    pool_a.set_sleeping(false);
    pool_a.step_one_tick(&desc);
    assert_eq!(pool_a.total_ticks, 61);

    let persist_desc = AvfxParticleDesc::default();
    let persist = EmitterPoolState::new(&persist_desc, 1, 7);
    assert!(persist.is_persistent);
    assert!(persist.emitter_age_frames >= 120.0);
    assert!(!persist.particles.is_empty());

    let mut poly_desc = AvfxParticleDesc {
        kind: AvfxParticleKind::Polyline,
        curves: AvfxParticleCurves {
            life_frames: 60.0,
            ..Default::default()
        },
        ..Default::default()
    };
    poly_desc.curves.pos[0].keys = vec![(0.0, 0.0), (60.0, 3.0)];
    poly_desc.resolved.emit.create_interval.keys = vec![(0.0, 12.0)];
    poly_desc.resolved.emit.create_count.keys = vec![(0.0, 1.0)];
    poly_desc.geom.point_count = 16;
    let mut poly_pool = EmitterPoolState::new(&poly_desc, 1, 99);
    assert!(poly_pool.keep_trail);
    for _ in 0..40 {
        poly_pool.step_one_tick(&poly_desc);
    }
    let lead = poly_pool
        .particles
        .iter()
        .max_by_key(|p| p.trail.len())
        .expect("expected active polyline particle");
    assert!(
        lead.trail.len() >= 4 && lead.trail.len() <= MAX_TRAIL_POINTS,
        "unexpected trail len {}",
        lead.trail.len()
    );
    let arc: f32 = lead
        .trail
        .iter()
        .copied()
        .collect::<Vec<Vec3>>()
        .windows(2)
        .map(|w| w[0].distance(w[1]))
        .sum();
    assert!(
        arc > 0.05,
        "expected positive polyline arc length, got {arc}"
    );
}

#[test]
fn retail_override_keeps_authored_curve_in_nominal_frame_units() {
    use crate::assets::avfx::{AvfxParticleCurves, AvfxParticleDesc, AvfxResolvedInstance};
    use crate::renderer::vfx::sim::EmitterPoolState;
    let mut desc = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: 80.0,
            ..Default::default()
        },
        resolved: AvfxResolvedInstance {
            emit_override_life: Some(250.0),
            emit_override_variation: 30,
            ..Default::default()
        },
        ..Default::default()
    };
    desc.resolved.emit.create_interval.keys = vec![(2., 90.)];
    let mut pool = EmitterPoolState::new(&desc, 1, 42);
    for _ in 0..280 {
        pool.step_one_tick(&desc);
    }
    assert!(pool.particles.len() >= 2);
    for p in &pool.particles {
        assert!((220.0..=280.0).contains(&(p.life_sec * 30.0)));
        let expected = p.age_sec / p.life_sec * 80.0;
        assert!((p.authored_frame(&desc) - expected).abs() < 1e-4);
    }
}

#[test]
fn initial_link_keeps_one_looping_particle_across_emitter_interval_ticks() {
    use crate::assets::avfx::{AvfxParticleCurves, AvfxParticleDesc, AvfxResolvedInstance};
    use crate::renderer::vfx::sim::EmitterPoolState;
    let mut desc = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: 200.,
            loop_start_frames: 0.,
            loop_end_frames: 200.,
            ..Default::default()
        },
        resolved: AvfxResolvedInstance {
            spawn_on_start: true,
            emit_count: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    desc.resolved.emit.create_interval.keys = vec![(0., 30.)];
    let mut pool = EmitterPoolState::new(&desc, 1, 23);
    assert_eq!(pool.particles.len(), 1);
    for _ in 0..900 {
        pool.step_one_tick(&desc);
    }
    assert_eq!(pool.particles.len(), 1);
    desc.curves.loop_end_frames = 0.;
    for _ in 0..410 {
        pool.step_one_tick(&desc);
    }
    assert!(pool.particles.is_empty());
}

#[test]
fn authored_brightness_preserves_zero_and_hdr_without_blend_dependent_caps() {
    use crate::assets::avfx::{AvfxParticleDesc, AvfxRenderState};
    use crate::renderer::vfx::compute_particle_tint_rgba;
    for additive in [true, false] {
        let mut desc = AvfxParticleDesc {
            render: AvfxRenderState {
                color: [0.2, 0.5, 1.0],
                brightness: 10.,
                additive,
                ..Default::default()
            },
            ..Default::default()
        };
        let evaluate = |d: &AvfxParticleDesc| {
            compute_particle_tint_rgba(d, [1.; 4], 0., 1., Default::default())
        };
        assert_eq!(evaluate(&desc), [2., 5., 10., 1.]);
        desc.render.brightness = 0.;
        assert_eq!(evaluate(&desc), [0., 0., 0., 1.]);
    }
}

#[test]
fn initial_link_respects_infinite_nominal_life_probability_and_start_frame() {
    use crate::assets::avfx::{AvfxParticleCurves, AvfxParticleDesc, AvfxResolvedInstance};
    use crate::renderer::vfx::sim::EmitterPoolState;
    let mut desc = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: -1.,
            ..Default::default()
        },
        resolved: AvfxResolvedInstance {
            spawn_on_start: true,
            initial_age_frames: 5.,
            emit_count: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pool = EmitterPoolState::new(&desc, 1, 42);
    assert_eq!(pool.particles.len(), 3);
    assert_eq!(pool.particles[0].authored_frame(&desc), 5.);
    for _ in 0..600 {
        pool.step_one_tick(&desc);
    }
    assert_eq!(pool.particles.len(), 3);
    desc.resolved.emit.create_prob = 0.;
    let mut pool = EmitterPoolState::new(&desc, 1, 42);
    for _ in 0..10 {
        pool.step_one_tick(&desc);
    }
    assert!(pool.particles.is_empty());

    desc.resolved.emit.create_prob = 100.;
    desc.resolved.emit_count = 0;
    assert!(EmitterPoolState::new(&desc, 1, 42).particles.is_empty());
}

#[test]
fn prewarmed_infinite_startup_particle_stays_anchored_without_buoyancy() {
    use crate::assets::avfx::{AvfxParticleCurves, AvfxParticleDesc, AvfxResolvedInstance};
    use crate::renderer::vfx::sim::EmitterPoolState;
    use glam::Vec3;

    let desc = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: -1.,
            ..Default::default()
        },
        resolved: AvfxResolvedInstance {
            spawn_on_start: true,
            emit_count: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let pool = EmitterPoolState::new_prewarmed(&desc, 1, 77);
    assert_eq!(pool.particles.len(), 1);
    assert!(pool.particles[0].authored_frame(&desc) >= 44.5);
    assert_eq!(pool.particles[0].vel_local, Vec3::ZERO);
    assert_eq!(pool.particles[0].pos_local, Vec3::ZERO);
}

#[test]
fn rbdt_quad_basis_covers_retail_billboard_modes() {
    use crate::assets::avfx::{AvfxParticleDesc, AvfxRenderState};
    use crate::renderer::vfx::motion::{QuadCameraBasis, quad_basis};
    use glam::{Mat4, Vec3};

    let cam = QuadCameraBasis {
        camera_pos: Vec3::new(0.0, 2.0, 5.0),
        cam_right: Vec3::X,
        cam_up: Vec3::Y,
        cam_true_up: Vec3::new(0.0, 0.928_476_7, 0.371_390_67).normalize(),
    };
    let tilted = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_4);

    // RBDT=5: screen-aligned (cam_right, cam_true_up) regardless of world_mat rotation
    let d5 = AvfxParticleDesc {
        render: AvfxRenderState {
            rot_base_dir: 5,
            ..Default::default()
        },
        ..Default::default()
    };
    let (r5, u5) = quad_basis(&d5, tilted, Vec3::ZERO, Vec3::ZERO, &cam);
    assert!((r5 - cam.cam_right).length() < 1e-4);
    assert!((u5 - cam.cam_true_up).length() < 1e-4);

    // RBDT=6 / 10: camera-facing towards camera_pos
    for rbdt in [6, 10] {
        let desc = AvfxParticleDesc {
            render: AvfxRenderState {
                rot_base_dir: rbdt,
                ..Default::default()
            },
            ..Default::default()
        };
        let center = Vec3::new(0.0, 1.0, 0.0);
        let (r, u) = quad_basis(&desc, tilted, center, Vec3::ZERO, &cam);
        let normal = r.cross(u).normalize();
        let to_cam = (cam.camera_pos - center).normalize();
        assert!(normal.dot(to_cam) > 0.99, "RBDT={rbdt} normal={normal:?}");
    }

    // RBDT=4 / 8: world Y-axis cylindrical billboard
    for rbdt in [4, 8] {
        let desc = AvfxParticleDesc {
            render: AvfxRenderState {
                rot_base_dir: rbdt,
                ..Default::default()
            },
            ..Default::default()
        };
        let (r, u) = quad_basis(&desc, tilted, Vec3::ZERO, Vec3::ZERO, &cam);
        assert!((u - Vec3::Y).length() < 1e-4, "RBDT={rbdt} up={u:?}");
        assert!(r.y.abs() < 1e-4, "RBDT={rbdt} right={r:?}");
    }

    // RBDT=9: local Y-axis cylindrical billboard aligns up to tilted emitter Y
    let d9 = AvfxParticleDesc {
        render: AvfxRenderState {
            rot_base_dir: 9,
            ..Default::default()
        },
        ..Default::default()
    };
    let (r9, u9) = quad_basis(&d9, tilted, Vec3::ZERO, Vec3::ZERO, &cam);
    assert!((u9 - tilted.y_axis.truncate().normalize()).length() < 1e-4);
    assert!(r9.dot(u9).abs() < 1e-4);

    // RBDT=0: follows local axes of world_mat
    let d0 = AvfxParticleDesc::default();
    let (r0, u0) = quad_basis(&d0, tilted, Vec3::ZERO, Vec3::ZERO, &cam);
    assert!((r0 - Vec3::X).length() < 1e-4);
    assert!((u0 - tilted.y_axis.truncate().normalize()).length() < 1e-4);
}

#[test]
fn non_smpl_quad_keeps_authored_rotation_and_scale_without_synthetic_spin() {
    use crate::assets::avfx::{
        AvfxParticleCurves, AvfxParticleDesc, AvfxParticleKind, AvfxRenderState,
        AvfxResolvedInstance,
    };
    use crate::renderer::vfx::motion::{QuadCameraBasis, quad_basis};
    use crate::renderer::vfx::sim::EmitterPoolState;
    use glam::{Mat4, Vec3};

    let mut desc = AvfxParticleDesc {
        kind: AvfxParticleKind::Quad,
        render: AvfxRenderState {
            rot_base_dir: 2,
            ..Default::default()
        },
        curves: AvfxParticleCurves {
            life_frames: -1.0,
            ..Default::default()
        },
        resolved: AvfxResolvedInstance {
            spawn_on_start: true,
            emit_count: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    desc.curves.rot[0].keys = vec![(0.0, std::f32::consts::FRAC_PI_2)];

    let mut pool = EmitterPoolState::new_prewarmed(&desc, 1, 91);
    for _ in 0..600 {
        pool.step_one_tick(&desc);
    }
    assert_eq!(pool.particles.len(), 1);
    let p = &pool.particles[0];
    assert_eq!(p.rot, Vec3::ZERO);
    assert_eq!(p.ang_vel, Vec3::ZERO);
    assert!((p.scale_mul - 1.0).abs() < 1e-6);

    let frame = p.authored_frame(&desc);
    let rot = Vec3::new(
        desc.curves.rot[0].eval(frame, 0.0) + p.rot.x,
        desc.curves.rot[1].eval(frame, 0.0) + p.rot.y,
        desc.curves.rot[2].eval(frame, 0.0) + p.rot.z,
    );
    let cam = QuadCameraBasis {
        camera_pos: Vec3::new(0.0, 2.0, 5.0),
        cam_right: Vec3::X,
        cam_up: Vec3::Y,
        cam_true_up: Vec3::Y,
    };
    let (right, up) = quad_basis(&desc, Mat4::IDENTITY, Vec3::ZERO, rot, &cam);
    assert!((right - Vec3::X).length() < 1e-5, "right={right:?}");
    assert!((up - Vec3::Z).length() < 1e-5, "up={up:?}");
}

#[test]
fn smpl_eval_scale_uses_power_curve_sc() {
    use crate::assets::avfx::AvfxSimpleParticle;

    let smpl = AvfxSimpleParticle {
        scale_begin: [0.0, 2.0],
        scale_end: [1.0, 6.0],
        scale_curve: 0.5,
        ..Default::default()
    };
    let mid = smpl.eval_scale(0.25);
    assert!((mid[0] - 0.5).abs() < 1e-5, "expected 0.5, got {}", mid[0]);
    assert!((mid[1] - 4.0).abs() < 1e-5, "expected 4.0, got {}", mid[1]);

    let quad = AvfxSimpleParticle {
        scale_begin: [0.0, 0.0],
        scale_end: [1.0, 4.0],
        scale_curve: 2.0,
        ..Default::default()
    };
    let q = quad.eval_scale(0.5);
    assert!((q[0] - 0.25).abs() < 1e-5, "expected 0.25, got {}", q[0]);
    assert!((q[1] - 1.0).abs() < 1e-5, "expected 1.0, got {}", q[1]);
}

#[test]
fn smpl_sample_simple_injection_covers_sidt_0_to_5_and_sipt_radial() {
    use crate::assets::avfx::AvfxSimpleParticle;
    use crate::renderer::vfx::sim::sample_simple_injection;
    use glam::Vec3;

    let mut smpl = AvfxSimpleParticle {
        area: [2.0, 2.0, 2.0],
        inject_rad: [0.0, std::f32::consts::FRAC_PI_2],
        inject_pos_type: 0,
        inject_dir_type: 0,
        inject_positions: vec![[1.0, 2.0, 3.0]],
        inject_normals: vec![[0.0, 0.0, -2.0]],
        ..Default::default()
    };

    // SIDT=0: uniform unit sphere (u=0.5 -> equator y=0)
    let (_, d0) = sample_simple_injection(&smpl, [0.5, 0.5, 0.5], [0.5, 0.0], 0);
    assert!(d0.y.abs() < 1e-5 && (d0.length() - 1.0).abs() < 1e-5);

    // SIDT=1 + SIPT=0: polar cone using cos-lerp (u=0.5 -> y=0.5) & radial offset along dir
    smpl.inject_dir_type = 1;
    let (p1, d1) = sample_simple_injection(&smpl, [0.5, 0.0, 0.0], [0.5, 0.0], 0);
    assert!(
        (d1.y - 0.5).abs() < 1e-5,
        "cos-lerp y expected 0.5, got {}",
        d1.y
    );
    let expected_p1 = Vec3::new(1.0, 2.0, 3.0) + d1 * Vec3::splat(2.0) * 0.5;
    assert!((p1 - expected_p1).length() < 1e-5, "radial pos={p1:?}");

    // SIDT=2/3/4: +X, +Y, +Z axes
    smpl.inject_dir_type = 2;
    assert_eq!(
        sample_simple_injection(&smpl, [0.5; 3], [0.0; 2], 0).1,
        Vec3::X
    );
    smpl.inject_dir_type = 3;
    assert_eq!(
        sample_simple_injection(&smpl, [0.5; 3], [0.0; 2], 0).1,
        Vec3::Y
    );
    smpl.inject_dir_type = 4;
    assert_eq!(
        sample_simple_injection(&smpl, [0.5; 3], [0.0; 2], 0).1,
        Vec3::Z
    );

    // SIDT=5: model vertex normal (normalized)
    smpl.inject_dir_type = 5;
    let (p5, d5) = sample_simple_injection(&smpl, [0.5; 3], [0.0; 2], 0);
    assert!((p5 - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5);
    assert!((d5 - Vec3::NEG_Z).length() < 1e-5, "d5={d5:?}");
}

#[test]
fn smpl_bcrn_false_terminates_finitely_and_uses_separate_srx_sry() {
    use crate::assets::avfx::{AvfxParticleDesc, AvfxSimpleParticle};
    use crate::renderer::vfx::sim::EmitterPoolState;

    let smpl = AvfxSimpleParticle {
        create_count: 4,
        create_interval: 1.0,
        create_interval_count: 2,
        create_new: false,
        life_frames: 6.0,
        scale_rand_x: [0.5, 0.5],
        scale_rand_y: [2.0, 2.0],
        ..Default::default()
    };
    let desc = AvfxParticleDesc {
        simple: Some(smpl),
        ..Default::default()
    };

    let mut pool = EmitterPoolState::new(&desc, 1, 42);
    assert_eq!(pool.particles.len(), 1);
    assert!((pool.particles[0].scale_mul - 0.5).abs() < 1e-5);
    assert!((pool.particles[0].scale_mul_y - 2.0).abs() < 1e-5);

    let mut max_spawn_order = 0u64;
    for _ in 0..8 {
        pool.step_one_tick(&desc);
        for p in &pool.particles {
            max_spawn_order = max_spawn_order.max(p.spawn_order);
        }
    }
    assert!(
        max_spawn_order < 4,
        "bCrN=false must never exceed CCnt=4 spawns, got order {max_spawn_order}"
    );
    for _ in 0..60 {
        pool.step_one_tick(&desc);
    }
    assert!(
        pool.particles.is_empty(),
        "bCrN=false pool must stay empty once finite particles die"
    );
}

#[test]
fn smpl_bcrn_true_fills_ccnt_via_inplace_respawn_and_bsrl_links_xy_scale() {
    use crate::assets::avfx::{AvfxParticleDesc, AvfxSimpleParticle};
    use crate::renderer::vfx::sim::EmitterPoolState;

    let smpl = AvfxSimpleParticle {
        create_count: 16,
        create_interval: 2.0,
        create_interval_count: 1,
        create_new: true,
        life_frames: 6.0,
        scale_rand_x: [0.6, 1.4],
        scale_rand_y: [2.5, 2.5],
        scale_rand_link: true,
        ..Default::default()
    };
    let desc = AvfxParticleDesc {
        simple: Some(smpl),
        ..Default::default()
    };

    let mut pool = EmitterPoolState::new(&desc, 1, 77);
    assert_eq!(
        pool.particles.len(),
        16,
        "bCrN=true must fill full CCnt=16 pool even when CrIL/CrI < CCnt"
    );
    for _ in 0..120 {
        pool.step_one_tick(&desc);
    }
    assert_eq!(pool.particles.len(), 16);
    for p in &pool.particles {
        assert!(
            (p.scale_mul_y - p.scale_mul).abs() < 1e-6,
            "bSRL=true must link scale_mul_y to scale_mul"
        );
    }
}

#[test]
fn pack_apricot_document_params_preserves_small_spfr_down_to_001() {
    use crate::renderer::vfx::native_apricot::pack_apricot_document_params;

    let doc_05 = pack_apricot_document_params(
        1920.0,
        1080.0,
        0.05,
        [1.0; 4],
        [0.0; 4],
        [0.1, 100.0, 0.0, 1.0],
    );
    assert!((doc_05[0][3] - 0.05).abs() < 1e-6);

    let doc_01 = pack_apricot_document_params(
        1920.0,
        1080.0,
        0.001,
        [1.0; 4],
        [0.0; 4],
        [0.1, 100.0, 0.0, 1.0],
    );
    assert!((doc_01[0][3] - 0.01).abs() < 1e-6);
}

#[test]
fn smpl_substep_damping_and_analytic_gravity_match_retail_arc() {
    use crate::assets::avfx::{AvfxParticleDesc, AvfxSimpleParticle};
    use crate::renderer::vfx::sim::EmitterPoolState;

    // Retail `igene_1078f1 Ptcl[3]`: V=0.03/f straight up, CAY=0.99 per 0.1-frame substep, CGY=-0.001/f^2.
    let smpl = AvfxSimpleParticle {
        create_count: 1,
        create_interval: 100.0,
        create_new: false,
        life_frames: 40.0,
        vel_min: 0.03,
        vel_max: 0.03,
        vel_damp: [1.0, 0.99, 0.95],
        gravity: [0.0, -0.001, 0.0],
        inject_dir_type: 3, // +Y
        ..Default::default()
    };
    let desc = AvfxParticleDesc {
        simple: Some(smpl),
        ..Default::default()
    };
    let mut pool = EmitterPoolState::new(&desc, 1, 7);
    assert_eq!(pool.particles.len(), 1);
    let mut peak_y = 0.0f32;
    let mut y_at_30f = 0.0f32;
    for tick in 1..=60 {
        pool.step_one_tick(&desc);
        let y = pool.particles[0].pos_local.y;
        peak_y = peak_y.max(y);
        if tick == 60 {
            y_at_30f = y;
        }
    }
    // Retail analytic peak is ~0.140m (old per-tick damping overshot to ~0.43m) and returns below 0 by 30f.
    assert!(
        (peak_y - 0.14).abs() < 0.02,
        "expected retail Smpl arc peak near 0.14m, got {peak_y:.4}"
    );
    assert!(
        y_at_30f < -0.10,
        "expected undamped 0.5*CG*t^2 to pull particle below origin by frame 30, got {y_at_30f:.4}"
    );

    // Pure gravity (vel=0) must match exact analytic `0.5 * CG * age_frames^2`.
    let mut g_desc = desc;
    g_desc.simple.as_mut().unwrap().vel_min = 0.0;
    g_desc.simple.as_mut().unwrap().vel_max = 0.0;
    let mut g_pool = EmitterPoolState::new(&g_desc, 1, 9);
    for _ in 0..40 {
        g_pool.step_one_tick(&g_desc);
    }
    let expected_g = 0.5 * (-0.001) * 20.0 * 20.0; // 40 ticks = 20 AVFX frames
    assert!(
        (g_pool.particles[0].pos_local.y - expected_g).abs() < 1e-4,
        "got {}, expected {expected_g}",
        g_pool.particles[0].pos_local.y
    );
}

#[test]
fn smpl_quad_placement_honors_ptcl_scl_and_bsnp() {
    use crate::assets::avfx::{AvfxCurve1, AvfxParticleDesc, AvfxSimpleParticle};
    use crate::renderer::vfx::motion::eval_smpl_quad_placement;
    use crate::renderer::vfx::sim::SimulatedParticle;
    use glam::{Mat4, Vec3};
    use std::collections::VecDeque;

    let mut desc = AvfxParticleDesc::default();
    desc.curves.scl[0] = AvfxCurve1 {
        keys: vec![(0.0, 0.5)],
        ..Default::default()
    };
    let mut smpl = AvfxSimpleParticle {
        scale_begin: [0.1, 0.1],
        scale_end: [0.1, 0.1],
        scale_on_parent: false,
        ..Default::default()
    };
    let p = SimulatedParticle {
        age_sec: 0.25,
        emitter_frame_at_birth: 0.0,
        life_sec: 1.0,
        pos_local: Vec3::new(1.0, 0.5, 0.0),
        vel_local: Vec3::ZERO,
        rot: Vec3::ZERO,
        ang_vel: Vec3::ZERO,
        scale_mul: 1.0,
        scale_mul_y: 1.0,
        seed: 1,
        spawn_order: 0,
        trail: VecDeque::new(),
    };

    // bSnP=false: Ptcl.Scl.X=0.5 narrows spawn position X, but keeps quad width at inst_scale (1.0).
    let (center_off, sx_off, sy_off) =
        eval_smpl_quad_placement(&desc, &smpl, Mat4::IDENTITY, [1.0, 1.0], 0.0, &p);
    assert!((center_off.x - 0.5).abs() < 1e-5);
    assert!((sx_off - 0.2).abs() < 1e-5);
    assert!((sy_off - 0.2).abs() < 1e-5);

    // bSnP=true: quad width inherits full `inst_scale * ptcl_scl` (0.5).
    smpl.scale_on_parent = true;
    let (center_on, sx_on, sy_on) =
        eval_smpl_quad_placement(&desc, &smpl, Mat4::IDENTITY, [1.0, 1.0], 0.0, &p);
    assert!((center_on.x - 0.5).abs() < 1e-5);
    assert!((sx_on - 0.1).abs() < 1e-5);
    assert!((sy_on - 0.2).abs() < 1e-5);
}

#[test]
fn moph_segment_and_vdrw_blend_endpoints_midpoint_and_normals() {
    use crate::assets::avfx::AvfxCurve1;
    use crate::renderer::vfx::{blend_vdrw_vertices, eval_morph_segment};
    use half::f16;

    let curve = AvfxCurve1 {
        keys: vec![(0.0, 0.0), (10.0, 1.0), (20.0, 2.5)],
        ..Default::default()
    };
    assert_eq!(eval_morph_segment(&curve, 3, 0.0), (0, 1, 0.0));
    let (a, b, w) = eval_morph_segment(&curve, 3, 5.0);
    assert_eq!((a, b), (0, 1));
    assert!((w - 0.5).abs() < 1e-5);
    let (a2, b2, w2) = eval_morph_segment(&curve, 3, 15.0);
    assert_eq!((a2, b2), (1, 2));
    assert!((w2 - 0.75).abs() < 1e-5);
    // Values beyond `target_count - 1` clamp cleanly to the last segment end.
    assert_eq!(eval_morph_segment(&curve, 3, 20.0), (1, 2, 1.0));

    let make_vert = |pos: [f32; 4], norm_u8: [u8; 4], col: [u8; 4], uv0: [f32; 4]| -> Vec<u8> {
        let mut v = Vec::with_capacity(36);
        for f in pos {
            v.extend_from_slice(&f16::from_f32(f).to_le_bytes());
        }
        v.extend_from_slice(&norm_u8);
        v.extend_from_slice(&[128, 128, 255, 255]); // tangent
        v.extend_from_slice(&col);
        for f in uv0 {
            v.extend_from_slice(&f16::from_f32(f).to_le_bytes());
        }
        for f in [0.0f32; 4] {
            v.extend_from_slice(&f16::from_f32(f).to_le_bytes());
        }
        v
    };
    let va = make_vert(
        [0.0, 0.0, 0.0, 1.0],
        [255, 128, 128, 255],
        [0, 100, 200, 255],
        [0.0, 0.0, 0.0, 0.0],
    );
    let vb = make_vert(
        [2.0, 4.0, -2.0, 1.0],
        [128, 255, 128, 255],
        [100, 200, 100, 55],
        [1.0, 0.5, 0.25, 0.75],
    );

    let mut out = Vec::new();
    blend_vdrw_vertices(&va, &vb, 0.0, &mut out);
    assert_eq!(out, va);
    blend_vdrw_vertices(&va, &vb, 1.0, &mut out);
    assert_eq!(out, vb);

    blend_vdrw_vertices(&va, &vb, 0.5, &mut out);
    assert_eq!(out.len(), 36);
    let px = f16::from_le_bytes([out[0], out[1]]).to_f32();
    let py = f16::from_le_bytes([out[2], out[3]]).to_f32();
    let pz = f16::from_le_bytes([out[4], out[5]]).to_f32();
    assert!((px - 1.0).abs() < 1e-2);
    assert!((py - 2.0).abs() < 1e-2);
    assert!((pz + 1.0).abs() < 1e-2);
    // Midpoint normal between (+1,0,0) and (0,+1,0) must be re-normalized near (+0.707, +0.707, 0) -> ~218
    let nx = f32::from(out[8]) / 255.0 * 2.0 - 1.0;
    let ny = f32::from(out[9]) / 255.0 * 2.0 - 1.0;
    let nlen = (nx * nx + ny * ny).sqrt();
    assert!(
        (nlen - 1.0).abs() < 0.03,
        "normal must stay unit-length: {nlen}"
    );
    assert_eq!(&out[16..20], &[50, 150, 150, 155]);
    let u0 = f16::from_le_bytes([out[20], out[21]]).to_f32();
    let v0 = f16::from_le_bytes([out[22], out[23]]).to_f32();
    assert!((u0 - 0.5).abs() < 1e-2);
    assert!((v0 - 0.25).abs() < 1e-2);
}

#[test]
fn apricot_uv_set_count_precision_and_color2_hard_keys() {
    use crate::assets::avfx::AvfxParticleKind;
    use crate::renderer::vfx::native_apricot::{
        APRICOT_KEY_COLOR2_AOP, APRICOT_KEY_COLOR2_COP, APRICOT_KEY_UV_PRECISION,
        APRICOT_KEY_UV_SET_COUNT, APRICOT_VAL_UV_PRECISION_HIGH, APRICOT_VAL_UV_SET_COUNT,
        ApricotSceneRequest, ApricotShpkKind, build_apricot_scene_keys,
        retail_apricot_uv_set_count,
    };

    assert_eq!(
        retail_apricot_uv_set_count(AvfxParticleKind::Billboard, 3),
        0
    );
    assert_eq!(
        retail_apricot_uv_set_count(AvfxParticleKind::Windmill, 2),
        0
    );
    assert_eq!(retail_apricot_uv_set_count(AvfxParticleKind::Laser, 3), 1);
    assert_eq!(retail_apricot_uv_set_count(AvfxParticleKind::Quad, 1), 1);
    assert_eq!(
        retail_apricot_uv_set_count(
            AvfxParticleKind::Model {
                model_index: 0,
                is_light_model: false,
            },
            3
        ),
        3
    );
    assert_eq!(retail_apricot_uv_set_count(AvfxParticleKind::Quad, 9), 4);

    // Shape with uv_scale_1000=true pins UvPrecisionType_High in hard and emits UvSetCount_1.
    let shape_req = ApricotSceneRequest {
        soft_particle: true,
        color1_en: true,
        color2_en: true,
        color2_cop: 0,
        color2_aop: 1,
        uv_set_count: 1,
        uv_scale_1000: true,
        ..Default::default()
    };
    let (ov, hard) = build_apricot_scene_keys(ApricotShpkKind::Shape, &shape_req);
    assert!(ov.contains(&(APRICOT_KEY_UV_SET_COUNT, APRICOT_VAL_UV_SET_COUNT[1])));
    assert!(ov.contains(&(APRICOT_KEY_UV_PRECISION, APRICOT_VAL_UV_PRECISION_HIGH)));
    assert!(hard.contains(&APRICOT_KEY_UV_PRECISION));
    assert!(hard.contains(&APRICOT_KEY_COLOR2_COP));
    assert!(hard.contains(&APRICOT_KEY_COLOR2_AOP));
    assert!(!hard.contains(&APRICOT_KEY_UV_SET_COUNT));

    // Model with uv_set_count=0 infers minimum required UV count from active channels.
    let infer_req = ApricotSceneRequest {
        color1_en: true,
        color2_en: true,
        color2_uv: 1,
        dist_en: true,
        dist_t2: true,
        dist_uv: 2,
        ..Default::default()
    };
    let (m_ov, m_hard) = build_apricot_scene_keys(ApricotShpkKind::Model, &infer_req);
    assert!(m_ov.contains(&(APRICOT_KEY_UV_SET_COUNT, APRICOT_VAL_UV_SET_COUNT[3])));
    assert!(!m_ov.iter().any(|&(k, _)| k == APRICOT_KEY_UV_PRECISION));
    assert!(m_hard.contains(&APRICOT_KEY_COLOR2_COP));
    assert!(m_hard.contains(&APRICOT_KEY_COLOR2_AOP));

    // Powder leaves UvSetCount at package default (UvSetCount_0).
    let (p_ov, _) = build_apricot_scene_keys(
        ApricotShpkKind::Powder,
        &ApricotSceneRequest {
            color1_en: true,
            uv_set_count: 2,
            ..Default::default()
        },
    );
    assert!(!p_ov.iter().any(|&(k, _)| k == APRICOT_KEY_UV_SET_COUNT));
}

/// Reference per-corner evaluation (the pre-cache formula): curves, rotation and flipbook cell
/// recomputed for every corner.
fn reference_desc_uv(
    desc: &crate::assets::avfx::AvfxParticleDesc,
    idx: usize,
    frame: f32,
    du: f32,
    dv: f32,
) -> [f32; 2] {
    let mut uv = match desc.textures.uv_sets.get(idx) {
        None => [du + 0.5, dv + 0.5],
        Some(set) => {
            let (sin_r, cos_r) = set.rot.eval(frame, 0.0).sin_cos();
            let x = du * set.scale_x.eval(frame, 1.0);
            let y = dv * set.scale_y.eval(frame, 1.0);
            [
                cos_r * x - sin_r * y + 0.5 + set.scroll_x.eval(frame, 0.0),
                sin_r * x + cos_r * y + 0.5 + set.scroll_y.eval(frame, 0.0),
            ]
        }
    };
    if idx == desc.textures.tc[0].binding.uv_set
        && let Some(smpl) = &desc.simple
        && (smpl.uv_cell_u > 1 || smpl.uv_cell_v > 1)
    {
        let cu = u32::from(smpl.uv_cell_u.max(1));
        let cv = u32::from(smpl.uv_cell_v.max(1));
        let cell = ((frame / smpl.uv_interval.max(1.0)).floor().max(0.0) as u32) % (cu * cv);
        uv[0] = (uv[0] + (cell % cu) as f32) / cu as f32;
        uv[1] = (uv[1] + (cell / cu) as f32) / cv as f32;
    }
    uv
}

#[test]
fn vfx_desc_uv_cache_matches_per_corner_evaluation_bitwise() {
    use crate::assets::avfx::{AvfxCurve1, AvfxParticleDesc, AvfxSimpleParticle, AvfxUvSet};
    use crate::renderer::vfx::DescUv;

    let curve = |keys: &[(f32, f32)]| AvfxCurve1 {
        bv_post: 0,
        keys: keys.to_vec(),
    };
    let mut desc = AvfxParticleDesc::default();
    desc.textures.uv_sets = vec![
        AvfxUvSet {
            scale_x: curve(&[(0.0, 1.0), (30.0, 2.5)]),
            scale_y: curve(&[(0.0, 0.75)]),
            scroll_x: curve(&[(0.0, 0.0), (60.0, 1.3)]),
            scroll_y: curve(&[(10.0, -0.2), (40.0, 0.4)]),
            rot: curve(&[(0.0, 0.0), (45.0, 1.1)]),
        },
        AvfxUvSet::default(),
    ];
    desc.simple = Some(AvfxSimpleParticle {
        uv_cell_u: 4,
        uv_cell_v: 2,
        uv_interval: 3.0,
        ..AvfxSimpleParticle::default()
    });
    let corners = [
        (-0.5, 0.5),
        (0.5, 0.5),
        (0.5, -0.5),
        (-0.5, -0.5),
        (0.13, -0.37),
    ];
    for frame in [0.0, 7.25, 19.5, 44.0, 90.0] {
        for idx in 0..4 {
            let cached = DescUv::new(&desc, idx, frame);
            for (du, dv) in corners {
                let got = cached.apply(du, dv);
                let want = reference_desc_uv(&desc, idx, frame, du, dv);
                assert_eq!(
                    got.map(f32::to_bits),
                    want.map(f32::to_bits),
                    "uv set {idx}, frame {frame}, corner ({du}, {dv})"
                );
            }
        }
    }
}
