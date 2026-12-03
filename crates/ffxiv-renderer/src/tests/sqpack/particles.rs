use crate::assets::GameAssets;
use crate::assets::shpk::ShpkPackage;
use crate::scene::Scene;
use crate::tests::core_fixtures::game_dir;

#[test]
fn avfx_r6_modl_and_uvscroll_parse() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0698_u.avfx")
        .unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);
    assert!(
        !parsed.models.is_empty(),
        "expected embedded 3D Modl geometry in igene_0698_u.avfx"
    );
    assert!(
        parsed
            .models
            .iter()
            .all(|m| !m.vertices.is_empty() && !m.indices.is_empty() && m.indices.len() % 3 == 0),
        "expected valid non-empty triangle indices in Modl"
    );
    let has_uv_or_model_particle = parsed.particles.iter().any(|p| {
        matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { .. })
            || !p.textures.uv_sets.is_empty()
    });
    assert!(
        has_uv_or_model_particle,
        "expected Model particle or UvSt curve in igene_0698_u.avfx"
    );

    let fire_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/i_fire101_2y.avfx")
        .unwrap();
    let fire = crate::assets::avfx::parse_avfx(&fire_bytes);
    assert!(
        (fire.revised_scale[0] - 0.3).abs() < 1e-4,
        "expected RvSx ~ 0.3 in i_fire101_2y.avfx, got {:?}",
        fire.revised_scale
    );
    assert!(
        fire.particles
            .iter()
            .any(|p| matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { .. })),
        "expected Modl flame particle in i_fire101_2y.avfx"
    );
}

#[test]
fn avfx_r7_holodisplay_emits_and_rmt() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = Scene::build_sgb(
        &mut assets,
        "bgcommon/hou/indoor/general/1397/asset/fun_b0_m1397.sgb",
        0,
        0,
    )
    .expect("build Holodisplay (fun_b0_m1397) scene");
    let holo_inst = scene
        .vfx_instances
        .iter()
        .find(|v| v.asset_path.contains("igene1397b_y.avfx"))
        .expect("expected igene1397b_y.avfx on Holodisplay (cat=1534)");

    let bytes = assets.read_bytes(&holo_inst.asset_path).unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);

    assert!(
        parsed.particles.len() >= 20,
        "expected >= 20 particles in igene1397b_y.avfx, got {}",
        parsed.particles.len()
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| p.render.blend_mode == 10 && p.render.additive && p.render.brightness >= 5.0),
        "expected RMT==10 additive particle with brightness >= 5.0"
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| (p.resolved.emit_rot[0] + 1.46).abs() < 0.1),
        "expected Emit[9] emit_rot[0] near -1.46 rad"
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| p.textures.tc[0].binding.wrap_u == 2 && p.textures.tc[0].binding.wrap_v == 2),
        "expected TBUT/TBVT MIRROR wrap_u==2, wrap_v==2 on hologram frame particle"
    );
}

#[test]
fn avfx_r8_holodisplay_emit9_loop_scale_and_dpof() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene1397b_y.avfx")
        .unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);

    let kbd = parsed
        .particles
        .iter()
        .find(|p| {
            p.textures.primary_path().contains("i1397_b_y.atex")
                && matches!(
                    p.kind,
                    crate::assets::avfx::AvfxParticleKind::Model { model_index: 8, .. }
                )
        })
        .expect("expected keyboard graphic particle Ptcl[19] (Modl[8], i1397_b_y.atex)");
    assert!(
        kbd.resolved.emit_scale[1] > 0.95 && kbd.resolved.emit_scale[1] <= 1.05,
        "expected Emit[9] steady-state loop emit_scale[1] ~ 1.0, got {}",
        kbd.resolved.emit_scale[1]
    );
    assert!(
        (kbd.render.depth_offset - 0.01).abs() < 1e-4,
        "expected DpOf ~ 0.01 on keyboard Ptcl[19], got {}",
        kbd.render.depth_offset
    );

    let bg_plate = parsed
        .particles
        .iter()
        .find(|p| {
            p.textures.primary_path().contains("cybr008_y_bc1.atex")
                && !p.render.additive
                && matches!(
                    p.kind,
                    crate::assets::avfx::AvfxParticleKind::Model { model_index: 9, .. }
                )
        })
        .expect("expected alpha background plate Ptcl[22] on Modl[9]");
    assert!(
        bg_plate.render.depth_offset.abs() < 1e-5,
        "expected DpOf == 0.0 on background plate, got {}",
        bg_plate.render.depth_offset
    );
}

