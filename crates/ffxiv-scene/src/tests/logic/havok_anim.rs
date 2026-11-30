use std::collections::HashMap;
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};

use glam::{Mat4, Quat, Vec3};

use crate::assets::anim::pap::{BlendHint, BoundPapClip, PapFile, PapModelType};
use crate::assets::anim::plt::PapLoadTable;
use crate::assets::anim::sklb::{
    BoneTrs, SimpleBoneMapping, SkeletonAsset, SkeletonBone, SkeletonMapper, SklbVersion,
};
use crate::assets::anim::spline::{RotationQuantization, SplineCompressedClip, align_up};
use crate::scene::character::pose::{
    PoseScratch, evaluate_clip_pose, resolve_anim_candidates, resolve_default_idle_candidates,
    wrap_loop_time,
};
use crate::scene::character::rig::CharacterRig;
use crate::scene::character::spec::{
    CharacterAppearanceSpec, DemihumanAppearanceSpec, HumanAppearanceSpec, HumanEquipmentSet,
    MonsterAppearanceSpec,
};
use crate::scene::character::spline_eval::{
    bspline_basis, find_span, sample_spline_clip, unpack_quat,
};

fn encode_threecomp40(q: Quat) -> [u8; 5] {
    let q = q.normalize();
    let arr = [q.x, q.y, q.z, q.w];
    let mut missing = 0usize;
    let mut max_abs = arr[0].abs();
    for (i, &v) in arr.iter().enumerate().skip(1) {
        if v.abs() > max_abs {
            max_abs = v.abs();
            missing = i;
        }
    }
    let neg_missing = arr[missing] < 0.0;
    let mut kept = [0.0f32; 3];
    let mut k = 0;
    for (i, &v) in arr.iter().enumerate() {
        if i != missing {
            kept[k] = v;
            k += 1;
        }
    }
    let inv_scale = 2047.0 / FRAC_1_SQRT_2;
    let c0 = (kept[0] * inv_scale + 2047.0).round().clamp(0.0, 4094.0) as u16;
    let c1 = (kept[1] * inv_scale + 2047.0).round().clamp(0.0, 4094.0) as u16;
    let c2 = (kept[2] * inv_scale + 2047.0).round().clamp(0.0, 4094.0) as u16;
    [
        (c0 & 0xFF) as u8,
        (((c0 >> 8) & 0x0F) | ((c1 & 0x0F) << 4)) as u8,
        ((c1 >> 4) & 0xFF) as u8,
        (c2 & 0xFF) as u8,
        (((c2 >> 8) & 0x0F) | ((missing as u16) << 4) | (u16::from(neg_missing) << 6)) as u8,
    ]
}

fn encode_threecomp48(q: Quat) -> [u8; 6] {
    let q = q.normalize();
    let arr = [q.x, q.y, q.z, q.w];
    let mut missing = 0usize;
    let mut max_abs = arr[0].abs();
    for (i, &v) in arr.iter().enumerate().skip(1) {
        if v.abs() > max_abs {
            max_abs = v.abs();
            missing = i;
        }
    }
    let neg_missing = arr[missing] < 0.0;
    let mut kept = [0.0f32; 3];
    let mut k = 0;
    for (i, &v) in arr.iter().enumerate() {
        if i != missing {
            kept[k] = v;
            k += 1;
        }
    }
    let inv_scale = 16383.0 / FRAC_1_SQRT_2;
    let c0 = (kept[0] * inv_scale + 16383.0).round().clamp(0.0, 32766.0) as u16;
    let c1 = (kept[1] * inv_scale + 16383.0).round().clamp(0.0, 32766.0) as u16;
    let c2 = (kept[2] * inv_scale + 16383.0).round().clamp(0.0, 32766.0) as u16;
    let w0 = c0 | (((missing as u16) & 1) << 15);
    let w1 = c1 | ((((missing as u16) >> 1) & 1) << 15);
    let w2 = c2 | (u16::from(neg_missing) << 15);
    let mut out = [0u8; 6];
    out[0..2].copy_from_slice(&w0.to_le_bytes());
    out[2..4].copy_from_slice(&w1.to_le_bytes());
    out[4..6].copy_from_slice(&w2.to_le_bytes());
    out
}

fn quat_angle_rad(a: Quat, b: Quat) -> f32 {
    let dot = a.dot(b).abs().clamp(0.0, 1.0);
    2.0 * dot.acos()
}

fn push_align(buf: &mut Vec<u8>, align: usize) {
    let target = align_up(buf.len(), align);
    buf.resize(target, 0);
}

