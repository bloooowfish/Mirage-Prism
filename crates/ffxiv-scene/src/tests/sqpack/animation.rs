use glam::{Mat4, Quat, Vec3};

use crate::assets::GameAssets;
use crate::assets::anim::pap::{BlendHint, PapFile, PapModelType};
use crate::assets::anim::plt::{PAPLOADTABLE_PATH, PapLoadTable};
use crate::assets::anim::sklb::{SkeletonAsset, compute_model_matrices};
use crate::assets::chara::excel::resolve_enpc_appearance;
use crate::assets::mdl::RawMdl;
use crate::assets::skeleton::MAX_SKIN_JOINTS;
use crate::scene::character::pose::{
    PoseScratch, base_sklb_path_for_char_id, evaluate_clip_pose, resolve_anim_candidates,
};
use crate::scene::character::rig::CharacterRig;
use crate::scene::character::spec::{CharacterAppearanceSpec, HumanAppearanceSpec};
use crate::tests::core_fixtures::game_dir;

struct LiveRigCase {
    label: &'static str,
    model_type: PapModelType,
    model_id: u16,
    base_variant: u16,
    sklb_path: &'static str,
    expected_pap_path: &'static str,
    expect_mapper: bool,
}

const ELEVEN_LIVE_RIGS: &[LiveRigCase] = &[
    LiveRigCase {
        label: "c0101 Hyur Midlander M",
        model_type: PapModelType::Human,
        model_id: 101,
        base_variant: 1,
        sklb_path: "chara/human/c0101/skeleton/base/b0001/skl_c0101b0001.sklb",
        expected_pap_path: "chara/human/c0101/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "c0301 Hyur Highlander M -> c0101",
        model_type: PapModelType::Human,
        model_id: 301,
        base_variant: 1,
        sklb_path: "chara/human/c0301/skeleton/base/b0001/skl_c0301b0001.sklb",
        expected_pap_path: "chara/human/c0101/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: true,
    },
    LiveRigCase {
        label: "c1201 Lalafell F -> c1101",
        model_type: PapModelType::Human,
        model_id: 1201,
        base_variant: 1,
        sklb_path: "chara/human/c1201/skeleton/base/b0001/skl_c1201b0001.sklb",
        expected_pap_path: "chara/human/c1101/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: true,
    },
    LiveRigCase {
        label: "c1801 Viera F",
        model_type: PapModelType::Human,
        model_id: 1801,
        base_variant: 1,
        sklb_path: "chara/human/c1801/skeleton/base/b0001/skl_c1801b0001.sklb",
        expected_pap_path: "chara/human/c1801/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "d1028 Kojin",
        model_type: PapModelType::Demihuman,
        model_id: 1028,
        base_variant: 1,
        sklb_path: "chara/demihuman/d1028/skeleton/base/b0001/skl_d1028b0001.sklb",
        expected_pap_path: "chara/demihuman/d1028/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "d1029 Ananta",
        model_type: PapModelType::Demihuman,
        model_id: 1029,
        base_variant: 1,
        sklb_path: "chara/demihuman/d1029/skeleton/base/b0001/skl_d1029b0001.sklb",
        expected_pap_path: "chara/demihuman/d1029/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "d1052 Loporrit",
        model_type: PapModelType::Demihuman,
        model_id: 1052,
        base_variant: 1,
        sklb_path: "chara/demihuman/d1052/skeleton/base/b0001/skl_d1052b0001.sklb",
        expected_pap_path: "chara/demihuman/d1052/animation/a0001/bt_common/resident/idle.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "m0278 Allagan Node",
        model_type: PapModelType::Monster,
        model_id: 278,
        base_variant: 2,
        sklb_path: "chara/monster/m0278/skeleton/base/b0001/skl_m0278b0001.sklb",
        expected_pap_path: "chara/monster/m0278/animation/a0001/bt_common/resident/monster.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "m0405 Namazu",
        model_type: PapModelType::Monster,
        model_id: 405,
        base_variant: 1,
        sklb_path: "chara/monster/m0405/skeleton/base/b0001/skl_m0405b0001.sklb",
        expected_pap_path: "chara/monster/m0405/animation/a0001/bt_common/resident/monster.pap",
        expect_mapper: false,
    },
    LiveRigCase {
        label: "m0494 Festive Namazu -> m0405",
        model_type: PapModelType::Monster,
        model_id: 494,
        base_variant: 2,
        sklb_path: "chara/monster/m0494/skeleton/base/b0001/skl_m0494b0001.sklb",
        expected_pap_path: "chara/monster/m0405/animation/a0001/bt_common/resident/monster.pap",
        expect_mapper: true,
    },
    LiveRigCase {
        label: "m0966 Felyne (264 bones)",
        model_type: PapModelType::Monster,
        model_id: 966,
        base_variant: 2,
        sklb_path: "chara/monster/m0966/skeleton/base/b0001/skl_m0966b0001.sklb",
        expected_pap_path: "chara/monster/m0966/animation/a0001/bt_common/resident/monster.pap",
        expect_mapper: false,
    },
];