#[test]
fn quick_no_assets_r12_apricot_shpk_native_load() {
    use crate::renderer::{ApricotRenderBucket, bucket_from_avfx_layer};

    assert_eq!(
        bucket_from_avfx_layer(0),
        ApricotRenderBucket::Pass11MainVfx
    );
    assert_eq!(
        bucket_from_avfx_layer(3),
        ApricotRenderBucket::Pass11MainVfx
    );
    assert_eq!(
        bucket_from_avfx_layer(4),
        ApricotRenderBucket::Pass6PostComposite
    );
    assert_eq!(
        bucket_from_avfx_layer(5),
        ApricotRenderBucket::Pass7SkyLayer
    );
    assert_eq!(
        bucket_from_avfx_layer(8),
        ApricotRenderBucket::Pass15Overlay
    );
    assert_eq!(
        bucket_from_avfx_layer(9),
        ApricotRenderBucket::Pass8PreWater
    );
    assert_eq!(
        bucket_from_avfx_layer(10),
        ApricotRenderBucket::Pass9PostSsr
    );
    assert_eq!(
        bucket_from_avfx_layer(11),
        ApricotRenderBucket::Pass10PostFog
    );
}

#[test]
fn r12_apricot_shpk_native_load() {
    use crate::renderer::{
        APRICOT_PASS_0, APRICOT_SAMPLER_DOF_LUT, APRICOT_SAMPLER_TONEMAP, APRICOT_SHPK_PATHS,
        dxbc_ps_output_count,
    };
    let dir = game_dir();
    let mut assets = GameAssets::open(dir).unwrap();
    for path in APRICOT_SHPK_PATHS {
        let bytes = assets.read_bytes(path).unwrap();
        let pkg = ShpkPackage::parse(path, &bytes).unwrap();
        let pass = pkg
            .select_pass_by_id(&[], &[], APRICOT_PASS_0)
            .unwrap_or_else(|| panic!("{path} missing PASS_0"));
        let ps = &pkg.pixel_shaders[pass.ps_index as usize];
        assert_eq!(
            dxbc_ps_output_count(&ps.bytecode),
            2,
            "{path} PS should output SV_Target0 + SV_Target1"
        );
        let has_tm = ps
            .samplers
            .iter()
            .chain(ps.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_TONEMAP);
        let has_dof = ps
            .samplers
            .iter()
            .chain(ps.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_DOF_LUT);
        assert!(has_tm, "{path} missing g_ToneMapSampler");
        assert!(has_dof, "{path} missing g_DofLutSampler");
    }
}

#[test]
fn quick_no_assets_r14_avfx_fresnel_and_uv_rot_parse() {
    use crate::assets::avfx::AvfxBlendMode;

    assert_ne!(AvfxBlendMode::Subtract, AvfxBlendMode::Multiply);
    assert_ne!(AvfxBlendMode::Screen, AvfxBlendMode::Additive);
}

#[test]
fn r14_avfx_fresnel_and_uv_rot_parse() {
    use crate::assets::avfx::parse_avfx;
    let dir = game_dir();
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0452_y.avfx")
        .unwrap();
    let parsed = parse_avfx(&bytes);
    assert!(
        !parsed.particles.is_empty(),
        "expected parsed particles in igene_0452_y.avfx"
    );
    let p0 = &parsed.particles[0];
    assert_eq!(
        p0.render.fresnel.fresnel_type, 1,
        "expected FrsT == 1 on Ptcl[0]"
    );
    assert!(
        !p0.render.fresnel.exp_curve.keys.is_empty(),
        "expected non-empty FrC exp curve on Ptcl[0]"
    );
    assert!(
        !p0.render.fresnel.col_begin_rgb.keys.is_empty(),
        "expected non-empty ColB RGB curve on Ptcl[0]"
    );
    assert!(
        !p0.render.fresnel.col_end_rgb.keys.is_empty(),
        "expected non-empty ColE RGB curve on Ptcl[0]"
    );
}

