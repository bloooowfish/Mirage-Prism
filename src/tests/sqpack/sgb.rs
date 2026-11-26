use crate::assets::GameAssets;
use crate::tests::fixtures::game_dir;

#[test]
fn retail_shaft_sources_stay_local_and_optional() {
    use crate::renderer::lightshaft::shaft_lighting;
    use crate::scene::{Scene, TableCustomOptions};
    use glam::Vec3;
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let shader_path = "shader/sm5/shpk/lightshaft.shpk";
    let package = crate::assets::shpk::ShpkPackage::parse(
        shader_path,
        &assets.read_bytes(shader_path).unwrap(),
    )
    .unwrap();
    for (catalog, models, linked, directional) in [
        (
            1194,
            &["com_lightshaft_00.mdl", "com_lightshaft_00.mdl"][..],
            true,
            true,
        ),
        (1457, &["fun_b0_m1327c.mdl"][..], false, true),
        (1549, &["fun_b0_m1419b.mdl"][..], false, false),
        (1397, &["fun_b0_m1267a.mdl"][..], false, false),
    ] {
        let scene = Scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        let shafts: Vec<_> = scene
            .draw_items
            .iter()
            .filter(|i| models.iter().any(|s| i.mdl_path.ends_with(s)))
            .collect();
        assert_eq!(shafts.len(), models.len());
        let mut env = scene.env.evaluate_at(12.0, Vec3::ZERO);
        for shaft in shafts {
            let material_path = scene.resolved_material_path(shaft, 0).unwrap();
            let material =
                crate::assets::mtrl::MtrlFile::parse(&assets.read_bytes(&material_path).unwrap())
                    .unwrap();
            assert_eq!(material.shpk_name, "lightshaft.shpk");
            let selected = package.select_main_pass(&material.shader_keys).unwrap();
            assert_eq!(selected.vs_index, u32::from(directional));
            let emitter = shaft.shaft_light.map(|idx| &scene.point_lights[idx]);
            assert_eq!(emitter.is_some(), linked);
            let axis = emitter.map_or(Vec3::Z, |e| e.world.z_axis.truncate().normalize());
            env.sun_dir = -axis;
            env.celestial_light_ray = axis;
            env.is_day = true;
            assert!(shaft_lighting(directional, emitter, &env).is_some());
            if linked {
                env.sun_dir = -env.sun_dir;
                env.celestial_light_ray = -env.celestial_light_ray;
                assert!(shaft_lighting(directional, emitter, &env).is_none());
            }
            env.is_day = false;
            assert_eq!(
                shaft_lighting(directional, emitter, &env).is_some(),
                !directional
            );
        }
    }
}

#[test]
fn retail_window_obset_controls_authored_parts_and_weather() {
    use crate::scene::{Scene, TableCustomOptions};
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    for (catalog, expected, is_night) in [(561, 1, false), (1388, 2, false), (1072, 1, true)] {
        let scene = Scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        let controls: Vec<_> = scene
            .draw_items
            .iter()
            .filter_map(|i| i.object_behavior.as_ref())
            .collect();
        assert_eq!(controls.len(), expected);
        for control in controls {
            assert_eq!(control.evaluate(2, 0.0), (true, f32::from(is_night)));
            assert_eq!(control.evaluate(2, 12.0), (true, f32::from(!is_night)));
            if is_night {
                assert_eq!(control.evaluate(8, 12.0), (true, 1.0));
                assert_eq!(control.evaluate(118, 0.0), (true, 0.0));
            }
        }
    }
}

#[test]
fn catalog_111_vfx_parent_stops_at_two_seconds() {
    use crate::scene::{AnimEvalContext, Scene, TableCustomOptions, eval_anim_chain};
    let mut assets = GameAssets::open(game_dir()).expect("open local SqPack");
    let scene =
        Scene::build_table_only(&mut assets, Some(111), 0, &TableCustomOptions::default()).unwrap();
    let inst = scene
        .vfx_instances
        .iter()
        .find(|v| v.asset_path.ends_with("/igene_0111_o.avfx"))
        .unwrap();
    let active = |t| {
        let ctx = AnimEvalContext {
            time_sec: t,
            eorzea_hour: 12.0,
            seed: inst.anim_seed,
        };
        let ev = eval_anim_chain(
            inst.root_world,
            &inst.anim_chain,
            ctx,
            true,
            true,
            inst.base_vfx_active,
        );
        ev.visible && ev.vfx_active
    };
    assert!(active(0.0) && active(1.99));
    assert!(!active(2.0));
}