fn quat_angle_deg(a: Quat, b: Quat) -> f32 {
    let dot = a.dot(b).abs().clamp(0.0, 1.0);
    (2.0 * dot.acos()).to_degrees()
}

fn eval_model_positions(
    rig: &CharacterRig,
    pap_char_id: u32,
    src_skeleton: Option<&SkeletonAsset>,
    clip: &crate::assets::anim::pap::BoundPapClip,
    time_sec: f32,
    scratch: &mut PoseScratch,
) -> (Vec<Vec3>, Vec<Quat>) {
    evaluate_clip_pose(rig, pap_char_id, src_skeleton, clip, time_sec, scratch);
    let parents: Vec<i16> = rig.base.bones.iter().map(|b| b.parent_index).collect();
    let models = compute_model_matrices(&parents, &scratch.local_mats);
    let positions = models.iter().map(|m| m.w_axis.truncate()).collect();
    let rots = scratch.local_trs.iter().map(|t| t.rotation).collect();
    (positions, rots)
}

fn load_retarget_source_skel(
    assets: &mut GameAssets,
    rig: &CharacterRig,
    pap_char_id: u32,
) -> Option<SkeletonAsset> {
    if pap_char_id == rig.base.character_id {
        return None;
    }
    let src_path = base_sklb_path_for_char_id(pap_char_id)?;
    let bytes = assets
        .read_bytes(&src_path)
        .unwrap_or_else(|e| panic!("read retarget source sklb {src_path}: {e}"));
    Some(
        SkeletonAsset::parse_sklb(&bytes)
            .unwrap_or_else(|e| panic!("parse retarget source sklb {src_path}: {e}")),
    )
}

fn resolve_first_existing_pap(assets: &mut GameAssets, candidates: &[String]) -> (String, PapFile) {
    for path in candidates {
        if let Ok(bytes) = assets.read_bytes(path) {
            let pap = PapFile::parse(&bytes).unwrap_or_else(|e| panic!("parse {path}: {e}"));
            return (path.clone(), pap);
        }
    }
    panic!("No candidate PAP existed in SqPack: {candidates:?}");
}

fn bone_pos_by_name(rig: &CharacterRig, positions: &[Vec3], name: &str) -> Vec3 {
    let idx = *rig
        .base
        .bone_name_to_index
        .get(name)
        .unwrap_or_else(|| panic!("bone '{name}' missing from skeleton"));
    positions[idx]
}