#[test]
fn r20_waterfall_avfx_parse_and_fresnel() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::eval_fresnel_params;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0967_y1.avfx")
        .expect("read igene_0967_y1.avfx");
    let parsed = parse_avfx(&bytes);
    assert_eq!(
        parsed.particles.len(),
        15,
        "igene_0967_y1.avfx must keep all 15 particles including untextured Model Ptcl[1] & LightModel Ptcl[6]"
    );
    assert_eq!(
        parsed.particles[0].render.cull_mode, 0,
        "Ptcl[0] CulT=3 -> double-sided"
    );
    assert_eq!(
        parsed.particles[2].render.cull_mode, 0,
        "Ptcl[2] CulT=3 -> double-sided"
    );

    // Ptcl[10] (waterfall sheet) has Fresnel ColB.A=0.0, ColE.A>0 (or ColE default 1.0):
    // cb4[2] (edge_rgba, |N.V|=0) must get ColB, cb4[3] (center_rgba, |N.V|=1) must get ColE.
    let (edge, center, ctrl) = eval_fresnel_params(&parsed.particles[10], 0.0, true);
    assert_eq!(ctrl[1], 1.0);
    assert!(
        edge[3] < 0.01,
        "ColB.A=0 must map to edge cb4[2], got {}",
        edge[3]
    );
    assert!(
        center[3] > 0.9,
        "ColE.A=1 must map to center cb4[3], got {}",
        center[3]
    );

    let trough = &parsed.particles[9];
    assert_eq!(
        trough.kind,
        crate::assets::avfx::AvfxParticleKind::Quad,
        "igene_0967_y1 Ptcl[9] must be Quad"
    );
    assert!(
        trough.resolved.spawn_on_start,
        "igene_0967_y1 Ptcl[9] must spawn_on_start"
    );
    let mut pool = crate::renderer::vfx::sim::EmitterPoolState::new_prewarmed(
        trough,
        trough.render.count,
        967,
    );
    for _ in 0..600 {
        pool.step_one_tick(trough);
    }
    assert_eq!(pool.particles.len(), 1);
    let p = &pool.particles[0];
    assert_eq!(p.rot, glam::Vec3::ZERO);
    assert_eq!(p.ang_vel, glam::Vec3::ZERO);
    assert!((p.scale_mul - 1.0).abs() < 1e-6);
}

#[test]
fn r21_waterfall_simple_particles_and_retail_glare_shcds() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::vfx::sim::EmitterPoolState;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    // 1. Retail bloom shaders used in PostEffectManager::RenderGlare
    for path in [
        "shader/sm5/posteffect/GaussBlur5x5_Linear.shcd",
        "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
        "shader/sm5/posteffect/MergeTextures1.shcd",
    ] {
        let shcd_bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &shcd_bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }

    // 2. Waterfall Partition (`igene_1078f1.avfx`) simple-particle splash & bubbles (`bSCt=1`, `Smpl`)
    let wf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx")
        .expect("read igene_1078f1.avfx");
    let wf = parse_avfx(&wf_bytes);
    assert_eq!(wf.particles.len(), 5);

    let splash = &wf.particles[3];
    let s3 = splash
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[3] must parse Smpl");
    assert_eq!(s3.create_count, 40);
    assert!((s3.life_frames - 30.0).abs() < 1e-3);
    assert!((s3.eval_color(2.0)[3] - (140.0 / 255.0)).abs() < 1e-3);

    let bubbles = &wf.particles[4];
    let s4 = bubbles
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[4] must parse Smpl");
    assert_eq!(s4.create_count, 30);
    assert_eq!(s4.uv_cell_u, 8);
    assert_eq!(s4.uv_cell_v, 2);

    // 3. Modl.VEmt emitter vertices & Smpl.IJMN injection resolution
    assert_eq!(s3.inject_model_index, 2);
    assert_eq!(s3.inject_positions.len(), 7);
    assert_eq!(s4.inject_model_index, 2);
    assert_eq!(s4.inject_positions.len(), 7);
    for p in &s4.inject_positions {
        assert!((0.45..=0.52).contains(&p[1]), "unexpected VEmt y={}", p[1]);
        assert!((0.70..=0.80).contains(&p[2]), "unexpected VEmt z={}", p[2]);
    }

    let wp_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0967_y1.avfx")
        .expect("read igene_0967_y1.avfx");
    let wp = parse_avfx(&wp_bytes);
    let wp_smpl = wp
        .particles
        .iter()
        .filter_map(|p| p.simple.as_ref())
        .next()
        .expect("igene_0967_y1 must have Smpl particle");
    assert_eq!(wp_smpl.inject_model_index, 7);
    assert_eq!(wp_smpl.inject_positions.len(), 4);

    assert!(splash.resolved.spawn_on_start && bubbles.resolved.spawn_on_start);
    assert_eq!(s3.create_interval, 2.);
    assert_eq!(s4.create_interval, 7.);
    let mut pool = EmitterPoolState::new(splash, splash.render.count, 1337);
    assert!(
        !pool.is_persistent,
        "simple particle pool must not be persistent"
    );
    assert!(
        pool.particles.len() >= 10,
        "pre-warmed splash pool must have active particles, got {}",
        pool.particles.len()
    );
    let max_spread = pool
        .particles
        .iter()
        .map(|p| p.pos_local.length())
        .fold(0.0f32, f32::max);
    assert!(
        max_spread > 0.05,
        "splash particles must spread across spawn area/velocity, got {max_spread}"
    );
    // Four complete sprite lifetimes later the same owner must still produce young droplets.
    for _ in 0..240 {
        pool.step_one_tick(splash);
    }
    assert!(pool.particles.len() >= 10 && pool.particles.len() <= 40);
    assert!(pool.particles.iter().any(|p| p.age_sec < 0.15));
    assert!(pool.particles.iter().any(|p| p.age_sec > 0.5));
}