fn build_single_track_spline_clip(
    degree: u8,
    knots: &[u8],
    ctrl_x: &[f32],
    static_y: f32,
    static_rot: Quat,
    num_frames: usize,
    duration: f32,
) -> SplineCompressedClip {
    let n = (ctrl_x.len() - 1) as u16;
    assert_eq!(knots.len(), ctrl_x.len() + usize::from(degree) + 1);

    let mut data = Vec::new();
    // 4-byte track mask: tq=BITS16(1), rq=THREECOMP48(2), sq=BITS8(0)
    // t_mask: X dynamic (0x10), Y static (0x02), Z default 0.0
    // r_mask: static rotation (0x01)
    // s_mask: all default 1.0 (0x00)
    let qb = 1u8 | (2u8 << 2);
    data.extend_from_slice(&[qb, 0x12, 0x01, 0x00]);
    let mask_size = data.len();

    // Translation channel: dynamic header + knots
    data.extend_from_slice(&n.to_le_bytes());
    data.push(degree);
    data.extend_from_slice(knots);
    push_align(&mut data, 4);

    let min_x = ctrl_x.iter().copied().fold(f32::INFINITY, f32::min);
    let max_x = ctrl_x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span_x = (max_x - min_x).max(1e-6);
    // Axis order: X dynamic (min, max), Y static (val)
    data.extend_from_slice(&min_x.to_le_bytes());
    data.extend_from_slice(&max_x.to_le_bytes());
    data.extend_from_slice(&static_y.to_le_bytes());
    for &x in ctrl_x {
        let q = (((x - min_x) / span_x) * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as u16;
        data.extend_from_slice(&q.to_le_bytes());
    }
    push_align(&mut data, 4);

    // Rotation channel: static THREECOMP48
    push_align(&mut data, 2);
    data.extend_from_slice(&encode_threecomp48(static_rot));
    push_align(&mut data, 4);

    // Scale channel: mask == 0, nothing emitted, pad block to 16B
    push_align(&mut data, 16);

    let clip = SplineCompressedClip {
        duration,
        num_tracks: 1,
        num_frames,
        num_blocks: 1,
        max_frames_per_block: num_frames.max(2),
        mask_and_quantization_size: mask_size,
        block_duration: duration,
        frame_duration: if num_frames > 1 {
            duration / (num_frames - 1) as f32
        } else {
            0.0
        },
        block_offsets: vec![0],
        data,
    };
    clip.validate().expect("synthetic spline clip valid");
    clip
}

fn make_test_rig(character_id: u32, mappers: Vec<SkeletonMapper>) -> CharacterRig {
    let positions = [
        ("n_root", -1i16, Vec3::ZERO),
        ("n_hara", 0, Vec3::new(0.0, 1.0, 0.0)),
        ("j_extra_eye", 1, Vec3::new(0.0, 0.4, 0.1)),
        ("j_arm_l", 1, Vec3::new(0.3, 0.2, 0.0)),
    ];
    let mut bones = Vec::with_capacity(positions.len());
    let mut model_binds = Vec::with_capacity(positions.len());
    let mut map = HashMap::new();
    for (i, &(name, parent, t)) in positions.iter().enumerate() {
        let trs = BoneTrs {
            translation: t,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let local = trs.to_mat4();
        let model = if parent >= 0 {
            model_binds[parent as usize] * local
        } else {
            local
        };
        model_binds.push(model);
        map.insert(name.to_owned(), i);
        bones.push(SkeletonBone {
            name: name.to_owned(),
            parent_index: parent,
            local_bind_trs: trs,
            local_bind: local,
            model_bind: model,
            inv_bind: model.inverse(),
        });
    }
    CharacterRig::new(SkeletonAsset {
        version: SklbVersion::V2_0031,
        character_id,
        connect_bone_index: None,
        connect_bone_ids: [u16::MAX; 4],
        skeleton_mapper_ids: [u32::MAX; 4],
        bones,
        bone_name_to_index: map,
        mappers,
    })
}

#[test]
fn quick_no_assets_havok_quat_dequant_polar32_threecomp40_and_threecomp48() {
    // 1. POLAR32: low = 12345 => a = isqrt(12345) = 111, b = 12345 - 12321 = 24 > 0.
    // A buggy floating-point sqrt without floor() makes b == 0 and collapses q.y to 0!
    let high_bits = 512u32;
    let low_bits = 12_345u32;
    let sign_bits = 0b0101u32; // negate x and z
    let packed = low_bits | (high_bits << 18) | (sign_bits << 28);
    let q_polar =
        unpack_quat(RotationQuantization::Polar32, &packed.to_le_bytes()).expect("POLAR32");
    assert!(
        (q_polar.length() - 1.0).abs() < 1e-6,
        "POLAR32 not unit length: {}",
        q_polar.length()
    );
    let theta = (111.0f32 / 511.0) * FRAC_PI_2;
    let phi = (24.0f32 / 222.0) * FRAC_PI_2;
    let high = 512.0f32 / 1023.0;
    let exp_w = 1.0 - high * high;
    let exp_sw = (1.0 - exp_w * exp_w).sqrt();
    let exp_y = theta.sin() * phi.sin() * exp_sw;
    assert!(
        exp_y > 0.03 && (q_polar.y - exp_y).abs() < 1e-6,
        "POLAR32 y mismatch: got {}, expected {exp_y}",
        q_polar.y
    );
    assert!(q_polar.x < 0.0 && q_polar.z < 0.0 && q_polar.w > 0.0);

    // POLAR32 identity (high = 0 => w = 1, sw = 0)
    let q_id = unpack_quat(RotationQuantization::Polar32, &0u32.to_le_bytes()).expect("POLAR32 id");
    assert!(quat_angle_rad(q_id, Quat::IDENTITY) < 1e-6);

    // 2. THREECOMP40 & THREECOMP48 across all 4 missing component indices & both signs.
    // Crucially pass an EXACT 5-byte slice for THREECOMP40 (catches any 8-byte OOB read!).
    let test_quats = [
        Quat::from_xyzw(0.85, 0.30, -0.35, 0.25).normalize(), // missing = 0 (+X)
        Quat::from_xyzw(-0.85, 0.30, 0.35, -0.25).normalize(), // missing = 0 (-X)
        Quat::from_xyzw(0.20, 0.90, -0.25, 0.29).normalize(), // missing = 1 (+Y)
        Quat::from_xyzw(0.20, -0.90, 0.25, -0.29).normalize(), // missing = 1 (-Y)
        Quat::from_xyzw(0.15, -0.30, 0.92, 0.20).normalize(), // missing = 2 (+Z)
        Quat::from_xyzw(-0.15, 0.30, -0.92, 0.20).normalize(), // missing = 2 (-Z)
        Quat::from_xyzw(0.25, -0.30, 0.20, 0.90).normalize(), // missing = 3 (+W)
        Quat::from_xyzw(-0.25, 0.30, -0.20, -0.90).normalize(), // missing = 3 (-W)
    ];
    for &expected in &test_quats {
        let exact_5 = encode_threecomp40(expected);
        let q40 = unpack_quat(RotationQuantization::ThreeComp40, &exact_5).expect("THREECOMP40");
        assert!((q40.length() - 1.0).abs() < 1e-5);
        assert!(
            quat_angle_rad(q40, expected) < 2e-3,
            "THREECOMP40 error too large for {expected:?} -> {q40:?}"
        );

        let exact_6 = encode_threecomp48(expected);
        let q48 = unpack_quat(RotationQuantization::ThreeComp48, &exact_6).expect("THREECOMP48");
        assert!((q48.length() - 1.0).abs() < 1e-6);
        assert!(
            quat_angle_rad(q48, expected) < 3e-4,
            "THREECOMP48 error too large for {expected:?} -> {q48:?}"
        );
    }
    assert!(unpack_quat(RotationQuantization::ThreeComp40, &[0u8; 4]).is_none());
}

#[test]
fn quick_no_assets_havok_bspline_degrees_span_gt_p_and_nan_guards() {
    // Non-uniform clamped knots for p = 1, 2, 3 with interior spans (span > p) catching read_knots bugs.
    let rot_y90 = Quat::from_rotation_y(FRAC_PI_2);

    // Degree p = 1 (linear piecewise): knots [0,0, 10, 20, 30, 30], ctrl = [0, 1, 4, 2]
    let clip_p1 = build_single_track_spline_clip(
        1,
        &[0, 0, 10, 20, 30, 30],
        &[0.0, 1.0, 4.0, 2.0],
        1.25,
        rot_y90,
        31,
        1.0,
    );
    let mut tracks = Vec::new();
    // u = 25 (in span 3 > p=1): linear midpoint between ctrl[2]=4.0 and ctrl[3]=2.0 => 3.0!
    sample_spline_clip(&clip_p1, 25.0 / 30.0, &mut tracks);
    assert_eq!(tracks.len(), 1);
    assert!((tracks[0].translation.x - 3.0).abs() < 1e-3);
    assert!((tracks[0].translation.y - 1.25).abs() < 1e-5);
    assert_eq!(tracks[0].translation.z, 0.0);
    assert!(quat_angle_rad(tracks[0].rotation, rot_y90) < 1e-3);
    assert_eq!(tracks[0].scale, Vec3::ONE);

    // Degree p = 2 (quadratic): knots [0,0,0, 10, 20, 30, 30,30], 5 control points
    let knots_p2 = [0u8, 0, 0, 10, 20, 30, 30, 30];
    let span_p2 = find_span(4, 2, 25.0, &knots_p2);
    assert_eq!(span_p2, 4); // span (4) > p (2)
    let basis_p2 = bspline_basis(span_p2, 25.0, 2, &knots_p2);
    assert!((basis_p2[0] + basis_p2[1] + basis_p2[2] - 1.0).abs() < 1e-6);
    let ctrl_p2 = [0.0f32, 1.0, 3.0, 5.0, 2.0];
    let expected_p2 =
        basis_p2[0] * ctrl_p2[2] + basis_p2[1] * ctrl_p2[3] + basis_p2[2] * ctrl_p2[4];
    let clip_p2 = build_single_track_spline_clip(2, &knots_p2, &ctrl_p2, 0.5, rot_y90, 31, 1.0);
    sample_spline_clip(&clip_p2, 25.0 / 30.0, &mut tracks);
    assert!((tracks[0].translation.x - expected_p2).abs() < 1e-3);

    // Degree p = 3 (cubic): knots [0,0,0,0, 10, 20, 30, 40,40,40,40], 7 control points
    let knots_p3 = [0u8, 0, 0, 0, 10, 20, 30, 40, 40, 40, 40];
    let span_p3 = find_span(6, 3, 35.0, &knots_p3);
    assert_eq!(span_p3, 6); // span (6) > p (3)
    let basis_p3 = bspline_basis(span_p3, 35.0, 3, &knots_p3);
    assert!((basis_p3.iter().sum::<f32>() - 1.0).abs() < 1e-6);
    let ctrl_p3 = [0.0f32, 0.5, 2.0, 4.0, 6.0, 3.0, 1.0];
    let expected_p3 = basis_p3[0] * ctrl_p3[3]
        + basis_p3[1] * ctrl_p3[4]
        + basis_p3[2] * ctrl_p3[5]
        + basis_p3[3] * ctrl_p3[6];
    let clip_p3 = build_single_track_spline_clip(3, &knots_p3, &ctrl_p3, -0.5, rot_y90, 41, 2.0);
    sample_spline_clip(&clip_p3, 1.75, &mut tracks);
    assert!((tracks[0].translation.x - expected_p3).abs() < 1e-3);

    // Single-frame / zero-duration / NaN guards must NEVER produce NaN!
    let clip_zero =
        build_single_track_spline_clip(1, &[0, 0, 1, 1], &[2.0, 2.0], 0.0, Quat::IDENTITY, 1, 0.0);
    for t in [0.0, -1.0, 5.0, f32::NAN, f32::INFINITY] {
        sample_spline_clip(&clip_zero, t, &mut tracks);
        assert!(tracks[0].translation.is_finite());
        assert!(tracks[0].rotation.is_finite());
        assert!((tracks[0].rotation.length() - 1.0).abs() < 1e-6);
    }

    // Loop time wrapping
    assert!((wrap_loop_time(3.25, 1.0, 0.5, 2.0) - 1.75).abs() < 1e-6);
    assert!((wrap_loop_time(0.0, 1.0, -0.25, 2.0) - 1.75).abs() < 1e-6);
    assert_eq!(wrap_loop_time(1.0, 1.0, 0.0, 0.0), 0.0);
    assert_eq!(wrap_loop_time(f32::NAN, 1.0, 0.0, 2.0), 0.0);
}

#[test]
fn quick_no_assets_havok_pap_empty_stub_selection_additive_and_mapper() {
    // 1. Graceful 32-byte empty .pap stub (num_animations == 0)
    let mut stub = vec![0u8; 32];
    stub[0..4].copy_from_slice(b"pap ");
    stub[4..8].copy_from_slice(&0x0002_0001u32.to_le_bytes());
    stub[8..10].copy_from_slice(&0i16.to_le_bytes());
    stub[10..12].copy_from_slice(&101u16.to_le_bytes());
    stub[12] = 0; // Human
    stub[14..18].copy_from_slice(&26i32.to_le_bytes());
    stub[18..22].copy_from_slice(&26i32.to_le_bytes());
    stub[22..26].copy_from_slice(&26i32.to_le_bytes());
    let parsed_stub = PapFile::parse(&stub).expect("parse 32B empty PAP stub");
    assert!(parsed_stub.clips.is_empty());
    assert_eq!(parsed_stub.source_char_id(), 101);
    assert!(parsed_stub.select_resident_idle_clip(None).is_none());

    // 2. Canonical clip selection: bindings[0] is Additive flinch, bindings[1] is Normal "cbnm_id0"
    let base_spline = build_single_track_spline_clip(
        1,
        &[0, 0, 10, 10],
        &[0.5, 0.5],
        1.65,
        Quat::from_rotation_y(FRAC_PI_4),
        11,
        1.0,
    );
    let flinch = BoundPapClip {
        name: "cbna_add_dmg_f".to_owned(),
        anim_type: 0,
        havok_index: 0,
        flags: 0,
        blend_hint: BlendHint::Additive,
        transform_track_to_bone_indices: vec![1],
        spline: base_spline.clone(),
    };
    let idle = BoundPapClip {
        name: "cbnm_id0".to_owned(),
        anim_type: 0,
        havok_index: 1,
        flags: 0,
        blend_hint: BlendHint::Normal,
        transform_track_to_bone_indices: vec![1],
        spline: base_spline,
    };
    let synthetic_pap = PapFile {
        version: 0x0002_0001,
        model_id: 405,
        model_type: PapModelType::Monster,
        variant: 1,
        clip_headers: Vec::new(),
        clips: vec![flinch.clone(), idle.clone()],
    };
    let picked = synthetic_pap
        .select_resident_idle_clip(None)
        .expect("select cbnm_id0");
    assert_eq!(picked.name, "cbnm_id0");
    assert_eq!(picked.blend_hint, BlendHint::Normal);
    assert_eq!(
        synthetic_pap
            .select_resident_idle_clip(Some("cbna_add_dmg_f"))
            .expect("explicit name")
            .name,
        "cbna_add_dmg_f"
    );

    // 3. Normal vs Additive pose evaluation + n_hara translation preservation
    let src_char_id = (1u32 << 16) | 405;
    let dst_char_id = (1u32 << 16) | 494;
    let rig_same = make_test_rig(src_char_id, Vec::new());
    let mut scratch = PoseScratch::new();
    evaluate_clip_pose(&rig_same, src_char_id, None, &idle, 0.0, &mut scratch);
    // Normal replaces n_hara (bone 1) bind y=1.0 with animated y=1.65 (preserved!)
    assert!((scratch.local_trs[1].translation.y - 1.65).abs() < 1e-4);
    assert!((scratch.local_trs[1].translation.x - 0.5).abs() < 1e-3);

    evaluate_clip_pose(&rig_same, src_char_id, None, &flinch, 0.0, &mut scratch);
    // Additive composes onto n_hara bind y=1.0 -> 1.0 + 1.65 = 2.65
    assert!((scratch.local_trs[1].translation.y - 2.65).abs() < 1e-4);

    // 4. hkaSkeletonMapper index fallback (m0405 source bone 2 -> m0494 target bone 3, skipping inserted eye at 2)
    let shifted_clip = BoundPapClip {
        name: "cbnm_id0".to_owned(),
        anim_type: 0,
        havok_index: 0,
        flags: 0,
        blend_hint: BlendHint::Normal,
        transform_track_to_bone_indices: vec![2],
        spline: idle.spline,
    };
    let rig_mapped = make_test_rig(
        dst_char_id,
        vec![SkeletonMapper {
            source_char_id: src_char_id,
            simple_mappings: vec![
                SimpleBoneMapping {
                    bone_a: 0,
                    bone_b: 0,
                    a_from_b_rot: Quat::IDENTITY,
                },
                SimpleBoneMapping {
                    bone_a: 1,
                    bone_b: 1,
                    a_from_b_rot: Quat::IDENTITY,
                },
                SimpleBoneMapping {
                    bone_a: 2,
                    bone_b: 3,
                    a_from_b_rot: Quat::IDENTITY,
                },
            ],
        }],
    );
    evaluate_clip_pose(
        &rig_mapped,
        src_char_id,
        None,
        &shifted_clip,
        0.0,
        &mut scratch,
    );
    // Bone 2 (j_extra_eye) stays untouched at bind y=0.4; bone 3 (j_arm_l) receives mapped track y=1.65!
    assert!((scratch.local_trs[2].translation.y - 0.4).abs() < 1e-5);
    assert!((scratch.local_trs[3].translation.y - 1.65).abs() < 1e-4);
    assert!(scratch.skin_map.contains_key("j_arm_l"));
    assert_ne!(scratch.skin_map["j_arm_l"], Mat4::IDENTITY);
}

fn build_static_tracks_spline_clip(tracks: &[(Vec3, Quat)]) -> SplineCompressedClip {
    let mut data = Vec::new();
    // 4-byte track masks: static XYZ translation (0x07), static THREECOMP48 rotation (0x01), default scale (0x00)
    let qb = 1u8 | (2u8 << 2);
    for _ in tracks {
        data.extend_from_slice(&[qb, 0x07, 0x01, 0x00]);
    }
    let mask_size = data.len();
    for &(t, r) in tracks {
        push_align(&mut data, 4);
        data.extend_from_slice(&t.x.to_le_bytes());
        data.extend_from_slice(&t.y.to_le_bytes());
        data.extend_from_slice(&t.z.to_le_bytes());
        push_align(&mut data, 2);
        data.extend_from_slice(&encode_threecomp48(r));
        push_align(&mut data, 4);
    }
    push_align(&mut data, 16);
    let clip = SplineCompressedClip {
        duration: 1.0,
        num_tracks: tracks.len(),
        num_frames: 2,
        num_blocks: 1,
        max_frames_per_block: 2,
        mask_and_quantization_size: mask_size,
        block_duration: 1.0,
        frame_duration: 1.0,
        block_offsets: vec![0],
        data,
    };
    clip.validate().expect("synthetic multi-track clip valid");
    clip
}

fn make_custom_skeleton(
    character_id: u32,
    spec: &[(&str, i16, Vec3)],
    mappers: Vec<SkeletonMapper>,
) -> SkeletonAsset {
    let mut bones = Vec::with_capacity(spec.len());
    let mut model_binds = Vec::with_capacity(spec.len());
    let mut map = HashMap::new();
    for (i, &(name, parent, t)) in spec.iter().enumerate() {
        let trs = BoneTrs {
            translation: t,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let local = trs.to_mat4();
        let model = if parent >= 0 {
            model_binds[parent as usize] * local
        } else {
            local
        };
        model_binds.push(model);
        map.insert(name.to_owned(), i);
        bones.push(SkeletonBone {
            name: name.to_owned(),
            parent_index: parent,
            local_bind_trs: trs,
            local_bind: local,
            model_bind: model,
            inv_bind: model.inverse(),
        });
    }
    SkeletonAsset {
        version: SklbVersion::V2_0031,
        character_id,
        connect_bone_index: None,
        connect_bone_ids: [u16::MAX; 4],
        skeleton_mapper_ids: [u32::MAX; 4],
        bones,
        bone_name_to_index: map,
        mappers,
    }
}

#[test]
fn quick_no_assets_havok_retarget_preserves_limb_lengths_scales_hara_and_applies_a_from_b() {
    let src_char_id = 801u32;
    let dst_char_id = 1001u32;
    let src_skel = make_custom_skeleton(
        src_char_id,
        &[
            ("n_root", -1, Vec3::ZERO),
            ("n_hara", 0, Vec3::new(0.0, 0.80, 0.0)),
            ("j_spine", 1, Vec3::new(0.0, 0.40, 0.0)),
            ("j_arm", 2, Vec3::new(0.20, 0.10, 0.0)),
        ],
        Vec::new(),
    );
    let a_from_b_arm = Quat::from_rotation_z(FRAC_PI_4);
    let dst_skel = make_custom_skeleton(
        dst_char_id,
        &[
            ("n_root", -1, Vec3::ZERO),
            ("n_hara", 0, Vec3::new(0.0, 1.20, 0.0)),
            ("j_extra_tail", 1, Vec3::new(0.0, -0.10, -0.20)),
            ("j_spine", 1, Vec3::new(0.0, 0.60, 0.0)),
            ("j_arm", 3, Vec3::new(0.30, 0.15, 0.0)),
        ],
        vec![SkeletonMapper {
            source_char_id: src_char_id,
            simple_mappings: vec![
                SimpleBoneMapping {
                    bone_a: 0,
                    bone_b: 0,
                    a_from_b_rot: Quat::IDENTITY,
                },
                SimpleBoneMapping {
                    bone_a: 1,
                    bone_b: 1,
                    a_from_b_rot: Quat::IDENTITY,
                },
                SimpleBoneMapping {
                    bone_a: 2,
                    bone_b: 3,
                    a_from_b_rot: Quat::IDENTITY,
                },
                SimpleBoneMapping {
                    bone_a: 3,
                    bone_b: 4,
                    a_from_b_rot: a_from_b_arm,
                },
            ],
        }],
    );
    let dst_rig = CharacterRig::new(dst_skel);

    let hara_rot = Quat::from_rotation_y(FRAC_PI_2);
    let spine_rot = Quat::from_rotation_x(0.2);
    let arm_rot = Quat::from_rotation_z(-0.3);
    // Source n_hara lifts +0.04m (0.80 -> 0.84); j_spine & j_arm keep source bind translations.
    let clip = BoundPapClip {
        name: "cbfm_base_waiter".to_owned(),
        anim_type: 0,
        havok_index: 0,
        flags: 0,
        blend_hint: BlendHint::Normal,
        transform_track_to_bone_indices: vec![1, 2, 3],
        spline: build_static_tracks_spline_clip(&[
            (Vec3::new(0.0, 0.84, 0.0), hara_rot),
            (Vec3::new(0.0, 0.40, 0.0), spine_rot),
            (Vec3::new(0.20, 0.10, 0.0), arm_rot),
        ]),
    };

    let mut scratch = PoseScratch::new();
    evaluate_clip_pose(
        &dst_rig,
        src_char_id,
        Some(&src_skel),
        &clip,
        0.0,
        &mut scratch,
    );

    // 1. n_hara scales by dst_hara_y / src_hara_y = 1.20 / 0.80 = 1.50 => 1.20 + 0.04 * 1.5 = 1.26m!
    assert!((scratch.local_trs[1].translation.y - 1.26).abs() < 1e-4);
    // 2. Unmapped j_extra_tail stays untouched at bind TRS.
    assert!((scratch.local_trs[2].translation - Vec3::new(0.0, -0.10, -0.20)).length() < 1e-5);
    assert!(quat_angle_rad(scratch.local_trs[2].rotation, Quat::IDENTITY) < 1e-5);
    // 3. Rigid limb bones keep target bind lengths (not crushed to source 0.40 / 0.20!).
    assert!((scratch.local_trs[3].translation - Vec3::new(0.0, 0.60, 0.0)).length() < 1e-4);
    assert!((scratch.local_trs[4].translation - Vec3::new(0.30, 0.15, 0.0)).length() < 1e-4);
    // 4. Target model-space rotation on j_arm equals src_ms_rot[j_arm] * a_from_b_arm!
    let expected_src_arm_ms = (hara_rot * spine_rot * arm_rot).normalize();
    let expected_dst_arm_ms = (expected_src_arm_ms * a_from_b_arm).normalize();
    let actual_dst_arm_ms = (scratch.local_trs[0].rotation
        * scratch.local_trs[1].rotation
        * scratch.local_trs[3].rotation
        * scratch.local_trs[4].rotation)
        .normalize();
    assert!(
        quat_angle_rad(actual_dst_arm_ms, expected_dst_arm_ms) < 2e-3,
        "aFromBTransform rotation mismatch: got {actual_dst_arm_ms:?}, expected {expected_dst_arm_ms:?}"
    );
}

#[test]
fn quick_no_assets_havok_plt_synthetic_redirect_and_candidates() {
    // Build minimal synthetic .plt with 19 anim entries (0 = resident/idle, 17 = resident/monster,
    // 18 = event_base/event_base_waiter) and 2 redirected models: c0301 -> c0101 (0 & 18), m0494 -> m0405 (17).
    let anim_cnt = 19u16;
    let model_cnt = 2u16;
    let anim_end = 0x10 + usize::from(anim_cnt) * 12;
    let model_end = anim_end + usize::from(model_cnt) * 0xA8;
    // 3 redirect groups (2 for c0301: groups 0 and 4; 1 for m0494: group 4) * 32B = 96B
    let folder_off = model_end + 96;
    let folder_bytes = b"bt_common\0";
    let name_off = folder_off + folder_bytes.len();
    let name_bytes = b"resident/idle\0resident/monster\0event_base/event_base_waiter\0";
    let total_len = name_off + name_bytes.len();
    let mut raw = vec![0u8; total_len];

    raw[0..2].copy_from_slice(&anim_cnt.to_le_bytes());
    raw[2..4].copy_from_slice(&model_cnt.to_le_bytes());
    raw[8..12].copy_from_slice(&(folder_off as u32).to_le_bytes());
    raw[12..16].copy_from_slice(&(name_off as u32).to_le_bytes());

    // Anim 0: bt_common / resident/idle (name_off 0)
    raw[0x10 + 8..0x10 + 12].copy_from_slice(&0u32.to_le_bytes());
    // Anim 17: bt_common / resident/monster (name_off 14)
    let a17 = 0x10 + 17 * 12;
    raw[a17 + 8..a17 + 12].copy_from_slice(&14u32.to_le_bytes());
    // Anim 18: bt_common / event_base/event_base_waiter (name_off 31)
    let a18 = 0x10 + 18 * 12;
    raw[a18 + 8..a18 + 12].copy_from_slice(&31u32.to_le_bytes());

    // Model 0: Human c0301 a0001, rstart=0, bits 0 & 4 set (group 0 = anims 0..3, group 4 = anims 16..19)
    let m0 = anim_end;
    raw[m0..m0 + 2].copy_from_slice(&301u16.to_le_bytes());
    raw[m0 + 2..m0 + 4].copy_from_slice(&0u16.to_le_bytes());
    raw[m0 + 4..m0 + 6].copy_from_slice(&1u16.to_le_bytes());
    raw[m0 + 6..m0 + 8].copy_from_slice(&0u16.to_le_bytes());
    raw[m0 + 8] = 0b0001_0001;

    // Model 1: Monster m0494 a0001, rstart=2, group 4 = anims 16..19 => byte 0 bit 4 (0x10)
    let m1 = anim_end + 0xA8;
    raw[m1..m1 + 2].copy_from_slice(&494u16.to_le_bytes());
    raw[m1 + 2..m1 + 4].copy_from_slice(&1u16.to_le_bytes());
    raw[m1 + 4..m1 + 6].copy_from_slice(&1u16.to_le_bytes());
    raw[m1 + 6..m1 + 8].copy_from_slice(&2u16.to_le_bytes());
    raw[m1 + 8] = 0b0001_0000;

    // Redirect group 0, slot 0 (anim 0): c0101 a0001
    raw[model_end..model_end + 2].copy_from_slice(&101u16.to_le_bytes());
    raw[model_end + 2..model_end + 4].copy_from_slice(&0u16.to_le_bytes());
    raw[model_end + 4..model_end + 6].copy_from_slice(&1u16.to_le_bytes());
    // Redirect group 1, slot 2 (anim 18 % 4 == 2): c0101 a0001
    let r_waiter = model_end + 32 + 16;
    raw[r_waiter..r_waiter + 2].copy_from_slice(&101u16.to_le_bytes());
    raw[r_waiter + 2..r_waiter + 4].copy_from_slice(&0u16.to_le_bytes());
    raw[r_waiter + 4..r_waiter + 6].copy_from_slice(&1u16.to_le_bytes());
    // Redirect group 2, slot 1 (anim 17 % 4 == 1): m0405 a0001
    let r1 = model_end + 64 + 8;
    raw[r1..r1 + 2].copy_from_slice(&405u16.to_le_bytes());
    raw[r1 + 2..r1 + 4].copy_from_slice(&1u16.to_le_bytes());
    raw[r1 + 4..r1 + 6].copy_from_slice(&1u16.to_le_bytes());

    raw[folder_off..name_off].copy_from_slice(folder_bytes);
    raw[name_off..].copy_from_slice(name_bytes);

    let plt = PapLoadTable::parse(&raw).expect("parse synthetic PLT");
    assert_eq!(plt.anim_count(), 19);
    assert_eq!(plt.model_count(), 2);
    assert_eq!(
        plt.anim_index_for("bt_common", "event_base/event_base_waiter"),
        Some(18)
    );

    let c301_spec = CharacterAppearanceSpec::Human(HumanAppearanceSpec {
        skeleton_id: 301,
        ..HumanAppearanceSpec::default()
    });
    let c301 = resolve_default_idle_candidates(&c301_spec, &plt);
    assert_eq!(
        c301[0],
        "chara/human/c0101/animation/a0001/bt_common/resident/idle.pap"
    );
    assert_eq!(
        c301[1],
        "chara/human/c0301/animation/a0001/bt_common/resident/idle.pap"
    );

    let c301_waiter =
        resolve_anim_candidates(&c301_spec, Some("event_base/event_base_waiter"), &plt);
    assert_eq!(
        c301_waiter[0],
        "chara/human/c0101/animation/a0001/bt_common/event_base/event_base_waiter.pap"
    );
    assert_eq!(
        c301_waiter[1],
        "chara/human/c0301/animation/a0001/bt_common/event_base/event_base_waiter.pap"
    );
    assert_eq!(
        c301_waiter[2],
        "chara/human/c0101/animation/a0001/bt_common/resident/idle.pap"
    );

    // Monster m0494 base=2 must include a0001 PLT redirect -> m0405!
    let m494 = resolve_default_idle_candidates(
        &CharacterAppearanceSpec::Monster(MonsterAppearanceSpec {
            model_id: 494,
            base_id: 2,
            variant_id: 1,
            scale: 1.0,
        }),
        &plt,
    );
    assert!(m494.contains(
        &"chara/monster/m0405/animation/a0001/bt_common/resident/monster.pap".to_owned()
    ));

    let d1052 = resolve_default_idle_candidates(
        &CharacterAppearanceSpec::Demihuman(DemihumanAppearanceSpec {
            model_id: 1052,
            base_id: 1,
            variant_id: 1,
            scale: 0.85,
            equipment: HumanEquipmentSet::default(),
            main_hand: None,
            off_hand: None,
        }),
        &plt,
    );
    assert_eq!(
        d1052,
        vec!["chara/demihuman/d1052/animation/a0001/bt_common/resident/idle.pap"]
    );
}
