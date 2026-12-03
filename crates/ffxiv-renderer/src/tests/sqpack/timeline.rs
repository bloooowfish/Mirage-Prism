use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;
use crate::assets::shpk::ShpkPackage;
use crate::tests::core_fixtures::game_dir;

#[test]
fn quick_no_assets_r10_sgb_timeline_default_state() {
    use crate::scene::sgb_timeline::evaluate_sgb_initial_state;

    // Build minimal synthetic SGB1 + SCN1 with two timelines:
    //   - TL0 (auto_play=true, loop=false): C019 @ t=0 sets inst 10 visible=true, C019 @ t=29 tries visible=false (must ignore!)
    //   - TL1 (sub_id=1, auto_play=false, state_mode=3, on_sub_id=1): C109 light=off (inst 11), C110 emissive_off (inst 12), C059 vfx=true (inst 13)
    fn push_u32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn push_i32(v: &mut Vec<u8>, x: i32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn push_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    let mut sgb = vec![0u8; 0x100];
    sgb[0..4].copy_from_slice(b"SGB1");
    let scn = 12usize;
    sgb[scn..scn + 4].copy_from_slice(b"SCN1");
    // scn + 8 = 20. Put TimelineSection at 0x60 (rel +0x4C from 20) and Action at 0x70 (rel +0x5C from 20).
    let tl_sec = 0x60usize;
    let act = 0x70usize;
    sgb[scn + 0x18..scn + 0x1C]
        .copy_from_slice(&((tl_sec as i32) - (scn as i32 + 8)).to_le_bytes());
    sgb[scn + 0x28..scn + 0x2C].copy_from_slice(&((act as i32) - (scn as i32 + 8)).to_le_bytes());

    // Action header: state_mode=3 (+24), on_sub_id=1 (+1), default_sub_id=2 (+5)
    sgb[act + 1] = 1;
    sgb[act + 5] = 2;
    sgb[act + 24..act + 28].copy_from_slice(&3i32.to_le_bytes());

    // TimelineSection: offset to array at tl_arr, count = 2
    sgb.resize(0x200, 0);
    let tl_arr = 0x90usize;
    sgb[tl_sec..tl_sec + 4].copy_from_slice(&((tl_arr - tl_sec) as i32).to_le_bytes());
    sgb[tl_sec + 4..tl_sec + 8].copy_from_slice(&2i32.to_le_bytes());

    // Helper to append a TMLB block and return its byte offset
    type TmlbEv<'a> = (&'a [u8; 4], u16, u32);
    let append_tmlb = |buf: &mut Vec<u8>, items: &[(u32, &[TmlbEv<'_>])]| -> usize {
        let tmb_p = buf.len();
        buf.extend_from_slice(b"TMLB");
        push_u32(buf, 0);
        let node_cnt = items.iter().map(|(_, evs)| 2 + evs.len()).sum::<usize>() as u32;
        push_u32(buf, node_cnt);

        let mut next_id = 1u16;
        for (i, (_, evs)) in items.iter().enumerate() {
            let tmac_time = i as u16;
            let tr_id = next_id;
            next_id += 1;
            let mut c_ids = Vec::new();
            for _ in *evs {
                c_ids.push(next_id);
                next_id += 1;
            }
            // TMAC: 28B header + 2B list
            let p = buf.len();
            buf.extend_from_slice(b"TMAC");
            push_u32(buf, 32);
            push_u16(buf, 0);
            push_u16(buf, tmac_time);
            push_u32(buf, 0);
            push_u32(buf, 0);
            push_i32(buf, 28 - 8); // loff relative to p+8
            push_i32(buf, 1);
            push_u16(buf, tr_id);
            push_u16(buf, 0);
            assert_eq!(buf.len() - p, 32);

            // TMTR: 24B header + 2B*N (aligned to 4)
            let tr_p = buf.len();
            buf.extend_from_slice(b"TMTR");
            let pad = (c_ids.len() * 2 + 3) & !3;
            push_u32(buf, (24 + pad) as u32);
            push_u16(buf, tr_id);
            push_u16(buf, 0);
            push_i32(buf, 24 - 8);
            push_i32(buf, c_ids.len() as i32);
            push_u32(buf, 0);
            for &cid in &c_ids {
                push_u16(buf, cid);
            }
            if c_ids.len() % 2 == 1 {
                push_u16(buf, 0);
            }
            assert_eq!(buf.len() - tr_p, 24 + pad);

            for (idx, &(tag, ctime, arg2)) in evs.iter().enumerate() {
                buf.extend_from_slice(tag);
                push_u32(buf, 24);
                push_u16(buf, c_ids[idx]);
                push_u16(buf, ctime);
                push_u32(buf, 0);
                push_u32(buf, 0);
                push_u32(buf, arg2);
            }
        }
        tmb_p
    };

    // TL0 @ tl_arr + 0 (auto_play=true)
    let tp0 = tl_arr;
    let inst0 = sgb.len();
    for i in 0..6u32 {
        push_i32(&mut sgb, i as i32);
        push_u32(&mut sgb, 10 + i);
    }
    let tmb0 = append_tmlb(
        &mut sgb,
        &[
            (0, &[(b"C019", 0, 257), (b"C019", 29, 256)]), // inst 10 visible=true; t=29 ignored
            (1, &[(b"C109", 0, 0)]),                       // inst 11 light_active=false
            (2, &[(b"C110", 0, 0)]),                       // inst 12 emissive_off
            (3, &[(b"C058", 0, 0)]),                       // inst 13 vfx_active=true
            (4, &[(b"C059", 0, 1)]),                       // inst 14 vfx_active=false
            (5, &[(b"C140", 0, 10.0f32.to_bits())]),       // inst 15 vfx_active=false
        ],
    );
    sgb[tp0..tp0 + 4].copy_from_slice(&0u32.to_le_bytes()); // sub_id = 0
    sgb[tp0 + 8..tp0 + 12].copy_from_slice(&((inst0 - tp0) as i32).to_le_bytes());
    sgb[tp0 + 12..tp0 + 16].copy_from_slice(&6i32.to_le_bytes());
    sgb[tp0 + 20..tp0 + 24].copy_from_slice(&((tmb0 - tp0) as i32).to_le_bytes());
    sgb[tp0 + 0x20] = 1; // auto_play = true

    // TL1 @ tl_arr + 0x2C (auto_play=false -> interaction toggle, MUST NOT run on load)
    let tp1 = tl_arr + 0x2C;
    let inst1 = sgb.len();
    for i in 0..3u32 {
        push_i32(&mut sgb, i as i32);
        push_u32(&mut sgb, 16 + i);
    }
    let tmb1 = append_tmlb(
        &mut sgb,
        &[
            (0, &[(b"C019", 0, 256)]), // inst 16
            (1, &[(b"C109", 0, 1)]),   // inst 17
            (2, &[(b"C058", 0, 0)]),   // inst 18
        ],
    );
    sgb[tp1..tp1 + 4].copy_from_slice(&1u32.to_le_bytes()); // sub_id = 1 == on_sub_id
    sgb[tp1 + 8..tp1 + 12].copy_from_slice(&((inst1 - tp1) as i32).to_le_bytes());
    sgb[tp1 + 12..tp1 + 16].copy_from_slice(&3i32.to_le_bytes());
    sgb[tp1 + 20..tp1 + 24].copy_from_slice(&((tmb1 - tp1) as i32).to_le_bytes());

    let st = evaluate_sgb_initial_state(&sgb);
    assert_eq!(
        st.visibility.get(&10),
        Some(&true),
        "t=29 C019 must not clobber t=0"
    );
    assert_eq!(st.light_active.get(&11), Some(&false));
    assert!(st.emissive_off.contains(&12));
    assert_eq!(st.vfx_active.get(&13), Some(&true));
    assert_eq!(st.vfx_active.get(&14), Some(&false));
    assert_eq!(st.vfx_active.get(&15), Some(&false));
    assert!(
        !st.visibility.contains_key(&16),
        "non-AutoPlay toggle timeline must not execute"
    );
    assert!(
        !st.light_active.contains_key(&17),
        "non-AutoPlay toggle timeline must not execute"
    );
    assert!(
        !st.vfx_active.contains_key(&18),
        "non-AutoPlay toggle timeline must not execute"
    );
}

#[test]
fn quick_no_assets_shared_group_overrides_distinguish_record_sizes() {
    use crate::scene::sgb_timeline::extract_shared_group_overrides;
    let mut lgb = vec![0u8; 0x300];
    lgb[0..4].copy_from_slice(b"LGB1");
    let lgp = 12usize;
    lgb[lgp..lgp + 4].copy_from_slice(b"LGP1");
    let layer_off = 0x40usize;
    let chunk_end = 0x300i32;
    lgb[lgp + 4..lgp + 8].copy_from_slice(&(chunk_end - lgp as i32).to_le_bytes());
    let arr_off = lgp + 24;
    lgb[lgp + 20..lgp + 24].copy_from_slice(&1i32.to_le_bytes());
    lgb[arr_off..arr_off + 4].copy_from_slice(&((layer_off - arr_off) as i32).to_le_bytes());

    let obj_tbl = 0x80usize;
    lgb[layer_off + 8..layer_off + 12]
        .copy_from_slice(&((obj_tbl - layer_off) as i32).to_le_bytes());
    lgb[layer_off + 12..layer_off + 16].copy_from_slice(&2i32.to_le_bytes());

    let obj0 = 0xA0usize;
    let obj1 = 0x160usize;
    lgb[obj_tbl..obj_tbl + 4].copy_from_slice(&((obj0 - obj_tbl) as i32).to_le_bytes());
    lgb[obj_tbl + 4..obj_tbl + 8].copy_from_slice(&((obj1 - obj_tbl) as i32).to_le_bytes());

    // obj0: type=6 (SharedGroup), sg_id=100, 12-byte override member 7 flags=0x04 -> false
    lgb[obj0..obj0 + 4].copy_from_slice(&6i32.to_le_bytes());
    lgb[obj0 + 4..obj0 + 8].copy_from_slice(&100u32.to_le_bytes());
    let sg0 = obj0 + 0x30;
    let ov0 = 0x60i32;
    let mp0 = ov0 + 12;
    lgb[sg0 + 0x08..sg0 + 0x0C].copy_from_slice(&ov0.to_le_bytes());
    lgb[sg0 + 0x0C..sg0 + 0x10].copy_from_slice(&1i32.to_le_bytes());
    lgb[sg0 + 0x1C..sg0 + 0x20].copy_from_slice(&mp0.to_le_bytes());
    let rec0 = sg0 + ov0 as usize;
    lgb[rec0..rec0 + 4].copy_from_slice(&7u32.to_le_bytes());
    lgb[rec0 + 4..rec0 + 8].copy_from_slice(&0x04u32.to_le_bytes());

    // obj1: type=6 (SharedGroup), sg_id=200, 48-byte SGOverriddenLight block -> MUST BE SKIPPED!
    lgb[obj1..obj1 + 4].copy_from_slice(&6i32.to_le_bytes());
    lgb[obj1 + 4..obj1 + 8].copy_from_slice(&200u32.to_le_bytes());
    let sg1 = obj1 + 0x30;
    let ov1 = 0x60i32;
    let mp1 = ov1 + 48;
    lgb[sg1 + 0x08..sg1 + 0x0C].copy_from_slice(&ov1.to_le_bytes());
    lgb[sg1 + 0x0C..sg1 + 0x10].copy_from_slice(&1i32.to_le_bytes());
    lgb[sg1 + 0x1C..sg1 + 0x20].copy_from_slice(&mp1.to_le_bytes());
    let rec1 = sg1 + ov1 as usize;
    lgb[rec1..rec1 + 4].copy_from_slice(&9u32.to_le_bytes());
    lgb[rec1 + 4..rec1 + 8].copy_from_slice(&0x04u32.to_le_bytes());

    let ovs = extract_shared_group_overrides(&lgb);
    assert_eq!(ovs.get(&100).and_then(|m| m.get(&7)), Some(&false));
    assert!(!ovs.contains_key(&200));
}

#[test]
fn r10_sgb_timeline_default_state() {
    use crate::scene::sgb_timeline::{evaluate_sgb_initial_state, extract_shared_group_overrides};
    let mut assets = crate::assets::GameAssets::open(game_dir()).expect("open SqPack");
    let real_lgb = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .expect("housing layout");
    assert!(real_lgb.starts_with(b"LGB1"));
    let _real_ovs = extract_shared_group_overrides(&real_lgb);
    let holo_sgb = assets
        .read_bytes("bgcommon/hou/indoor/general/1397/asset/fun_b0_m1397.sgb")
        .expect("hologram fixture");
    let holo_st = evaluate_sgb_initial_state(&holo_sgb);
    assert_eq!(holo_st.vfx_active.get(&11), Some(&true));
    assert!(!holo_st.emissive_off.contains(&1));
}

#[test]
fn r15_sgb_loop_timeline_eval() {
    use crate::scene::sgb_timeline::evaluate_sgb_timelines;
    let game = game_dir();
    assert!(
        game.exists(),
        "Required fixture missing: {}",
        game.display()
    );
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let m0776 = assets
        .read_bytes("bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776.sgb")
        .unwrap();
    let tl_776 = evaluate_sgb_timelines(&m0776, 0);
    let track_776 = tl_776
        .tracks
        .values()
        .find_map(|n| n.tmfc.as_ref())
        .expect("expected TMFC track in m0776");
    let (_, rot0, _) = track_776.eval(0.0, [0.0; 3], [0.0; 3], [1.0; 3]);
    let (_, rot35, _) = track_776.eval(3.5, [0.0; 3], [0.0; 3], [1.0; 3]);
    assert!(
        (rot35[1] - rot0[1]).abs() > 1.0,
        "expected m0776 rotY change over 3.5s: rot0={}, rot35={}",
        rot0[1],
        rot35[1]
    );

    let m1178 = assets
        .read_bytes("bgcommon/hou/indoor/general/1178/asset/fun_b0_m1178.sgb")
        .unwrap();
    let tl_1178 = evaluate_sgb_timelines(&m1178, 0);
    let em_track = tl_1178
        .tracks
        .values()
        .find_map(|n| n.emissive.as_ref())
        .expect("expected C110 BoolTrack in m1178");
    assert!(!em_track.eval(0.0, true));
    assert!(em_track.eval(0.15, false));
    assert!(
        tl_1178.tracks.values().any(|n| n.tmfc.is_some()),
        "expected TMFC gear tracks in m1178"
    );

    let m0040 = assets
        .read_bytes("bgcommon/hou/indoor/gyo/sm/0040/asset/fsh_sm_m0040.sgb")
        .unwrap();
    let tl_40 = evaluate_sgb_timelines(&m0040, 0);
    assert!(
        tl_40.tracks.values().any(|n| n.tmfc.is_some()),
        "expected TMFC swim track in fsh_sm_m0040"
    );
}

#[test]
fn quick_no_assets_r15_bgskin_joint_palette() {
    use crate::assets::skeleton::{JointMatrix3x4, MAX_SKIN_JOINTS, pack_identity_joint_palette};

    assert_eq!(std::mem::size_of::<JointMatrix3x4>(), 48);
    let palette = pack_identity_joint_palette(MAX_SKIN_JOINTS);
    assert_eq!(palette.len(), MAX_SKIN_JOINTS);
    assert_eq!(palette[0], JointMatrix3x4::IDENTITY);
}

#[test]
fn r15_bgskin_joint_palette() {
    use crate::assets::anim::pap::PapFile;
    use crate::assets::anim::sklb::SkeletonAsset;
    use crate::renderer::gpu_cache::VsSrvRole;
    let game = game_dir();
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let mdl_bytes = assets
        .read_bytes("chara/human/c0101/obj/body/b0001/model/c0101b0001_top.mdl")
        .unwrap();
    let mdl = RawMdl::parse(&mdl_bytes).expect("parse skinned MDL");
    assert!(!mdl.bone_names.is_empty(), "expected bone_names in MDL");
    assert!(!mdl.bone_tables.is_empty(), "expected bone_tables in MDL");

    let sklb_bytes = assets
        .read_bytes("chara/human/c0101/skeleton/base/b0001/skl_c0101b0001.sklb")
        .unwrap();
    let rig = SkeletonAsset::parse_sklb(&sklb_bytes).expect("parse SKLB");
    assert!(!rig.bones.is_empty(), "expected bones in SKLB");
    let bind_mats: Vec<glam::Mat4> = mdl.bone_tables[0]
        .iter()
        .map(|&mdl_bone_idx| {
            if let Some(name) = mdl.bone_names.get(mdl_bone_idx as usize)
                && let Some(&rig_idx) = rig.bone_name_to_index.get(name)
            {
                rig.bones[rig_idx].model_bind * rig.bones[rig_idx].inv_bind
            } else {
                glam::Mat4::IDENTITY
            }
        })
        .collect();
    assert_eq!(bind_mats.len(), mdl.bone_tables[0].len());
    for m in &bind_mats {
        assert!((m.w_axis.w - 1.0).abs() < 1e-4);
    }

    let pap_bytes = assets
        .read_bytes("chara/human/c0101/animation/a0001/bt_common/resident/idle.pap")
        .unwrap();
    let pap = PapFile::parse(&pap_bytes).expect("parse PAP");
    assert!(!pap.clips.is_empty(), "expected clips in PAP");

    let shpk_bytes = assets.read_bytes("shader/sm5/shpk/bgskin.shpk").unwrap();
    let pkg = ShpkPackage::parse("shader/sm5/shpk/bgskin.shpk", &shpk_bytes).unwrap();
    let has_joint_srv = pkg.vertex_shaders.iter().any(|vs| {
        vs.textures.iter().any(|t| {
            VsSrvRole::from_name(&t.name) == Some(VsSrvRole::JointMatrixArray) && t.slot == 0
        })
    });
    assert!(
        has_joint_srv,
        "expected g_JointMatrixArray VS SRV at slot 0 in bgskin.shpk"
    );
}

#[test]
fn quick_no_assets_r22_furniture_lamp_self_shadow_exclusion() {
    use crate::renderer::should_exclude_self_shadow;

    assert!(should_exclude_self_shadow(Some(0), Some(0)));
    assert!(!should_exclude_self_shadow(Some(0), Some(1)));
    assert!(!should_exclude_self_shadow(Some(0), None));
    assert!(!should_exclude_self_shadow(None, None));
    assert!(!should_exclude_self_shadow(None, Some(0)));
}

#[test]
fn r22_furniture_lamp_self_shadow_exclusion() {
    use crate::scene::Scene;
    let dir = game_dir();
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let scene = Scene::build_sgb(
        &mut assets,
        "bgcommon/hou/indoor/general/0710/asset/fun_b0_m0710.sgb",
        0,
        0,
    )
    .expect("build Jellyfish fun_b0_m0710 scene");
    assert!(!scene.draw_items.is_empty());
    assert!(!scene.point_lights.is_empty());
    let light_owner = scene.point_lights[0].owner_furniture_id;
    assert_eq!(light_owner, Some(0));
    assert!(
        scene
            .draw_items
            .iter()
            .all(|d| d.owner_furniture_id == light_owner),
        "all Jellyfish sub-meshes must share owner_furniture_id with internal lamp light"
    );
}