#[test]
fn r21b_incense_and_waterfall_root_lighting_spfr_and_smpl_flags() {
    use crate::assets::avfx::parse_avfx;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    let wf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx")
        .expect("read igene_1078f1.avfx");
    let wf = parse_avfx(&wf_bytes);
    assert!((wf.soft_particle_fade_range - 0.05).abs() < 1e-3);
    assert!((wf.particles[3].render.soft_particle_fade_range - 0.05).abs() < 1e-3);
    assert!((wf.particles[4].render.soft_particle_fade_range - 0.05).abs() < 1e-3);
    let s3 = wf.particles[3]
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[3] Smpl");
    assert!(s3.create_new);
    assert_eq!(s3.inject_pos_type, 1);

    let incense_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0452_y.avfx")
        .expect("read igene_0452_y.avfx");
    let incense = parse_avfx(&incense_bytes);
    assert_eq!(incense.dir_light_source_type, 0);
    assert_eq!(incense.point_light1_source, 0);
    assert_eq!(incense.point_light2_source, 0);
    assert!((incense.soft_particle_fade_range - 0.40).abs() < 1e-3);
    assert!(incense.particles[0].render.dir_light_enabled);
    assert!(!incense.particles[0].render.point_light_enabled);
}

#[test]
fn quick_no_assets_avfx_apricot_tcct_tcat_and_jellyfish_waterfall_parse() {
    use crate::renderer::vfx::native_apricot::{
        APRICOT_KEY_COLOR2_AOP, APRICOT_KEY_COLOR2_COP, APRICOT_VAL_COLOR2_AOP_MAX,
        APRICOT_VAL_COLOR2_AOP_MIN, APRICOT_VAL_COLOR2_AOP_MUL, APRICOT_VAL_COLOR2_AOP_NONE,
        APRICOT_VAL_COLOR2_COP_ADD, APRICOT_VAL_COLOR2_COP_MAX, APRICOT_VAL_COLOR2_COP_MIN,
        APRICOT_VAL_COLOR2_COP_MUL, APRICOT_VAL_COLOR2_COP_NONE, APRICOT_VAL_COLOR2_COP_SUB,
        ApricotSceneRequest, ApricotShpkKind, build_apricot_scene_keys,
    };
    use crate::renderer::vfx::windmill_quadrants;

    let expected_cop = [
        (0, APRICOT_VAL_COLOR2_COP_MUL),
        (1, APRICOT_VAL_COLOR2_COP_ADD),
        (2, APRICOT_VAL_COLOR2_COP_SUB),
        (3, APRICOT_VAL_COLOR2_COP_MAX),
        (4, APRICOT_VAL_COLOR2_COP_MIN),
        (5, APRICOT_VAL_COLOR2_COP_NONE),
    ];
    for (cop, val) in expected_cop {
        let req = ApricotSceneRequest {
            color2_en: true,
            color2_cop: cop,
            color2_aop: 0,
            ..ApricotSceneRequest::default()
        };
        let (ov, _) = build_apricot_scene_keys(ApricotShpkKind::Model, &req);
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_COP, val)));
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_AOP, APRICOT_VAL_COLOR2_AOP_MUL)));
    }
    let expected_aop = [
        (0, APRICOT_VAL_COLOR2_AOP_MUL),
        (1, APRICOT_VAL_COLOR2_AOP_MAX),
        (2, APRICOT_VAL_COLOR2_AOP_MIN),
        (3, APRICOT_VAL_COLOR2_AOP_NONE),
    ];
    for (aop, val) in expected_aop {
        let req = ApricotSceneRequest {
            color2_en: true,
            color2_cop: 5,
            color2_aop: aop,
            ..ApricotSceneRequest::default()
        };
        let (ov, _) = build_apricot_scene_keys(ApricotShpkKind::Model, &req);
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_COP, APRICOT_VAL_COLOR2_COP_NONE)));
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_AOP, val)));
    }

    for mirror in [false, true] {
        let quads = windmill_quadrants(mirror);
        assert_eq!(quads.len(), 4);
        let mut center_count = 0usize;
        let mut outer_corner_count = 0usize;
        for (p_fracs, uvs) in quads {
            for k in 0..4 {
                let (fx, fy) = p_fracs[k];
                if (fx, fy) == (0.0, 0.0) {
                    assert_eq!(uvs[k], (0.5, 0.5));
                    center_count += 1;
                } else if fx.abs() == 1.0 && fy.abs() == 1.0 {
                    assert_eq!(uvs[k], (-0.5, -0.5));
                    outer_corner_count += 1;
                }
            }
        }
        assert_eq!(center_count, 4);
        assert_eq!(outer_corner_count, 4);
    }
}