fn verify_live_rig_case(
    assets: &mut GameAssets,
    plt: &PapLoadTable,
    case: &LiveRigCase,
    scratch: &mut PoseScratch,
) -> (CharacterRig, Vec<Vec3>) {
    let candidates = plt.resolve_idle_pap_paths(case.model_type, case.model_id, case.base_variant);
    let (resolved_path, pap) = resolve_first_existing_pap(assets, &candidates);
    assert_eq!(
        resolved_path, case.expected_pap_path,
        "{}: PLT resolved unexpected PAP path (candidates={candidates:?})",
        case.label
    );

    let sklb_bytes = assets
        .read_bytes(case.sklb_path)
        .unwrap_or_else(|e| panic!("{}: read {}: {e}", case.label, case.sklb_path));
    let skel = SkeletonAsset::parse_sklb(&sklb_bytes)
        .unwrap_or_else(|e| panic!("{}: parse {}: {e}", case.label, case.sklb_path));
    let rig = CharacterRig::new(skel);

    if case.expect_mapper {
        assert_ne!(
            pap.source_char_id(),
            rig.base.character_id,
            "{}",
            case.label
        );
        assert!(
            rig.base.mapper_for_source(pap.source_char_id()).is_some(),
            "{}: missing embedded hkaSkeletonMapper for source 0x{:08X}",
            case.label,
            pap.source_char_id()
        );
    }

    let src_skel = load_retarget_source_skel(assets, &rig, pap.source_char_id());

    let clip = pap
        .select_resident_idle_clip(None)
        .unwrap_or_else(|| panic!("{}: missing resident idle clip", case.label));
    assert_eq!(clip.name, "cbnm_id0", "{}: expected cbnm_id0", case.label);
    assert_eq!(clip.blend_hint, BlendHint::Normal, "{}", case.label);
    assert!(clip.spline.duration > 0.0, "{}", case.label);

    let (p0, r0) = eval_model_positions(
        &rig,
        pap.source_char_id(),
        src_skel.as_ref(),
        clip,
        0.0,
        scratch,
    );
    let (pm, rm) = eval_model_positions(
        &rig,
        pap.source_char_id(),
        src_skel.as_ref(),
        clip,
        clip.spline.duration * 0.5,
        scratch,
    );
    let (pe, re) = eval_model_positions(
        &rig,
        pap.source_char_id(),
        src_skel.as_ref(),
        clip,
        clip.spline.duration,
        scratch,
    );

    for (positions, rots) in [(&p0, &r0), (&pm, &rm), (&pe, &re)] {
        assert!(
            positions.iter().all(|p| p.is_finite()),
            "{}: non-finite bone position",
            case.label
        );
        for q in rots {
            assert!(
                q.is_finite() && (q.length() - 1.0).abs() < 1e-5,
                "{}",
                case.label
            );
        }
    }
    assert!(
        scratch.skin_map.values().all(|m| m.is_finite()),
        "{}: non-finite skin matrix",
        case.label
    );

    let max_loop_pos = p0
        .iter()
        .zip(pe.iter())
        .map(|(a, b)| a.distance(*b))
        .fold(0.0f32, f32::max);
    let max_loop_rot = r0
        .iter()
        .zip(re.iter())
        .map(|(a, b)| quat_angle_deg(*a, *b))
        .fold(0.0f32, f32::max);
    assert!(
        max_loop_pos < 0.002,
        "{}: loop position seam {max_loop_pos:.5}m >= 2mm",
        case.label
    );
    assert!(
        max_loop_rot < 0.1,
        "{}: loop rotation seam {max_loop_rot:.4}deg >= 0.1deg",
        case.label
    );

    verify_rig_semantic_invariants(
        assets,
        case,
        &rig,
        (pap.source_char_id(), src_skel.as_ref()),
        clip,
        (&p0, &pm),
        scratch,
    );
    (rig, pm)
}