#[test]
fn r20_sgb_default_stain_and_stain_colors() {
    use crate::scene::extract_sgb_default_stain;

    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let cases = [
        (
            "bgcommon/hou/indoor/general/0829/asset/fun_b0_m0829.sgb",
            27u8,
            (142u8, 88u8, 27u8),
        ),
        (
            "bgcommon/hou/indoor/general/0702/asset/fun_b0_m0702.sgb",
            23u8,
            (153u8, 110u8, 63u8),
        ),
        (
            "bgcommon/hou/indoor/general/1238/asset/fun_b0_m1238.sgb",
            61u8,
            (131u8, 176u8, 210u8),
        ),
        (
            "bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776.sgb",
            56u8,
            (30u8, 42u8, 33u8),
        ),
    ];
    for (sgb_path, expected_id, (r, g, b)) in cases {
        let bytes = assets.read_bytes(sgb_path).expect("read SGB");
        let got_id = extract_sgb_default_stain(&bytes);
        assert_eq!(
            got_id, expected_id,
            "DefaultStainIndex mismatch for {sgb_path}"
        );
        let lin = assets.stain_rgb(got_id);
        let exp = [
            (r as f32 / 255.0).powi(2),
            (g as f32 / 255.0).powi(2),
            (b as f32 / 255.0).powi(2),
        ];
        for ch in 0..3 {
            assert!(
                (lin[ch] - exp[ch]).abs() < 1e-3,
                "stain_rgb({got_id})[{ch}]={} != {}",
                lin[ch],
                exp[ch]
            );
        }
    }
    // Child SGB 0776a has no default stain (0), so it inherits parent 0776's 56.
    let child_bytes = assets
        .read_bytes("bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776a.sgb")
        .expect("read child SGB 0776a");
    assert_eq!(extract_sgb_default_stain(&child_bytes), 0);

    // Explicitly dyed stain 51 (used on one Shoji Screen) matches ObjectStainTable (101, 130, 65).
    let lin51 = assets.stain_rgb(51);
    let exp51 = [
        (101.0f32 / 255.0).powi(2),
        (130.0f32 / 255.0).powi(2),
        (65.0f32 / 255.0).powi(2),
    ];
    for ch in 0..3 {
        assert!((lin51[ch] - exp51[ch]).abs() < 1e-3);
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "remediation: separate retail furniture fixtures into individual SGB regression tests"
)]
fn r18_real_housing_animations_sqpack() {
    use crate::scene::sgb_timeline::{SgClockHand, evaluate_sgb_timelines};
    use crate::scene::{AnimEvalContext, Scene, TableCustomOptions, eval_anim_chain};

    let game = game_dir();
    assert!(
        game.exists(),
        "Required fixture missing: {}",
        game.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    // 1. Jellyfish Lamp (cat=766, fun_b0_m0710.sgb -> fun_b0_m0710a.sgb + igene_0710_u.avfx)
    let m0710 = assets
        .read_bytes("bgcommon/hou/indoor/general/0710/asset/fun_b0_m0710.sgb")
        .unwrap();
    let tl_710 = evaluate_sgb_timelines(&m0710, 0);
    let outer_ctrl = tl_710
        .tracks
        .get(&1)
        .and_then(|t| t.transform_ctrl)
        .expect("expected CTRL_5 on id=1 in fun_b0_m0710.sgb");
    assert!(outer_ctrl.loop_anim);
    let tr = outer_ctrl.translation.expect("expected translation timer");
    assert!((tr.target[1] - 0.1).abs() < 1e-4);
    assert!((tr.period1_sec - 3.0).abs() < 1e-4);
    assert_eq!(tr.repeat_mode, 1);
    assert!(
        tl_710
            .tracks
            .get(&2)
            .and_then(|t| t.transform_ctrl)
            .is_none(),
        "point light id=2 must not be targeted by outer CTRL_5"
    );

    let m0710a = assets
        .read_bytes("bgcommon/hou/indoor/general/0710/asset/fun_b0_m0710a.sgb")
        .unwrap();
    let tl_710a = evaluate_sgb_timelines(&m0710a, 0);
    let inner_ctrl = tl_710a
        .tracks
        .get(&2)
        .and_then(|t| t.transform_ctrl)
        .expect("expected CTRL_5 on id=2 in fun_b0_m0710a.sgb");
    let sc = inner_ctrl.scale.expect("expected scale timer on tentacles");
    assert!((sc.target[1] - 1.2).abs() < 1e-4);
    assert!((sc.period1_sec - 2.0).abs() < 1e-4);
    assert_eq!(sc.repeat_mode, 1);

    // Full Scene::build_table_only for Jellyfish Lamp (cat=766)
    let jf_scene =
        Scene::build_table_only(&mut assets, Some(766), 0, &TableCustomOptions::default())
            .expect("build Jellyfish Lamp scene");
    let bell = jf_scene
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710a.mdl"))
        .expect("bell draw item");
    let tentacles = jf_scene
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710b.mdl"))
        .expect("tentacles draw item");
    let jf_vfx = jf_scene
        .vfx_instances
        .iter()
        .find(|v| v.asset_path.contains("igene_0710_u.avfx"))
        .expect("jellyfish VFX instance");
    assert!(!bell.anim_chain.is_empty());
    assert!(!tentacles.anim_chain.is_empty());
    assert!(
        !jf_vfx.anim_chain.is_empty(),
        "jellyfish VFX must inherit outer bob chain"
    );

    let bell_t0 = eval_anim_chain(
        bell.root_world,
        &bell.anim_chain,
        AnimEvalContext {
            time_sec: 0.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let bell_t3 = eval_anim_chain(
        bell.root_world,
        &bell.anim_chain,
        AnimEvalContext {
            time_sec: 3.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let bell_t6 = eval_anim_chain(
        bell.root_world,
        &bell.anim_chain,
        AnimEvalContext {
            time_sec: 6.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    assert!((bell_t0.world.w_axis.y - 0.60).abs() < 1e-3);
    assert!((bell_t3.world.w_axis.y - 0.70).abs() < 1e-3);
    assert!((bell_t6.world.w_axis.y - 0.60).abs() < 1e-3);

    let tent_t0 = eval_anim_chain(
        tentacles.root_world,
        &tentacles.anim_chain,
        AnimEvalContext {
            time_sec: 0.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let tent_t2 = eval_anim_chain(
        tentacles.root_world,
        &tentacles.anim_chain,
        AnimEvalContext {
            time_sec: 2.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let tent_t4 = eval_anim_chain(
        tentacles.root_world,
        &tentacles.anim_chain,
        AnimEvalContext {
            time_sec: 4.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    assert!((tent_t0.world.y_axis.truncate().length() - 1.0).abs() < 1e-3);
    assert!((tent_t2.world.y_axis.truncate().length() - 1.2).abs() < 1e-3);
    assert!((tent_t4.world.y_axis.truncate().length() - 1.0).abs() < 1e-3);

    let vfx_t0 = eval_anim_chain(
        jf_vfx.root_world,
        &jf_vfx.anim_chain,
        AnimEvalContext {
            time_sec: 0.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let vfx_t3 = eval_anim_chain(
        jf_vfx.root_world,
        &jf_vfx.anim_chain,
        AnimEvalContext {
            time_sec: 3.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    assert!(((vfx_t3.world.w_axis.y - vfx_t0.world.w_axis.y) - 0.10).abs() < 1e-3);

    // Root-only --sgb-state must not clobber child SGB auto-play animations
    let jf_state1 = Scene::build_table_only(
        &mut assets,
        Some(766),
        0,
        &TableCustomOptions {
            sgb_state: 1,
            ..Default::default()
        },
    )
    .expect("build Jellyfish Lamp state=1");
    let tent_s1 = jf_state1
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710b.mdl"))
        .expect("tentacles in state=1");
    assert!(
        tent_s1
            .anim_chain
            .iter()
            .any(|s| s.transform_ctrl.is_some()),
        "child SGB CTRL_5 must remain active when root uses --sgb-state 1"
    );

    // 2. SGRotationActionController (Summoning Bell fun_b0_m0022.sgb & Crystal Bell fun_b0_m0370.sgb)
    for path in [
        "bgcommon/hou/indoor/general/0022/asset/fun_b0_m0022.sgb",
        "bgcommon/hou/indoor/general/0370/asset/fun_b0_m0370.sgb",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let tl = evaluate_sgb_timelines(&bytes, 0);
        let rc = tl
            .tracks
            .values()
            .find_map(|n| n.rotation_ctrl)
            .unwrap_or_else(|| panic!("expected SGRotationController in {path}"));
        assert!(rc.period_frames.abs() > 1.0);
        let q0 = rc.eval_quat(0.0);
        let q1 = rc.eval_quat(1.0);
        assert!(
            q0.angle_between(q1) > 0.05,
            "expected rotation over 1s in {path}"
        );
    }

    // 3. SGClockActionController (Korpokkur Chronometer fun_b0_m1197 & Rousing Chronometer fun_b0_m1176)
    for path in [
        "bgcommon/hou/indoor/general/1197/asset/fun_b0_m1197.sgb",
        "bgcommon/hou/indoor/general/1176/asset/fun_b0_m1176.sgb",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let tl = evaluate_sgb_timelines(&bytes, 0);
        let has_hour = tl
            .tracks
            .values()
            .any(|n| n.clock_hand == Some(SgClockHand::Hour));
        let has_min = tl
            .tracks
            .values()
            .any(|n| n.clock_hand == Some(SgClockHand::Minute));
        assert!(
            has_hour && has_min,
            "expected Hour+Minute clock hands in {path}"
        );
    }

    // 4. SGColorActionController & dual-controller coexistence (fun_b0_m0446 & fun_b0_m0705)
    let m0446 = assets
        .read_bytes("bgcommon/hou/indoor/general/0446/asset/fun_b0_m0446.sgb")
        .unwrap();
    let tl_446 = evaluate_sgb_timelines(&m0446, 0);
    let col_446 = tl_446
        .tracks
        .values()
        .find_map(|n| n.color_ctrl)
        .expect("expected SGColorController in fun_b0_m0446.sgb");
    let c0 = col_446.eval_rgba_override(0.0).expect("color at t=0");
    let c3 = col_446.eval_rgba_override(3.0).expect("color at t=3");
    assert!(
        (c0[0] - c3[0]).abs() + (c0[1] - c3[1]).abs() + (c0[2] - c3[2]).abs() > 1e-3,
        "expected SGColorController color change over time in fun_b0_m0446"
    );

    let m0705 = assets
        .read_bytes("bgcommon/hou/indoor/general/0705/asset/fun_b0_m0705.sgb")
        .unwrap();
    let tl_705 = evaluate_sgb_timelines(&m0705, 0);
    assert!(
        tl_705.tracks.values().any(|n| n.color_ctrl.is_some()),
        "expected ActionController2 (CTRL_6) in fun_b0_m0705.sgb"
    );
    assert!(
        tl_705.tracks.values().any(|n| n.transform_ctrl.is_some()),
        "expected ActionController1 (CTRL_5) coexisting with CTRL_6 in fun_b0_m0705.sgb"
    );

    // Linear HDR intensity (not squared) + dual timer1 (BgPart) / timer2 (Light) on Illuminated Tree
    {
        let m0269b = assets
            .read_bytes("bgcommon/hou/outdoor/general/0269/asset/gar_b0_m0269b.sgb")
            .expect("Illuminated Tree fixture");
        let tl_269 = evaluate_sgb_timelines(&m0269b, 0);
        let col_269 = tl_269
            .tracks
            .values()
            .find_map(|n| n.color_ctrl)
            .expect("expected SGColorController in gar_b0_m0269b.sgb");
        let t1 = col_269.timer1.expect("expected timer1 (BgPart)");
        let t2 = col_269.timer2.expect("expected timer2 (Light)");
        let max_t1 = t1.end_linear[0].max(t1.end_linear[1]).max(t1.end_linear[2]);
        let max_t2 = t2.end_linear[0].max(t2.end_linear[1]).max(t2.end_linear[2]);
        assert!(
            max_t1 <= 3.1 && max_t2 <= 6.1 && max_t2 > max_t1,
            "HDR intensity must be linear (t1<=3, t2<=6), got max_t1={max_t1}, max_t2={max_t2}"
        );
    }

    // 5. TMFC channel_mask=2 (Shishi-odoshi fun_b0_m0698), wraparound duration (fsh_sm_m0040),
    //    Marimo Lamp VFX inheritance (fun_b0_m0776), and Aquarium MovePathTrack (fun_b0_m0456)
    let m0698 = assets
        .read_bytes("bgcommon/hou/indoor/general/0698/asset/fun_b0_m0698.sgb")
        .unwrap();
    let tl_698 = evaluate_sgb_timelines(&m0698, 0);
    let rot_only = tl_698
        .tracks
        .values()
        .flat_map(|n| n.tmfc_tracks.iter())
        .find(|t| t.channel_mask == 0x02)
        .expect("expected placement=2 rot-only TMFC in fun_b0_m0698.sgb");
    let fallback_pos = [0.123, 0.456, 0.789];
    let (eval_p, _, _) = rot_only.eval(1.0, fallback_pos, [0.0; 3], [1.0; 3]);
    assert_eq!(
        eval_p, fallback_pos,
        "rot-only TMFC must preserve fallback position"
    );

    let m0040 = assets
        .read_bytes("bgcommon/hou/indoor/gyo/sm/0040/asset/fsh_sm_m0040.sgb")
        .unwrap();
    let tl_40 = evaluate_sgb_timelines(&m0040, 0);
    let fish_tmfc = tl_40
        .tracks
        .values()
        .find_map(|n| n.tmfc.as_ref())
        .expect("expected TMFC track in fsh_sm_m0040.sgb");
    assert!(
        fish_tmfc.duration_sec > 0.5 && fish_tmfc.duration_sec <= 6.5,
        "wraparound keys must not inflate loop duration, got {}",
        fish_tmfc.duration_sec
    );

    {
        let (&marimo_cat, _) = assets
            .furniture
            .iter()
            .find(|(_, e)| e.model_key == 776)
            .expect("Marimo Lamp row");
        let marimo_scene = Scene::build_table_only(
            &mut assets,
            Some(marimo_cat),
            0,
            &TableCustomOptions::default(),
        )
        .expect("build Marimo Lamp");
        let marimo_vfx = marimo_scene
            .vfx_instances
            .iter()
            .find(|v| v.asset_path.contains("igene_0776"))
            .expect("Marimo Lamp VFX instance");
        assert!(
            !marimo_vfx.anim_chain.is_empty(),
            "Marimo Lamp VFX must inherit TMFC anim_chain"
        );
    }

    {
        let (&aq_cat, _) = assets
            .furniture
            .iter()
            .find(|(_, e)| e.model_key == 456)
            .expect("Aquarium row");
        let aq_scene = Scene::build_table_only(
            &mut assets,
            Some(aq_cat),
            0,
            &TableCustomOptions {
                aquarium_fish: vec![2],
                aquarium_trim: 1,
                aquarium_water: 1,
                ..Default::default()
            },
        )
        .expect("build Tier 4 Aquarium");
        let fish_item = aq_scene
            .draw_items
            .iter()
            .find(|d| d.anim_chain.iter().any(|s| s.move_path.is_some()))
            .expect("expected Aquarium fish DrawItem with MovePathTrack");
        let p0 = eval_anim_chain(
            fish_item.root_world,
            &fish_item.anim_chain,
            AnimEvalContext {
                time_sec: 0.0,
                ..Default::default()
            },
            true,
            true,
            true,
        )
        .world
        .w_axis
        .truncate();
        let p5 = eval_anim_chain(
            fish_item.root_world,
            &fish_item.anim_chain,
            AnimEvalContext {
                time_sec: 5.0,
                ..Default::default()
            },
            true,
            true,
            true,
        )
        .world
        .w_axis
        .truncate();
        assert!(
            p0.distance(p5) > 0.2,
            "expected Aquarium fish to swim along MovePathTrack over 5s: p0={p0:?}, p5={p5:?}"
        );
    }
}

#[test]
fn placed_group_brightness_gate_matches_retail_loft_and_partitions() {
    use crate::scene::sgb::sgb_receives_room_brightness;
    let mut assets = GameAssets::open(game_dir()).expect("open local SqPack");
    for (model, expected) in [
        (798, false),
        (493, false),
        (952, true),
        (1008, true),
        (1495, true),
    ] {
        let path = format!("bgcommon/hou/indoor/general/{model:04}/asset/fun_b0_m{model:04}.sgb");
        let bytes = assets.read_bytes(&path).expect("retail furnishing SGB");
        assert_eq!(sgb_receives_room_brightness(&bytes), expected, "{model}");
    }
    for (model, expected) in [(798, false), (1495, true)] {
        let catalog_id = assets
            .furniture
            .iter()
            .find_map(|(&id, row)| (row.model_key == model).then_some(id))
            .expect("retail furnishing catalog entry");
        let scene = crate::scene::Scene::build_table_only(
            &mut assets,
            Some(catalog_id),
            0,
            &crate::scene::TableCustomOptions::default(),
        )
        .expect("load placed root SGB and build its draw instances");
        assert!(!scene.draw_items.is_empty());
        assert!(
            scene
                .draw_items
                .iter()
                .all(|item| item.receives_room_brightness == expected)
        );
    }
    assert_eq!(
        crate::renderer::encode_instance_sky_vis(None, true, true),
        1.
    );
    assert_eq!(
        crate::renderer::encode_instance_sky_vis(None, true, false),
        -1.
    );
}