#[test]
fn avfx_apricot_tcct_tcat_and_jellyfish_waterfall_parse() {
    use crate::assets::avfx::{AvfxParticleKind, parse_avfx};
    use crate::renderer::vfx::compute_particle_tint_rgba;
    let dir = game_dir();
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    let jf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0710_u.avfx")
        .expect("read igene_0710_u.avfx");
    let jf = parse_avfx(&jf_bytes);
    let lm = &jf.particles[1];
    assert!(
        matches!(
            lm.kind,
            AvfxParticleKind::Model {
                is_light_model: true,
                ..
            }
        ),
        "expected Jellyfish Ptcl[1] LightModel, got {:?}",
        lm.kind
    );
    assert_eq!(lm.render.rot_base_dir, 6);
    let wm = &jf.particles[2];
    assert_eq!(wm.kind, AvfxParticleKind::Windmill);
    assert!(
        (wm.render.scale[0] - 3.0).abs() < 1e-2,
        "got scale[0]={}",
        wm.render.scale[0]
    );
    assert!(
        (wm.render.scale[1] - 3.0).abs() < 1e-2,
        "got scale[1]={}",
        wm.render.scale[1]
    );
    assert_eq!(wm.render.count, 1);
    assert_eq!(wm.render.windmill_uv_type, 0);

    let wf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx")
        .expect("read igene_1078f1.avfx");
    let wf = parse_avfx(&wf_bytes);
    let wf_model = &wf.particles[2];
    assert!(
        matches!(
            wf_model.kind,
            AvfxParticleKind::Model {
                is_light_model: false,
                ..
            }
        ),
        "expected Waterfall Ptcl[2] Model, got {:?}",
        wf_model.kind
    );
    assert!(wf_model.textures.tc[1].binding.enabled);
    assert_eq!(wf_model.textures.tc[1].binding.color_op, 5);
    assert_eq!(wf_model.textures.tc[1].binding.alpha_op, 0);

    let bubbles = &wf.particles[4];
    let smpl = bubbles.simple.as_ref().expect("igene_1078f1 Ptcl[4] Smpl");
    let raw_a = smpl.eval_color(2.0)[3];
    assert!(raw_a < 0.10, "expected low Smpl alpha ~0.059, got {raw_a}");
    let tint = compute_particle_tint_rgba(bubbles, [1.0; 4], 2.0, 1.0, Default::default());
    assert!(
        tint[3] > 0.20,
        "Col.SclA=5.0 must apply before clamp (raw_a={raw_a}, final_a={})",
        tint[3]
    );
}