fn verify_rig_semantic_invariants(
    assets: &mut GameAssets,
    case: &LiveRigCase,
    rig: &CharacterRig,
    (pap_char_id, src_skeleton): (u32, Option<&SkeletonAsset>),
    clip: &crate::assets::anim::pap::BoundPapClip,
    (p0, pm): (&[Vec3], &[Vec3]),
    scratch: &mut PoseScratch,
) {
    match (case.model_type, case.model_id) {
        (PapModelType::Human, 101) => {
            let bind_hand_y = rig.base.bones[rig.base.bone_name_to_index["j_te_l"]]
                .model_bind
                .w_axis
                .y;
            let idle_hand_y = bone_pos_by_name(rig, p0, "j_te_l").y;
            assert!(
                bind_hand_y > 1.0 && idle_hand_y < 0.95,
                "c0101 idle hands must drop below bind (bind={bind_hand_y:.4}m, idle={idle_hand_y:.4}m)"
            );
            let bind_len = rig.base.bones[rig.base.bone_name_to_index["j_ude_b_l"]]
                .model_bind
                .w_axis
                .truncate()
                .distance(
                    rig.base.bones[rig.base.bone_name_to_index["j_te_l"]]
                        .model_bind
                        .w_axis
                        .truncate(),
                );
            let anim_len = bone_pos_by_name(rig, pm, "j_ude_b_l")
                .distance(bone_pos_by_name(rig, pm, "j_te_l"));
            assert!(
                (bind_len - anim_len).abs() < 0.001,
                "c0101 forearm stretched: bind={bind_len:.5}m anim={anim_len:.5}m"
            );
        }
        (PapModelType::Monster, 278) => {
            let hara_y = bone_pos_by_name(rig, p0, "n_hara").y;
            assert!(
                hara_y > 1.5,
                "m0278 Allagan Node must hover (n_hara.y={hara_y:.4}m)"
            );
        }
        (PapModelType::Demihuman, 1029) => {
            let hara_y = bone_pos_by_name(rig, p0, "n_hara").y;
            assert!(
                hara_y < 1.8,
                "d1029 Ananta must coil (n_hara.y={hara_y:.4}m)"
            );
        }
        (PapModelType::Monster, 405) => {
            assert!(
                clip.spline.num_blocks >= 2,
                "m0405 idle should span >= 2 blocks"
            );
            let spb = (clip.spline.max_frames_per_block - 1) as f32;
            let seam_t = (spb / (clip.spline.num_frames - 1) as f32) * clip.spline.duration;
            let (ps_lo, _) = eval_model_positions(
                rig,
                pap_char_id,
                src_skeleton,
                clip,
                (seam_t - 1e-4).max(0.0),
                scratch,
            );
            let (ps_hi, _) = eval_model_positions(
                rig,
                pap_char_id,
                src_skeleton,
                clip,
                (seam_t + 1e-4).min(clip.spline.duration),
                scratch,
            );
            let seam_jump = ps_lo
                .iter()
                .zip(ps_hi.iter())
                .map(|(a, b)| a.distance(*b))
                .fold(0.0f32, f32::max);
            assert!(seam_jump < 0.005, "m0405 block seam jump {seam_jump:.5}m");
        }
        (PapModelType::Monster, 966) => {
            assert_eq!(rig.base.bones.len(), 264, "m0966 Felyne has 264 bones");
            let mdl_bytes = assets
                .read_bytes("chara/monster/m0966/obj/body/b0002/model/m0966b0002.mdl")
                .expect("read m0966b0002.mdl");
            let mdl = RawMdl::parse(&mdl_bytes).expect("parse m0966b0002.mdl");
            assert_eq!(mdl.bone_tables[0].len(), 240);
            assert!(mdl.bone_tables[0].len() <= MAX_SKIN_JOINTS);
            assert!(mdl.bone_names.len() >= 235);
            for name in &mdl.bone_names {
                assert!(
                    scratch.skin_map.contains_key(name),
                    "m0966 MDL bone '{name}' missing from 264-bone animated skin map"
                );
            }
            let mut palette = Vec::new();
            rig.pack_view_space_joint_palette(
                Mat4::IDENTITY,
                &scratch.skin_map,
                &mdl.bone_names,
                &mdl.bone_tables[0],
                &mut palette,
            );
            assert_eq!(palette.len(), MAX_SKIN_JOINTS);
            assert!(palette.iter().all(|j| j.data.iter().all(|f| f.is_finite())));
        }
        _ => {}
    }
}

