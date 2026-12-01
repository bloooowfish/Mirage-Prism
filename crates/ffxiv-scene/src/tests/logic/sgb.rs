#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "remediation: separate transform-controller scenarios during the SGB test migration"
)]
fn r18_sg_transform_controller_curves_and_modes() {
    use crate::scene::sgb_timeline::{SgTransformTimer, eval_sg_curve, sg_frames_to_sec};

    // Retail 30 fps frame-to-second conversion
    assert!((sg_frames_to_sec(90) - 3.0).abs() < 1e-6);
    assert!((sg_frames_to_sec(60) - 2.0).abs() < 1e-6);
    assert!((sg_frames_to_sec(1) - 0.033).abs() < 1e-6);

    // Retail easing curves 0..=3 (p = 3), forward and reverse halves
    for mode in 0..=3u8 {
        assert!((eval_sg_curve(mode, 0.0, false) - 0.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 1.0, false) - 1.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 0.0, true) - 0.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 1.0, true) - 1.0).abs() < 1e-6);
    }
    assert!((eval_sg_curve(0, 0.25, false) - 0.25).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.25, false) - 0.0625).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.50, false) - 0.50).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.75, false) - 0.9375).abs() < 1e-6);
    assert!((eval_sg_curve(2, 0.50, false) - 0.125).abs() < 1e-6);
    assert!((eval_sg_curve(2, 0.50, true) - 0.875).abs() < 1e-6);
    assert!((eval_sg_curve(3, 0.50, false) - 0.875).abs() < 1e-6);
    assert!((eval_sg_curve(3, 0.50, true) - 0.125).abs() < 1e-6);

    // Ping-pong reverse midpoint with curve_mode 2 & 3 (retail EaseFn1 0x140794fb0)
    let ping_c2 = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 2,
        repeat_mode: 1,
    };
    assert!((ping_c2.eval_delta(0.5, true, 0)[1] - 0.125).abs() < 1e-5);
    assert!((ping_c2.eval_delta(1.5, true, 0)[1] - 0.875).abs() < 1e-5);
    let ping_c3 = SgTransformTimer {
        curve_mode: 3,
        ..ping_c2
    };
    assert!((ping_c3.eval_delta(0.5, true, 0)[1] - 0.875).abs() < 1e-5);
    assert!((ping_c3.eval_delta(1.5, true, 0)[1] - 0.125).abs() < 1e-5);

    // Repeat mode 0: Wrap (loop=true) & clamp (loop=false)
    let wrap = SgTransformTimer {
        target: [0.0, 2.0, 0.0],
        random_range: 0.0,
        period1_sec: 2.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 0,
    };
    assert!((wrap.eval_delta(1.0, true, 0)[1] - 1.0).abs() < 1e-5);
    assert!((wrap.eval_delta(2.5, true, 0)[1] - 0.5).abs() < 1e-5);
    assert!((wrap.eval_delta(3.0, false, 0)[1] - 2.0).abs() < 1e-5);

    // Repeat mode 1: Ping-Pong (0 -> V -> 0, full cycle = 2 * Period1)
    let ping = SgTransformTimer {
        target: [0.0, 0.1, 0.0],
        random_range: 0.0,
        period1_sec: 3.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 1,
    };
    assert!((ping.eval_delta(0.0, true, 0)[1] - 0.0).abs() < 1e-5);
    assert!((ping.eval_delta(1.5, true, 0)[1] - 0.05).abs() < 1e-5);
    assert!((ping.eval_delta(3.0, true, 0)[1] - 0.10).abs() < 1e-5);
    assert!((ping.eval_delta(4.5, true, 0)[1] - 0.05).abs() < 1e-5);
    assert!((ping.eval_delta(6.0, true, 0)[1] - 0.0).abs() < 1e-5);

    // Repeat mode 2: Symmetric Pendulum (0 -> +V -> 0 -> -V -> 0, full cycle = 4 * Period1)
    let pend = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 2,
    };
    assert!((pend.eval_delta(0.5, true, 0)[1] - 0.5).abs() < 1e-5);
    assert!((pend.eval_delta(1.0, true, 0)[1] - 1.0).abs() < 1e-5);
    assert!((pend.eval_delta(2.0, true, 0)[1] - 0.0).abs() < 1e-5);
    assert!((pend.eval_delta(3.0, true, 0)[1] + 1.0).abs() < 1e-5);
    assert!((pend.eval_delta(4.0, true, 0)[1] - 0.0).abs() < 1e-5);

    // Scale pendulum mirrors around 1.0 (1.0 -> 1.2 -> 1.0 -> 0.8 -> 1.0)
    let pend_scale = SgTransformTimer {
        target: [1.0, 1.2, 1.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 2,
    };
    assert!((pend_scale.eval_scale_mul(1.0, true, 0)[1] - 1.2).abs() < 1e-5);
    assert!((pend_scale.eval_scale_mul(3.0, true, 0)[1] - 0.8).abs() < 1e-5);

    // Deterministic random_range modulation across cycles & seeds
    let rand_timer = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.5,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 1,
    };
    let c0 = rand_timer.eval_delta(1.0, true, 42)[1];
    let c1 = rand_timer.eval_delta(3.0, true, 42)[1];
    let c0_repeat = rand_timer.eval_delta(1.0, true, 42)[1];
    assert!(
        (c0 - c0_repeat).abs() < 1e-6,
        "random_range must be deterministic"
    );
    assert!((0.5..=1.0).contains(&c0) && (0.5..=1.0).contains(&c1));
    assert!(
        (c0 - c1).abs() > 1e-4,
        "distinct cycles should vary deterministically"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "remediation: separate synthetic controller scenarios during the SGB test migration"
)]
fn r18_sg_rotation_clock_color_and_movepath_synthetic() {
    use crate::scene::sgb_timeline::{
        BoolTrack, MovePathTrack, SgClockHand, SgColorController, SgColorTimer,
        SgRotationController, TmfcKeyframe, TmfcTrack,
    };
    use crate::scene::{AnimChainStep, AnimEvalContext, eval_anim_chain};
    use glam::{Mat4, Vec3};

    // SGRotationActionController (axis Y, 60 frames = 2s full revolution)
    let rot_y = SgRotationController {
        axis: 1,
        period_frames: 60.0,
        ramp_frames: 0.0,
    };
    let v_half = rot_y.eval_quat(1.0) * Vec3::Z;
    assert!(
        (v_half - Vec3::NEG_Z).length() < 1e-4,
        "1.0s = 180 deg Y spin, got {v_half:?}"
    );
    let rot_neg = SgRotationController {
        axis: 2,
        period_frames: -120.0,
        ramp_frames: 0.0,
    };
    let v_q = rot_neg.eval_quat(1.0) * Vec3::X;
    assert!(
        (v_q - Vec3::NEG_Y).length() < 1e-4,
        "negative period reverses Z spin, got {v_q:?}"
    );

    // SGClockActionController (clockwise -TAU around Z)
    let h3 = SgClockHand::Hour.eval_quat(3.0) * Vec3::Y;
    assert!(
        (h3 - Vec3::X).length() < 1e-4,
        "3:00 hour hand -> +X, got {h3:?}"
    );
    let h6 = SgClockHand::Hour.eval_quat(6.0) * Vec3::Y;
    assert!(
        (h6 - Vec3::NEG_Y).length() < 1e-4,
        "6:00 hour hand -> -Y, got {h6:?}"
    );
    let m15 = SgClockHand::Minute.eval_quat(12.25) * Vec3::Y;
    assert!(
        (m15 - Vec3::X).length() < 1e-4,
        "12:15 minute hand -> +X, got {m15:?}"
    );

    // SGColorActionController (color_mode ping-pong & scalar_mode)
    let color_ctrl = SgColorController {
        timer1: Some(SgColorTimer {
            color_mode: true,
            scalar_mode: false,
            start_linear: [0.0, 0.0, 1.0],
            end_linear: [1.0, 0.0, 0.0],
            start_scalar: 0.0,
            end_scalar: 1.0,
            period_sec: 2.0,
            curve_mode: 0,
            ping_pong: true,
        }),
        timer2: None,
    };
    let col0 = color_ctrl.eval_rgba_override(0.0).unwrap();
    let col1 = color_ctrl.eval_rgba_override(1.0).unwrap();
    let col2 = color_ctrl.eval_rgba_override(2.0).unwrap();
    assert!((col0[2] - 1.0).abs() < 1e-5 && col0[0].abs() < 1e-5);
    assert!((col1[0] - 0.5).abs() < 1e-5 && (col1[2] - 0.5).abs() < 1e-5);
    assert!((col2[0] - 1.0).abs() < 1e-5 && col2[2].abs() < 1e-5);

    // MovePathTrack Catmull-Rom loop + YAxisOnly rotation
    let mp = MovePathTrack {
        points: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 2.0),
        ],
        duration_sec: 4.0,
        loop_anim: true,
        reverse: false,
        rotation_mode: 2,
        vertical_swing_range: [0.0, 0.0],
        horizontal_swing_range: [0.0, 0.0],
        swing_move_speed_range: [0.0, 0.0],
        swing_rotation: [0.0, 0.0],
        swing_rotation_speed_range: [0.0, 0.0],
    };
    let (p0, _) = mp.eval(0.0, [0.0; 3], [0.0; 3]);
    let (p1, q1) = mp.eval(1.0, [0.0; 3], [0.0; 3]);
    let (p2, _) = mp.eval(2.0, [0.0; 3], [0.0; 3]);
    assert!((p0 - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-3);
    assert!((p1 - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-3);
    assert!((p2 - Vec3::new(2.0, 0.0, 2.0)).length() < 1e-3);
    assert!(
        (q1 * Vec3::Z).y.abs() < 1e-5,
        "YAxisOnly must stay horizontal"
    );

    // TMFC Hermite vs Linear vs Step, channel_mask, negative/wrap keys, start_sec fallback
    let mut tmfc = TmfcTrack {
        start_sec: 1.0,
        duration_sec: 2.0,
        loop_anim: true,
        channel_mask: 0x02, // rot only!
        ..Default::default()
    };
    tmfc.pos[0] = vec![
        TmfcKeyframe {
            interp: 1,
            time_sec: 0.0,
            value: 99.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
        TmfcKeyframe {
            interp: 1,
            time_sec: 2.0,
            value: 199.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
    ];
    tmfc.rot_deg[1] = vec![
        TmfcKeyframe {
            interp: 0,
            time_sec: 0.0,
            value: 0.0,
            in_tangent: 0.0,
            out_tangent: 180.0,
        },
        TmfcKeyframe {
            interp: 2,
            time_sec: 1.0,
            value: 90.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
        TmfcKeyframe {
            interp: 1,
            time_sec: 2.0,
            value: 180.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
    ];
    // Before start_sec: fallback unchanged
    let (fp, fr, _) = tmfc.eval(0.5, [1.0, 2.0, 3.0], [0.0, 0.25, 0.0], [1.0; 3]);
    assert_eq!(fp, [1.0, 2.0, 3.0]);
    assert!((fr[1] - 0.25).abs() < 1e-6);
    // At t=1.5 (local t=0.5): Hermite overshoot above linear 45 deg, pos masked off!
    let (ep, er, _) = tmfc.eval(1.5, [1.0, 2.0, 3.0], [0.0; 3], [1.0; 3]);
    assert_eq!(
        ep,
        [1.0, 2.0, 3.0],
        "channel_mask=0x02 must ignore TMFC pos"
    );
    assert!(
        er[1].to_degrees() > 55.0,
        "Hermite out_tangent=180 should arch above linear 45 deg, got {}",
        er[1].to_degrees()
    );
    // At t=2.5 (local t=1.5): Step hold keeps 90 deg until t=2.0
    let (_, er_step, _) = tmfc.eval(2.5, [0.0; 3], [0.0; 3], [1.0; 3]);
    assert!((er_step[1].to_degrees() - 90.0).abs() < 1e-4);

    // Parent-child visibility AND + base_visible=false with C019 turning true
    let parent_step = AnimChainStep {
        base_pos: [0.0; 3],
        base_rot: [0.0; 3],
        base_scale: [1.0; 3],
        base_visible: true,
        tmfc_tracks: Vec::new(),
        transform_ctrl: None,
        rotation_ctrl: None,
        clock_hand: None,
        color_ctrl: None,
        door_open: None,
        move_path: None,
        emissive: None,
        light_active: None,
        visibility: Some(BoolTrack {
            duration_sec: 4.0,
            loop_anim: false,
            keys: vec![(0.0, true), (2.0, false)],
        }),
        vfx_active: None,
    };
    let child_step = AnimChainStep {
        base_pos: [0.0; 3],
        base_rot: [0.0; 3],
        base_scale: [1.0; 3],
        base_visible: false,
        tmfc_tracks: Vec::new(),
        transform_ctrl: None,
        rotation_ctrl: None,
        clock_hand: None,
        color_ctrl: None,
        door_open: None,
        move_path: None,
        emissive: None,
        light_active: None,
        visibility: Some(BoolTrack {
            duration_sec: 4.0,
            loop_anim: false,
            keys: vec![(1.0, true)],
        }),
        vfx_active: None,
    };
    let chain = [parent_step, child_step];
    let ev0 = eval_anim_chain(
        Mat4::IDENTITY,
        &chain,
        AnimEvalContext {
            time_sec: 0.0,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let ev1 = eval_anim_chain(
        Mat4::IDENTITY,
        &chain,
        AnimEvalContext {
            time_sec: 1.5,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    let ev2 = eval_anim_chain(
        Mat4::IDENTITY,
        &chain,
        AnimEvalContext {
            time_sec: 2.5,
            ..Default::default()
        },
        true,
        true,
        true,
    );
    assert!(
        !ev0.visible,
        "child starts base_visible=false before key at 1.0s"
    );
    assert!(ev1.visible, "both parent and child are visible at 1.5s");
    assert!(
        !ev2.visible,
        "parent hidden at 2.5s must hide child even though child is true"
    );
}