#[test]
fn retail_apricot_housing_clock_fields() {
    use crate::assets::avfx::{AvfxParticleKind, parse_avfx};
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let mut load = |name| {
        let path = format!("bgcommon/hou/common/vfx_hou_ind1/eff/{name}.avfx");
        parse_avfx(&assets.read_bytes(&path).unwrap())
    };
    let smoke = load("igene_0452_y");
    let smoke = &smoke.particles[0];
    assert_eq!(smoke.curves.life_frames, 80.);
    assert_eq!(smoke.resolved.emit_override_life, Some(250.));
    assert_eq!(smoke.resolved.emit_override_variation, 30);
    assert_eq!(smoke.resolved.emit.create_interval.eval(2., -1.), 90.);
    assert!(!smoke.resolved.spawn_on_start);

    let holo = load("igene1397b_y");
    assert!(holo.particles.iter().all(|p| p.render.depth_test));
    assert_eq!(
        holo.particles
            .iter()
            .filter(|p| p.render.depth_write)
            .count(),
        2
    );
    assert!(smoke.render.depth_test && !smoke.render.depth_write);
    for (index, brightness) in [(12, 10.), (9, 5.)] {
        let panel = holo
            .particles
            .iter()
            .find(|p| {
                matches!(p.kind, AvfxParticleKind::Model { model_index, .. } if model_index == index)
                    && p.render.blend_mode == 10
            })
            .unwrap();
        assert!(panel.resolved.spawn_on_start);
        assert_eq!(panel.resolved.emit_count, 1);
        assert_eq!(
            (
                panel.curves.life_frames,
                panel.curves.loop_start_frames,
                panel.curves.loop_end_frames
            ),
            (200., 0., 200.)
        );
        let variation = panel.curves.color_variation.as_ref().unwrap();
        for (channel, amplitude) in variation.channels[..3].iter().zip([0.10, 0.11, 0.10]) {
            let (mode, curve) = channel.as_ref().unwrap();
            assert_eq!(*mode, 0);
            assert!((curve.eval(5., 0.) - amplitude).abs() < 1e-5);
        }
        let source = &panel.resolved.parent_colors[0];
        assert_eq!(source.mode, crate::assets::avfx::ColorInheritance::Live);
        let mut parent_tint = [1.; 4];
        source.modulate(&mut parent_tint, 6.);
        let expected = if index == 12 {
            [2., 2., 2., 106. / 255.]
        } else {
            [1., 1., 1., 0.5]
        };
        for (actual, authored) in parent_tint.into_iter().zip(expected) {
            assert!((actual - authored).abs() < 1e-5);
        }
        assert_eq!(panel.curves.bri.eval(30., 1.), brightness);
    }
}