#[test]
fn retail_havok_all_eleven_live_rigs_idle_decode_and_invariants() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");
    let plt_bytes = assets
        .read_bytes(PAPLOADTABLE_PATH)
        .expect("read paploadtable.plt");
    let plt = PapLoadTable::parse(&plt_bytes).expect("parse paploadtable.plt");
    assert_eq!(plt.anim_count(), 4411);
    assert_eq!(plt.model_count(), 357);

    let mut scratch = PoseScratch::new();
    let mut m405_mid_pos: Option<(CharacterRig, Vec<Vec3>)> = None;
    let mut m494_mid_pos: Option<(CharacterRig, Vec<Vec3>)> = None;

    for case in ELEVEN_LIVE_RIGS {
        let (rig, pm) = verify_live_rig_case(&mut assets, &plt, case, &mut scratch);
        if case.model_type == PapModelType::Monster && case.model_id == 405 {
            m405_mid_pos = Some((rig, pm));
        } else if case.model_type == PapModelType::Monster && case.model_id == 494 {
            m494_mid_pos = Some((rig, pm));
        }
    }

    // Verify m0494 Festive Namazu mapper parity against m0405 Namazu on shared named bones
    let (rig405, pos405) = m405_mid_pos.expect("m0405 evaluated");
    let (rig494, pos494) = m494_mid_pos.expect("m0494 evaluated");
    assert!(rig494.base.bones.len() > rig405.base.bones.len());
    for shared in ["n_hara", "j_hand_l", "j_foot_l"] {
        let p405 = bone_pos_by_name(&rig405, &pos405, shared);
        let p494 = bone_pos_by_name(&rig494, &pos494, shared);
        let delta = p405.distance(p494);
        assert!(
            delta < 0.002,
            "m0494 mapper parity mismatch on {shared}: m0405={p405:?}, m0494={p494:?} (delta={delta:.5}m)"
        );
    }
}

#[test]
fn retail_havok_c0101_merged_face_and_hair_extra_sklb_animation() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");

    let base = SkeletonAsset::parse_sklb(
        &assets
            .read_bytes("chara/human/c0101/skeleton/base/b0001/skl_c0101b0001.sklb")
            .expect("read base sklb"),
    )
    .expect("parse base sklb");
    let face = SkeletonAsset::parse_sklb(
        &assets
            .read_bytes("chara/human/c0101/skeleton/face/f0003/skl_c0101f0003.sklb")
            .expect("read f0003 sklb"),
    )
    .expect("parse f0003 sklb");
    let hair = SkeletonAsset::parse_sklb(
        &assets
            .read_bytes("chara/human/c0101/skeleton/hair/h0003/skl_c0101h0003.sklb")
            .expect("read h0003 sklb"),
    )
    .expect("parse h0003 sklb");

    let mut rig = CharacterRig::new(base);
    rig.attach_extra(face);
    rig.attach_extra(hair);
    assert!(!rig.extras[0].anchors.is_empty(), "f0003 anchors resolved");
    assert!(!rig.extras[1].anchors.is_empty(), "h0003 anchors resolved");

    let pap = PapFile::parse(
        &assets
            .read_bytes("chara/human/c0101/animation/a0001/bt_common/resident/idle.pap")
            .expect("read c0101 idle.pap"),
    )
    .expect("parse c0101 idle.pap");
    let clip = pap
        .select_resident_idle_clip(None)
        .expect("select c0101 cbnm_id0");

    let mut scratch = PoseScratch::new();
    evaluate_clip_pose(
        &rig,
        pap.source_char_id(),
        None,
        clip,
        clip.spline.duration * 0.5,
        &mut scratch,
    );

    for mdl_path in [
        "chara/human/c0101/obj/face/f0001/model/c0101f0001_fac.mdl",
        "chara/human/c0101/obj/hair/h0001/model/c0101h0001_hir.mdl",
    ] {
        let mdl =
            RawMdl::parse(&assets.read_bytes(mdl_path).expect("read mdl")).expect("parse mdl");
        for bone_name in &mdl.bone_names {
            let mat = scratch
                .skin_map
                .get(bone_name)
                .unwrap_or_else(|| panic!("{mdl_path}: bone '{bone_name}' missing in merged rig"));
            assert!(
                mat.is_finite(),
                "{mdl_path}: non-finite skin mat for '{bone_name}'"
            );
        }
    }

    // Verify face extra child bone (direct child of root j_kao, not an anchor) inherits j_kao's
    // animated skin transform with zero double-translation drift!
    let kao_skin = scratch.skin_map["j_kao"];
    let face_extra = &rig.extras[0];
    let face_child = face_extra
        .skeleton
        .bones
        .iter()
        .enumerate()
        .find(|(idx, b)| {
            b.parent_index == 0
                && !face_extra
                    .anchors
                    .iter()
                    .any(|&(extra_idx, _)| extra_idx == *idx)
        })
        .expect("direct child of face j_kao")
        .1
        .name
        .as_str();
    let child_skin = scratch.skin_map[face_child];
    let diff = (kao_skin - child_skin)
        .to_cols_array()
        .iter()
        .map(|v| v.abs())
        .fold(0.0f32, f32::max);
    assert!(
        diff < 1e-4,
        "Extra face child bone '{face_child}' drifted from j_kao skin transform by {diff}"
    );
}