#[test]
fn retail_message_book_sparkles_persist_and_shower_steam_uses_model_vertices() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::vfx::sim::EmitterPoolState;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();

    let msgbook = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0010_u.avfx")
            .unwrap(),
    );
    let finite_sparkles: Vec<_> = msgbook
        .particles
        .iter()
        .filter(|d| d.curves.life_frames >= 0.0)
        .collect();
    assert!(
        finite_sparkles.len() >= 2,
        "Message Book Stand AVFX must resolve finite sparkle particles"
    );
    for desc in finite_sparkles {
        assert!(
            !desc.resolved.spawn_on_start,
            "flattened sparkle must be continuous"
        );
        assert!(
            !desc.resolved.emit.create_interval.keys.is_empty(),
            "flattened sparkle must inherit continuous CrI from parent emitter"
        );
    }
    for desc in &msgbook.particles {
        let mut pool = EmitterPoolState::new(desc, 1, 1);
        for _ in 0..150 {
            pool.step_one_tick(desc);
        }
        assert!(
            !pool.particles.is_empty(),
            "Message Book Stand particle must remain alive past 0.8s (150 frames)"
        );
    }

    let shower = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0285_y.avfx")
            .unwrap(),
    );
    let steam = shower
        .particles
        .iter()
        .find(|p| p.resolved.emit.emitter_variety == 5)
        .expect("Shower Stand AVFX must include EVT=5 model emitter");
    assert!(steam.resolved.emit.model_index >= 0);
    assert!(
        steam
            .resolved
            .emit
            .model_positions
            .iter()
            .any(|pos| pos[1] > 1.0),
        "EVT=5 steam must populate elevated Modl.VEmt vertices"
    );
    assert_eq!(steam.render.rot_base_dir, 5);
    let mut steam_pool = EmitterPoolState::new(steam, 1, 7);
    for _ in 0..10 {
        steam_pool.step_one_tick(steam);
    }
    assert!(
        steam_pool.particles.iter().any(|p| p.pos_local.y > 0.5),
        "spawned EVT=5 steam must originate at elevated model vertices, not (0,0,0)"
    );

    let holo = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene1397b_y.avfx")
            .unwrap(),
    );
    let boot_flashes: Vec<_> = holo
        .particles
        .iter()
        .filter(|d| d.resolved.emit.emitter_variety == 5 && d.resolved.emit.model_index >= 10)
        .collect();
    assert_eq!(boot_flashes.len(), 2);
    for flash in boot_flashes {
        assert!(
            flash
                .resolved
                .emit
                .timeline_end_frame
                .is_some_and(|end| end <= 10.0),
            "Holodisplay boot-flash quad must carry finite TmLn.Item EdTm: {:?}",
            flash.resolved.emit.timeline_end_frame
        );
        let pool = EmitterPoolState::new_prewarmed(flash, 1, 1);
        assert!(
            pool.particles.is_empty(),
            "Holodisplay boot-flash quad must expire cleanly during warmup"
        );
    }
    let steady_panels = holo
        .particles
        .iter()
        .filter(|d| {
            matches!(
                d.kind,
                crate::assets::avfx::AvfxParticleKind::Model { model_index, .. }
                    if model_index == 12 || model_index == 9
            )
        })
        .count();
    assert!(steady_panels >= 2);
}