struct WaiterPoseCase {
    label: &'static str,
    skeleton_id: u16,
    expected_pap_path: &'static str,
    min_kao_y: f32,
    min_hand_dz: f32,
    hand_y_range: (f32, f32),
}

fn verify_waiter_pose_case(
    assets: &mut GameAssets,
    plt: &PapLoadTable,
    case: &WaiterPoseCase,
    scratch: &mut PoseScratch,
) {
    let appearance = CharacterAppearanceSpec::Human(HumanAppearanceSpec {
        skeleton_id: case.skeleton_id,
        ..HumanAppearanceSpec::default()
    });
    let candidates =
        resolve_anim_candidates(&appearance, Some("event_base/event_base_waiter"), plt);
    let (resolved_path, pap) = resolve_first_existing_pap(assets, &candidates);
    assert_eq!(
        resolved_path, case.expected_pap_path,
        "{}: unexpected waiter PAP path (candidates={candidates:?})",
        case.label
    );

    let sklb_path = base_sklb_path_for_char_id(u32::from(case.skeleton_id)).expect("sklb path");
    let skel = SkeletonAsset::parse_sklb(
        &assets
            .read_bytes(&sklb_path)
            .unwrap_or_else(|e| panic!("{}: read {sklb_path}: {e}", case.label)),
    )
    .unwrap_or_else(|e| panic!("{}: parse {sklb_path}: {e}", case.label));
    let rig = CharacterRig::new(skel);
    let src_skel = load_retarget_source_skel(assets, &rig, pap.source_char_id());

    let clip = pap
        .select_resident_idle_clip(None)
        .unwrap_or_else(|| panic!("{}: missing waiter clip", case.label));
    assert_eq!(clip.name, "cbfm_base_waiter", "{}", case.label);
    assert_eq!(clip.blend_hint, BlendHint::Normal, "{}", case.label);

    let (pos, _) = eval_model_positions(
        &rig,
        pap.source_char_id(),
        src_skel.as_ref(),
        clip,
        0.0,
        scratch,
    );
    let hara = bone_pos_by_name(&rig, &pos, "n_hara");
    let kao = bone_pos_by_name(&rig, &pos, "j_kao");
    let finger_l = bone_pos_by_name(&rig, &pos, "j_naka_a_l");
    let finger_r = bone_pos_by_name(&rig, &pos, "j_naka_a_r");
    let hand_l = bone_pos_by_name(&rig, &pos, "j_te_l");
    let hand_r = bone_pos_by_name(&rig, &pos, "j_te_r");
    let foot_l = bone_pos_by_name(&rig, &pos, "j_asi_d_l");
    let bind_foot_y = rig.base.bones[rig.base.bone_name_to_index["j_asi_d_l"]]
        .model_bind
        .w_axis
        .y;

    let finger_dist = finger_l.distance(finger_r);
    let mid_hand = (hand_l + hand_r) * 0.5;
    let hand_dz = mid_hand.z - hara.z;
    assert!(
        kao.y >= case.min_kao_y,
        "{}: height crushed (j_kao.y={:.4}m < {:.4}m)",
        case.label,
        kao.y,
        case.min_kao_y
    );
    assert!(
        finger_dist < 0.08,
        "{}: hands not clasped in waiter pose (finger_dist={finger_dist:.4}m)",
        case.label
    );
    assert!(
        hand_dz >= case.min_hand_dz,
        "{}: clasped hands not in front of torso (dz={hand_dz:.4}m < {:.4}m)",
        case.label,
        case.min_hand_dz
    );
    assert!(
        mid_hand.y >= case.hand_y_range.0 && mid_hand.y <= case.hand_y_range.1,
        "{}: clasped hands outside waist band (y={:.4}m, expected {:?})",
        case.label,
        mid_hand.y,
        case.hand_y_range
    );
    assert!(
        (foot_l.y - bind_foot_y).abs() < 0.03,
        "{}: foot drifted from ground (anim={:.4}m, bind={:.4}m)",
        case.label,
        foot_l.y,
        bind_foot_y
    );
}