#[test]
fn retail_marimo_lamp_apricot_uvset_exact_shader_hits() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::vfx::native_apricot::{
        APRICOT_PASS_0, APRICOT_SHPK_PATHS, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys, retail_apricot_uv_set_count,
    };

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    let req_from_desc = |desc: &crate::assets::avfx::AvfxParticleDesc, uv_scale_1000: bool| {
        let td = &desc.textures.td.binding;
        let dist_on = td.enabled && (td.affect_t1 || td.affect_t2 || td.affect_t3 || td.affect_t4);
        let color_slot = |idx: usize| -> (bool, u8, bool, i32, i32) {
            let slot = &desc.textures.tc[idx];
            let en = if idx == 0 {
                !desc.textures.primary_path().is_empty()
            } else {
                slot.binding.enabled && slot.path.is_some()
            };
            (
                en,
                slot.binding.uv_set.min(3) as u8,
                slot.binding.color_to_alpha,
                slot.binding.color_op,
                slot.binding.alpha_op,
            )
        };
        let (c1_en, c1_uv, c1_c2a, _, _) = color_slot(0);
        let (c2_en, c2_uv, c2_c2a, c2_cop, c2_aop) = color_slot(1);
        let (c3_en, c3_uv, c3_c2a, c3_cop, c3_aop) = color_slot(2);
        let (c4_en, c4_uv, c4_c2a, c4_cop, c4_aop) = color_slot(3);
        ApricotSceneRequest {
            blend_enc: desc.render.blend_kind.shader_key(),
            soft_particle: desc.render.soft_particle,
            color1_en: c1_en,
            color1_uv: c1_uv,
            color1_c2a: c1_c2a,
            screen_refract: desc.textures.tc[0].binding.use_screen_copy,
            color2_en: c2_en,
            color2_uv: c2_uv,
            color2_c2a: c2_c2a,
            color2_cop: c2_cop,
            color2_aop: c2_aop,
            color3_en: c3_en,
            color3_uv: c3_uv,
            color3_c2a: c3_c2a,
            color3_cop: c3_cop,
            color3_aop: c3_aop,
            color4_en: c4_en,
            color4_uv: c4_uv,
            color4_c2a: c4_c2a,
            color4_cop: c4_cop,
            color4_aop: c4_aop,
            dist_en: dist_on && desc.textures.td_path().is_some(),
            dist_uv: td.uv_set.min(3) as u8,
            dist_t1: td.affect_t1,
            dist_t2: td.affect_t2,
            dist_t3: td.affect_t3,
            dist_t4: td.affect_t4,
            normal_en: desc.textures.tn.binding.enabled && desc.textures.tn_path().is_some(),
            normal_uv: desc.textures.tn.binding.uv_set.min(3) as u8,
            refl_en: desc.textures.tr.binding.enabled,
            refl_cop: desc.textures.tr.binding.color_op,
            palette_en: desc.textures.tp.binding.enabled && desc.textures.tp_path().is_some(),
            dir_light: desc.render.dir_light_enabled,
            point_light_count: 0,
            uv_set_count: retail_apricot_uv_set_count(desc.kind, desc.textures.uv_set_count),
            uv_scale_1000,
        }
    };

    // 1. Marimo Lamp outer halo (`igene_0776au.avfx Ptcl[1]`): exact cost=0 hit on apricot_shape node[3512] (VS[38], PS[2756]).
    let shape_bytes = assets.read_bytes(APRICOT_SHPK_PATHS[1]).unwrap();
    let shape_pkg = ShpkPackage::parse(APRICOT_SHPK_PATHS[1], &shape_bytes).unwrap();
    let halo_avfx = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0776au.avfx")
            .unwrap(),
    );
    let halo_ptcl = &halo_avfx.particles[1];
    assert_eq!(halo_ptcl.textures.uv_set_count, 1);
    let halo_req = req_from_desc(halo_ptcl, true);
    let (halo_ov, halo_hard) = build_apricot_scene_keys(ApricotShpkKind::Shape, &halo_req);
    let exact_halo_node = shape_pkg
        .select_node_with_scene_keys(&halo_ov, &[], shape_pkg.subview_defaults)
        .expect("igene_0776au Ptcl[1] must hit apricot_shape.shpk exact hash table (cost=0)");
    assert_eq!(exact_halo_node.selector, shape_pkg.nodes[3512].selector);
    let halo_pass = shape_pkg
        .select_pass_weighted(&halo_ov, &halo_hard, APRICOT_PASS_0)
        .expect("PASS_0");
    assert_eq!((halo_pass.vs_index, halo_pass.ps_index), (38, 2756));

    // 2. Marimo Lamp inner orb (`igene_0776_u.avfx Ptcl[0]`): exact cost=0 hit on apricot_model node[2592] (VS[3], PS[2072]).
    let model_bytes = assets.read_bytes(APRICOT_SHPK_PATHS[2]).unwrap();
    let model_pkg = ShpkPackage::parse(APRICOT_SHPK_PATHS[2], &model_bytes).unwrap();
    let orb_avfx = parse_avfx(
        &assets
            .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0776_u.avfx")
            .unwrap(),
    );
    let orb_ptcl = &orb_avfx.particles[0];
    assert_eq!(orb_ptcl.textures.uv_set_count, 3);
    let orb_req = req_from_desc(orb_ptcl, false);
    let (orb_ov, orb_hard) = build_apricot_scene_keys(ApricotShpkKind::Model, &orb_req);
    let exact_orb_node = model_pkg
        .select_node_with_scene_keys(&orb_ov, &[], model_pkg.subview_defaults)
        .expect("igene_0776_u Ptcl[0] must hit apricot_model.shpk exact hash table (cost=0)");
    assert_eq!(exact_orb_node.selector, model_pkg.nodes[2592].selector);
    let orb_pass = model_pkg
        .select_pass_weighted(&orb_ov, &orb_hard, APRICOT_PASS_0)
        .expect("PASS_0");
    assert_eq!((orb_pass.vs_index, orb_pass.ps_index), (3, 2072));
}