#[test]
fn retail_havok_employment_npc_waiter_pose_and_cross_race_retargeting() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");

    // Verify ENpcBase.col[0] (+0xBC) resolves AT[1072] ("event_base/event_base_waiter")
    for enpc_id in [1_024_567u32, 1_025_034u32] {
        let resolved = resolve_enpc_appearance(&mut assets, enpc_id)
            .unwrap_or_else(|e| panic!("resolve ENpcBase {enpc_id}: {e:#}"));
        assert_eq!(resolved.default_action_timeline, 1072, "ENpcBase {enpc_id}");
        assert_eq!(
            resolved.default_idle_timeline_key.as_deref(),
            Some("event_base/event_base_waiter"),
            "ENpcBase {enpc_id}"
        );
    }

    let plt_bytes = assets
        .read_bytes(PAPLOADTABLE_PATH)
        .expect("read paploadtable.plt");
    let plt = PapLoadTable::parse(&plt_bytes).expect("parse paploadtable.plt");
    let mut scratch = PoseScratch::new();

    let cases = [
        WaiterPoseCase {
            label: "c0801 Miqo'te F direct AT[1072]",
            skeleton_id: 801,
            expected_pap_path: "chara/human/c0801/animation/a0001/bt_common/event_base/event_base_waiter.pap",
            min_kao_y: 1.35,
            min_hand_dz: 0.12,
            hand_y_range: (0.95, 1.15),
        },
        WaiterPoseCase {
            label: "c1001 Roegadyn F retargeted <- c0801",
            skeleton_id: 1001,
            expected_pap_path: "chara/human/c0801/animation/a0001/bt_common/event_base/event_base_waiter.pap",
            min_kao_y: 1.70,
            min_hand_dz: 0.14,
            hand_y_range: (1.15, 1.45),
        },
        WaiterPoseCase {
            label: "c0501 Elezen M retargeted <- c0101",
            skeleton_id: 501,
            expected_pap_path: "chara/human/c0101/animation/a0001/bt_common/event_base/event_base_waiter.pap",
            min_kao_y: 1.80,
            min_hand_dz: 0.14,
            hand_y_range: (1.15, 1.45),
        },
    ];
    for case in &cases {
        verify_waiter_pose_case(&mut assets, &plt, case, &mut scratch);
    }
}
