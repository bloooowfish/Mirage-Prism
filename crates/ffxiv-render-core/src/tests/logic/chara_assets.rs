use crate::assets::chara::cmp::{CustomizeParameterBytes, HUMAN_CMP_MIN_SIZE, HumanCmp};
use crate::assets::chara::color_set::{COLORSET_HALF_COUNT, ColorSetData, ColorSetFormat};
use crate::assets::chara::est::EstFile;
use crate::assets::chara::imc::ImcFile;
use crate::assets::chara::paths::{
    AccessorySlot, EquipSlot, EstKind, demihuman_equip_imc, demihuman_equip_mdl,
    demihuman_equip_mtrl_dir, demihuman_sklb, dx11_prefixed_texture_path, human_acc_imc,
    human_acc_mdl, human_acc_mtrl_dir, human_base_sklb, human_body_mdl, human_equip_imc,
    human_equip_mdl, human_equip_mtrl_dir, human_extra_sklb, human_face_mdl, human_face_mtrl_dir,
    human_hair_mdl, human_has_tail, human_has_zear, human_race_code, human_tail_mdl,
    human_zear_mdl, monster_body_imc, monster_body_mdl, monster_body_mtrl_dir, monster_sklb,
    resolve_face_ids, resolve_mdl_material_path,
};
use crate::assets::chara::stm::{GUD_HALF_OFFSETS, LEGACY_HALF_OFFSETS, StmFile, StmKind};
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;

fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_f32(buf: &mut [u8], off: usize, v: f32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_rgba(buf: &mut [u8], off: usize, rgba: [u8; 4]) {
    buf[off..off + 4].copy_from_slice(&rgba);
}

fn build_synthetic_stm(ver: u16, template_key: u16, sub_arrays: &[Vec<u8>]) -> Vec<u8> {
    let mut end_offs = Vec::with_capacity(sub_arrays.len());
    let mut payload = Vec::new();
    for arr in sub_arrays {
        assert_eq!(arr.len() % 2, 0);
        payload.extend_from_slice(arr);
        end_offs.push((payload.len() / 2) as u16);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x534Du16.to_le_bytes()); // "MS"
    out.extend_from_slice(&ver.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // count = 1
    out.extend_from_slice(&0x0903u16.to_le_bytes());
    out.extend_from_slice(&u32::from(template_key).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // u16 offset = 0
    for eo in end_offs {
        out.extend_from_slice(&eo.to_le_bytes());
    }
    out.extend_from_slice(&payload);
    out
}

fn make_synthetic_cmp() -> HumanCmp {
    let mut raw = vec![0u8; HUMAN_CMP_MIN_SIZE];
    put_rgba(&mut raw, 5 * 4, [255, 128, 0, 255]);
    put_rgba(&mut raw, 9 * 4, [0, 255, 128, 255]);
    put_rgba(&mut raw, 0x0400 + 3 * 4, [200, 100, 50, 255]);
    put_rgba(&mut raw, 0x0800 + 7 * 4, [180, 90, 90, 128]);
    put_rgba(&mut raw, 0x0C00 + 4 * 4, [64, 128, 192, 255]);
    put_rgba(&mut raw, 0x1000 + 11 * 4, [255, 128, 0, 153]);
    put_rgba(&mut raw, 0x4800 + 24 * 4, [240, 200, 160, 255]);
    put_rgba(&mut raw, 0x4C00 + 12 * 8, [120, 80, 40, 255]);
    put_rgba(&mut raw, 0x4C00 + 12 * 8 + 4, [1, 2, 3, 255]);
    put_f32(&mut raw, 0x2_C800, 0.96);
    put_f32(&mut raw, 0x2_C804, 1.04);
    put_f32(&mut raw, 0x2_C808, 0.4);
    put_f32(&mut raw, 0x2_C80C, 1.5);
    put_f32(&mut raw, 0x2_C810, 0.92);
    put_f32(&mut raw, 0x2_C814, 1.08);
    HumanCmp::parse(&raw).expect("valid synthetic human.cmp")
}

#[test]
fn quick_no_assets_chara_cmp_scaling_and_groups() {
    assert!(HumanCmp::parse(&[0u8; 1024]).is_err());
    assert_eq!(std::mem::size_of::<CustomizeParameterBytes>(), 112);

    assert_eq!(HumanCmp::group_index(1, 1, 0), 0);
    assert_eq!(HumanCmp::group_index(1, 1, 1), 1);
    assert_eq!(HumanCmp::group_index(1, 2, 0), 2);
    assert_eq!(HumanCmp::group_index(8, 16, 1), 31);

    let cmp = make_synthetic_cmp();
    assert!((cmp.height_scale(1, 0, 1, 50) - 1.0).abs() < 1e-5);
    assert!((cmp.height_scale(1, 0, 1, 0xFF) - 1.0).abs() < 1e-5);
    assert!((cmp.height_scale(1, 1, 1, 100) - 1.08).abs() < 1e-5);
    assert!((cmp.muscle_tone(1, 1, 0, 1, 50) - 0.95).abs() < 1e-5);
    assert!((cmp.muscle_tone(2, 3, 0, 1, 50) - 1.0).abs() < 1e-5);
}

#[test]
fn quick_no_assets_chara_cmp_customize_cb() {
    let cmp = make_synthetic_cmp();
    let mut cust = [0u8; 26];
    cust[0x00] = 1; // Hyur
    cust[0x01] = 0; // Male
    cust[0x02] = 1; // BodyType 1
    cust[0x04] = 1; // Midlander
    cust[0x07] = 0x80; // Highlights ON
    cust[0x08] = 24; // SkinColor
    cust[0x09] = 9; // RightEye
    cust[0x0A] = 12; // HairColor
    cust[0x0B] = 3; // HighlightColor
    cust[0x0D] = 4; // TattooColor
    cust[0x0F] = 5; // LeftEye
    cust[0x13] = 0x80; // Lipstick ON
    cust[0x14] = 7; // LipColor
    cust[0x15] = 50; // Muscle
    cust[0x18] = 0x81; // Facepaint 1 + reversed
    cust[0x19] = 11; // Facepaint color

    let cb = cmp.build_customize_parameter(&cust);
    assert_eq!(bytemuck::bytes_of(&cb).len(), 112);
    assert!((cb.skin_color[0] - (240.0 / 255.0_f32).powi(2)).abs() < 1e-6);
    assert!((cb.skin_color[3] - 0.95).abs() < 1e-5);
    assert!((cb.lip_color[3] - 128.0 / 255.0).abs() < 1e-6);
    assert!((cb.main_color[0] - (120.0 / 255.0_f32).powi(2)).abs() < 1e-6);
    assert!((cb.main_color[3] - (-1.0)).abs() < 1e-6);
    assert!((cb.mesh_color[0] - (200.0 / 255.0_f32).powi(2)).abs() < 1e-6);
    assert!((cb.mesh_color[3] - 1.0).abs() < 1e-6);
    assert!((cb.left_color[0] - 1.0).abs() < 1e-6);
    assert!((cb.left_color[3] - 0.0).abs() < 1e-6);
    assert!((cb.right_color[1] - 1.0).abs() < 1e-6);

    cust[0x00] = 6;
    cust[0x04] = 11;
    cust[0x07] = 0;
    cust[0x0C] = 0x40; // Left limbal only
    cust[0x13] = 0;
    cust[0x18] = 0;
    let aura_cb = cmp.build_customize_parameter(&cust);
    assert_eq!(aura_cb.lip_color, [0.0; 4]);
    assert!((aura_cb.main_color[3] - 1.0).abs() < 1e-6);
    assert!((aura_cb.mesh_color[3] - 0.0).abs() < 1e-6);
    assert!((aura_cb.left_color[3] - 1.0).abs() < 1e-6);
    assert!((aura_cb.right_color[3] - 0.0).abs() < 1e-6);

    let decal = cmp.build_decal_color(&cust);
    assert!((decal[0] - 1.0).abs() < 1e-6);
    assert!((decal[1] - 64.0 / 255.0).abs() < 1e-6);
    assert!((decal[3] - 153.0 / 255.0).abs() < 1e-6);
}

#[test]
fn quick_no_assets_chara_imc_parse_and_fallback() {
    assert!(ImcFile::parse(&[0, 0]).is_err());

    // variant_count=1 (2 rows), part_mask=0x0003 (parts 0 and 1)
    let mut raw = Vec::new();
    raw.extend_from_slice(&1u16.to_le_bytes());
    raw.extend_from_slice(&0x0003u16.to_le_bytes());
    // Row 0: part 0 (mat=0 -> effective 1, attr=0x3FF, snd=2), part 1 (mat=1, attr=0x005, snd=0)
    raw.extend_from_slice(&[0, 0]);
    raw.extend_from_slice(&(0x03FFu16 | (2u16 << 10)).to_le_bytes());
    raw.extend_from_slice(&[7, 1]);
    raw.extend_from_slice(&[1, 2]);
    raw.extend_from_slice(&0x0005u16.to_le_bytes());
    raw.extend_from_slice(&[0, 0]);
    // Row 1: part 0 (mat=3), part 1 (mat=4)
    raw.extend_from_slice(&[3, 0, 0x0A, 0x04, 0, 0]);
    raw.extend_from_slice(&[4, 0, 0x00, 0x00, 0, 0]);

    let imc = ImcFile::parse(&raw).expect("valid IMC");
    let e0 = imc.entry(0, 0).expect("row 0 part 0");
    assert_eq!(e0.material_id, 0);
    assert_eq!(e0.effective_material_id(), 1);
    assert_eq!(e0.attribute_mask, 0x03FF);
    assert_eq!(e0.sound_id, 2);
    assert_eq!(e0.vfx_id, 7);

    // Variant out-of-range clamps to last row (row 1)
    let clamped = imc.entry(99, 1).expect("clamped row 1 part 1");
    assert_eq!(clamped.effective_material_id(), 4);
    assert!(imc.entry(0, 4).is_none());
}

#[test]
fn quick_no_assets_chara_est_binary_search() {
    assert!(EstFile::parse(&[1, 0, 0, 0]).is_err());

    // Deliberately unsorted input to verify parser sorts for binary search
    let mut raw = Vec::new();
    raw.extend_from_slice(&2u32.to_le_bytes());
    // Key 0: (set=5, race=201), Key 1: (set=1, race=101)
    raw.extend_from_slice(&5u16.to_le_bytes());
    raw.extend_from_slice(&201u16.to_le_bytes());
    raw.extend_from_slice(&1u16.to_le_bytes());
    raw.extend_from_slice(&101u16.to_le_bytes());
    // Values: 12, 3
    raw.extend_from_slice(&12u16.to_le_bytes());
    raw.extend_from_slice(&3u16.to_le_bytes());

    let est = EstFile::parse(&raw).expect("valid EST");
    assert_eq!(est.len(), 2);
    assert!(!est.is_empty());
    assert_eq!(est.lookup(101, 1), Some(3));
    assert_eq!(est.lookup(201, 5), Some(12));
    assert_eq!(est.lookup(101, 99), None);
}

#[test]
fn quick_no_assets_chara_stm_and_colorset_two_channel_dye() {
    // 1) Build GUD STM (ver 0x0201, 12 sub-arrays, template key 1100):
    //    sub[0] (diffuse, 3 halfs): indexed palette with 2 entries + 254B index table
    //      stain 1 -> palette 1 ([0x3C00, 0x3C00, 0x3C00]), stain 44 -> palette 2 ([0x3800, 0x2000, 0x2000])
    let mut sub0 = Vec::new();
    for h in [0x3C00u16, 0x3C00, 0x3C00, 0x3800, 0x2000, 0x2000] {
        sub0.extend_from_slice(&h.to_le_bytes());
    }
    let mut lut = vec![0u8; 254];
    lut[1] = 1;
    lut[44] = 2;
    sub0.extend_from_slice(&lut);

    //    sub[1] (specular, 3 halfs): single broadcast [0, 0, 0] -> must preserve original!
    let sub1 = vec![0u8; 6];
    //    sub[2..6]: empty
    //    sub[6] (roughness, 1 half, GUD half_off=12): single broadcast 0x3400
    let sub6 = 0x3400u16.to_le_bytes().to_vec();
    let gud_subs = vec![
        sub0,
        sub1,
        vec![],
        vec![],
        vec![],
        vec![],
        sub6,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    ];
    let gud_stm = StmFile::parse(&build_synthetic_stm(0x0201, 1100, &gud_subs)).expect("GUD STM");
    assert_eq!(gud_stm.kind(), StmKind::Gud);
    assert_eq!(gud_stm.template_count(), 1);
    assert_eq!(gud_stm.half_offsets(), &GUD_HALF_OFFSETS);
    assert_eq!(
        gud_stm.sample_subarray(1100, 0, 1),
        Some([0x3C00, 0x3C00, 0x3C00])
    );
    assert_eq!(
        gud_stm.sample_subarray(1100, 0, 44),
        Some([0x3800, 0x2000, 0x2000])
    );
    assert_eq!(gud_stm.sample_subarray(1100, 6, 44), Some([0x3400, 0, 0]));

    // Build Dawntrail 32x8 colorset (0x053C = 2048B + 128B StainTable)
    let mut ds = vec![0u8; 2176];
    // Original specular on row 0 (half_off 4..7) = [0x1111, 0x2222, 0x3333]
    put_u16(&mut ds, 4 * 2, 0x1111);
    put_u16(&mut ds, 5 * 2, 0x2222);
    put_u16(&mut ds, 6 * 2, 0x3333);
    // Row 0 stain: flags = bit0 | bit1 | bit6 (0x0043), template = 1100, channel = 0 (Stain0)
    let r0_stain = 0x0043u32 | (1100u32 << 16);
    // Row 1 stain: flags = bit0 (0x0001), template = 1100, channel = 1 (Stain1)
    let r1_stain = 0x0001u32 | ((1100u32 | (1u32 << 11)) << 16);
    put_u32(&mut ds, 2048, r0_stain);
    put_u32(&mut ds, 2052, r1_stain);

    let cs = ColorSetData::parse(&ds, 0x053C)
        .expect("parse DT colorset")
        .expect("has colorset");
    assert_eq!(cs.format, ColorSetFormat::Dawntrail32x8);
    assert_eq!(cs.stain_rows[0].stain_channel, 0);
    assert_eq!(cs.stain_rows[1].stain_channel, 1);

    let dyed = cs.apply_stains(&gud_stm, 1, 44);
    assert_eq!(dyed.len(), COLORSET_HALF_COUNT);
    // Row 0 dyed with Stain0=1: diffuse overwritten, specular preserved, roughness overwritten
    assert_eq!(&dyed[0..3], &[0x3C00, 0x3C00, 0x3C00]);
    assert_eq!(&dyed[4..7], &[0x1111, 0x2222, 0x3333]);
    assert_eq!(dyed[12], 0x3400);
    // Row 1 dyed with Stain1=44 independently at row_base = 32
    assert_eq!(&dyed[32..35], &[0x3800, 0x2000, 0x2000]);

    // 2) Legacy 16x4 colorset auto-expansion to 32x8 + Legacy STM (ver 0x0101)
    let leg_subs = vec![
        [0x3900u16, 0x3A00, 0x3B00]
            .iter()
            .flat_map(|h| h.to_le_bytes())
            .collect(),
        vec![],
        vec![],
        0x4000u16.to_le_bytes().to_vec(), // bit 3 Gloss -> half_off 3
        vec![],
    ];
    let leg_stm = StmFile::parse(&build_synthetic_stm(0x0101, 100, &leg_subs)).expect("Legacy STM");
    assert_eq!(leg_stm.kind(), StmKind::Legacy);
    assert_eq!(leg_stm.half_offsets(), &LEGACY_HALF_OFFSETS);

    let mut leg_ds = vec![0u8; 544];
    put_u16(&mut leg_ds, 0, 0x0101);
    put_u16(&mut leg_ds, 512, 0x0009u16 | (100u16 << 5)); // row 0: bit0 | bit3, tpl 100
    let leg_cs = ColorSetData::parse(&leg_ds, 0x000C)
        .expect("parse legacy colorset")
        .expect("has colorset");
    assert_eq!(leg_cs.format, ColorSetFormat::Legacy16x4);
    assert_eq!(leg_cs.base_table[0], 0x0101);
    assert_eq!(leg_cs.base_table[16], 0); // expanded cols 4..8 zeroed
    assert_eq!(leg_cs.base_table[16 * 32], 0); // expanded rows 16..31 zeroed

    let leg_dyed = leg_cs.apply_stains(&leg_stm, 5, 0);
    assert_eq!(&leg_dyed[0..3], &[0x3900, 0x3A00, 0x3B00]);
    assert_eq!(leg_dyed[3], 0x4000);
}

#[test]
fn quick_no_assets_chara_paths_human_and_slots() {
    let equip_slots = [
        (EquipSlot::Met, "met", 0u8),
        (EquipSlot::Top, "top", 1),
        (EquipSlot::Glv, "glv", 2),
        (EquipSlot::Dwn, "dwn", 3),
        (EquipSlot::Sho, "sho", 4),
    ];
    for (slot, suffix, imc_slot) in equip_slots {
        assert_eq!(slot.suffix(), suffix);
        assert_eq!(slot.imc_part_slot(), imc_slot);
    }
    let acc_slots = [
        (AccessorySlot::Ear, "ear", 0u8),
        (AccessorySlot::Nek, "nek", 1),
        (AccessorySlot::Wrs, "wrs", 2),
        (AccessorySlot::Rir, "rir", 3),
        (AccessorySlot::Ril, "ril", 4),
    ];
    for (slot, suffix, imc_slot) in acc_slots {
        assert_eq!(slot.suffix(), suffix);
        assert_eq!(slot.imc_part_slot(), imc_slot);
    }

    assert_eq!(human_race_code(1, 1, 0, 1), 101);
    assert_eq!(human_race_code(1, 2, 0, 1), 301);
    assert_eq!(human_race_code(3, 5, 1, 1), 1201);
    assert_eq!(human_race_code(4, 7, 0, 1), 701);
    assert_eq!(human_race_code(5, 9, 0, 1), 901);
    assert_eq!(human_race_code(6, 12, 1, 1), 1401);
    assert_eq!(human_race_code(7, 13, 1, 1), 1601);
    assert_eq!(human_race_code(8, 15, 0, 1), 1701);
    assert_eq!(human_race_code(2, 3, 1, 4), 604);

    assert!(human_has_tail(701) && human_has_tail(1401) && !human_has_tail(101));
    assert!(human_has_zear(1701) && human_has_zear(1801) && !human_has_zear(701));
    assert_eq!(resolve_face_ids(2, 1), (101, 101));
    assert_eq!(resolve_face_ids(12, 102), (2, 102));
    assert_eq!(resolve_face_ids(1, 1), (1, 1));
    assert_eq!(
        EstKind::Face.path(),
        "chara/xls/charadb/faceskeletontemplate.est"
    );
    assert_eq!(
        EstKind::Hair.path(),
        "chara/xls/charadb/hairskeletontemplate.est"
    );
    assert_eq!(EstKind::Met.path(), "chara/xls/charadb/extra_met.est");
    assert_eq!(EstKind::Top.path(), "chara/xls/charadb/extra_top.est");
}

#[test]
fn quick_no_assets_chara_paths_npc_and_mtrl_resolve() {
    assert_eq!(
        human_base_sklb(101),
        "chara/human/c0101/skeleton/base/b0001/skl_c0101b0001.sklb"
    );
    assert_eq!(
        human_extra_sklb(101, EstKind::Face, 3),
        "chara/human/c0101/skeleton/face/f0003/skl_c0101f0003.sklb"
    );
    assert_eq!(
        human_body_mdl(101, 1, EquipSlot::Top),
        "chara/human/c0101/obj/body/b0001/model/c0101b0001_top.mdl"
    );
    assert_eq!(
        human_face_mdl(101, 1),
        "chara/human/c0101/obj/face/f0001/model/c0101f0001_fac.mdl"
    );
    assert_eq!(
        human_face_mtrl_dir(101, 1),
        "chara/human/c0101/obj/face/f0001/material"
    );
    assert_eq!(
        human_hair_mdl(101, 1),
        "chara/human/c0101/obj/hair/h0001/model/c0101h0001_hir.mdl"
    );
    assert_eq!(
        human_tail_mdl(701, 1),
        "chara/human/c0701/obj/tail/t0001/model/c0701t0001_til.mdl"
    );
    assert_eq!(
        human_zear_mdl(1701, 1),
        "chara/human/c1701/obj/zear/z0001/model/c1701z0001_zer.mdl"
    );
    assert_eq!(
        human_equip_mdl(101, 84, EquipSlot::Top),
        "chara/equipment/e0084/model/c0101e0084_top.mdl"
    );
    assert_eq!(human_equip_imc(84), "chara/equipment/e0084/e0084.imc");
    assert_eq!(
        human_equip_mtrl_dir(84, 0),
        "chara/equipment/e0084/material/v0001"
    );
    assert_eq!(
        human_acc_mdl(101, 1, AccessorySlot::Wrs),
        "chara/accessory/a0001/model/c0101a0001_wrs.mdl"
    );
    assert_eq!(human_acc_imc(1), "chara/accessory/a0001/a0001.imc");
    assert_eq!(
        human_acc_mtrl_dir(1, 2),
        "chara/accessory/a0001/material/v0002"
    );
    assert_eq!(
        demihuman_sklb(1052),
        "chara/demihuman/d1052/skeleton/base/b0001/skl_d1052b0001.sklb"
    );
    assert_eq!(
        demihuman_equip_mdl(1052, 1, EquipSlot::Met),
        "chara/demihuman/d1052/obj/equipment/e0001/model/d1052e0001_met.mdl"
    );
    assert_eq!(
        demihuman_equip_imc(1052, 1),
        "chara/demihuman/d1052/obj/equipment/e0001/e0001.imc"
    );
    assert_eq!(
        demihuman_equip_mtrl_dir(1052, 1, 1),
        "chara/demihuman/d1052/obj/equipment/e0001/material/v0001"
    );
    assert_eq!(
        monster_sklb(966, 1),
        "chara/monster/m0966/skeleton/base/b0001/skl_m0966b0001.sklb"
    );
    assert_eq!(
        monster_body_mdl(966, 2),
        "chara/monster/m0966/obj/body/b0002/model/m0966b0002.mdl"
    );
    assert_eq!(
        monster_body_imc(966, 2),
        "chara/monster/m0966/obj/body/b0002/b0002.imc"
    );
    assert_eq!(
        monster_body_mtrl_dir(966, 2, 1),
        "chara/monster/m0966/obj/body/b0002/material/v0001"
    );

    assert_eq!(
        resolve_mdl_material_path(
            "/mt_c0101b0001_a.mtrl",
            1401,
            1,
            "chara/equipment/e0084/material/v0001",
            None
        ),
        "chara/human/c1401/obj/body/b0001/material/v0001/mt_c1401b0001_a.mtrl"
    );
    assert_eq!(
        resolve_mdl_material_path(
            "/mt_c0201h0010_hir_a.mtrl",
            1401,
            1,
            "chara/human/c1401/obj/hair/h0010/material/v0001",
            None
        ),
        "chara/human/c0201/obj/hair/h0010/material/v0001/mt_c0201h0010_hir_a.mtrl"
    );
    assert_eq!(
        resolve_mdl_material_path(
            "/mt_c1401f0002_fac_a.mtrl",
            1401,
            1,
            "chara/human/c1401/obj/face/f0102/material",
            Some(102)
        ),
        "chara/human/c1401/obj/face/f0102/material/mt_c1401f0102_fac_a.mtrl"
    );
    assert_eq!(
        dx11_prefixed_texture_path("chara/equipment/e0001/texture/v01_d.tex", 0x8000),
        Some("chara/equipment/e0001/texture/--v01_d.tex".to_string())
    );
    assert_eq!(
        dx11_prefixed_texture_path("chara/equipment/e0084/texture/v02_norm.tex", 0x0000),
        None
    );
}

#[test]
fn quick_no_assets_chara_mtrl_and_mdl_extensions() {
    // 1) Synthetic MTRL with texture_flags (0x8000) + 512B Legacy colorset data_set
    let strings = b"chara/foo/tex.tex\0characterlegacy.shpk\0";
    let mut mtrl_raw = Vec::new();
    mtrl_raw.extend_from_slice(&0x0103_0000u32.to_le_bytes()); // version
    mtrl_raw.extend_from_slice(&0u16.to_le_bytes()); // file_size
    mtrl_raw.extend_from_slice(&512u16.to_le_bytes()); // data_set_size
    mtrl_raw.extend_from_slice(&(strings.len() as u16).to_le_bytes());
    mtrl_raw.extend_from_slice(&18u16.to_le_bytes()); // shpk_name_off
    mtrl_raw.extend_from_slice(&[1, 0, 0, 4]); // tex=1, uv=0, color=0, add=4
    mtrl_raw.extend_from_slice(&0u16.to_le_bytes()); // tex0 off
    mtrl_raw.extend_from_slice(&0x8000u16.to_le_bytes()); // tex0 flags (IsDX11)
    mtrl_raw.extend_from_slice(strings);
    mtrl_raw.extend_from_slice(&0x0004u32.to_le_bytes()); // additional data_flags = HasColorTable
    let mut ds = vec![0u8; 512];
    put_u16(&mut ds, 0, 0x3C00);
    mtrl_raw.extend_from_slice(&ds);
    mtrl_raw.extend_from_slice(&[0u8; 12]); // shader_value_list_size..material_flags

    let mtrl = MtrlFile::parse(&mtrl_raw).expect("parse synthetic MTRL");
    assert_eq!(mtrl.texture_flags, vec![0x8000]);
    assert_eq!(mtrl.data_set.len(), 512);
    let cs = ColorSetData::parse(&mtrl.data_set, mtrl.data_flags)
        .expect("colorset parse")
        .expect("present");
    assert_eq!(cs.base_table[0], 0x3C00);

    // 2) Synthetic MDL with 2 attributes (`atr_ude`, `atr_hij`) + 2 submeshes + 1 LOD0 mesh
    let mdl_strings = b"atr_ude\0atr_hij\0/mt_a.mtrl\0";
    let mut mdl = vec![0u8; 0x44];
    put_u32(&mut mdl, 0, 0x0100_0006); // file_version v6
    put_u16(&mut mdl, 0x0C, 1); // vertex_decl_count = 1
    // 1 VertexDecl (136 B): stream0 off0 F32x3 POS0, then 0xFF terminator
    let mut vdecl = vec![0xFFu8; 136];
    vdecl[0..5].copy_from_slice(&[0, 0, 2, 0, 0]);
    mdl.extend_from_slice(&vdecl);
    // String table header + bytes
    mdl.extend_from_slice(&3u16.to_le_bytes());
    mdl.extend_from_slice(&0u16.to_le_bytes());
    mdl.extend_from_slice(&(mdl_strings.len() as u32).to_le_bytes());
    mdl.extend_from_slice(mdl_strings);
    // ModelHeader (56 B): mesh=1, attr=2, submesh=2, mat=1, bone=0, bt=0
    let mut hdr = vec![0u8; 56];
    put_u16(&mut hdr, 4, 1); // mesh_count
    put_u16(&mut hdr, 6, 2); // attribute_count
    put_u16(&mut hdr, 8, 2); // submesh_count
    put_u16(&mut hdr, 10, 1); // material_count
    mdl.extend_from_slice(&hdr);
    // 3 LODs (180 B): LOD0 mesh_idx=0, mesh_cnt=1
    let mut lods = vec![0u8; 180];
    put_u16(&mut lods, 0, 0);
    put_u16(&mut lods, 2, 1);
    mdl.extend_from_slice(&lods);
    // 1 Mesh (36 B): vcnt=3, icnt=6, mat=0, sub_idx=0, sub_cnt=2, bt=0, start_i=0, vbo=0, stride=12
    let mut mesh = vec![0u8; 36];
    put_u16(&mut mesh, 0, 3);
    put_u32(&mut mesh, 4, 6);
    put_u16(&mut mesh, 8, 0);
    put_u16(&mut mesh, 10, 0);
    put_u16(&mut mesh, 12, 2);
    mesh[32] = 12;
    mesh[35] = 1;
    mdl.extend_from_slice(&mesh);
    // 2 attribute offsets: 0 ("atr_ude"), 8 ("atr_hij")
    mdl.extend_from_slice(&0u32.to_le_bytes());
    mdl.extend_from_slice(&8u32.to_le_bytes());
    // 2 submeshes (32 B)
    mdl.extend_from_slice(&0u32.to_le_bytes());
    mdl.extend_from_slice(&3u32.to_le_bytes());
    mdl.extend_from_slice(&0x0001u32.to_le_bytes());
    mdl.extend_from_slice(&0u16.to_le_bytes());
    mdl.extend_from_slice(&2u16.to_le_bytes());
    mdl.extend_from_slice(&3u32.to_le_bytes());
    mdl.extend_from_slice(&3u32.to_le_bytes());
    mdl.extend_from_slice(&0x0003u32.to_le_bytes());
    mdl.extend_from_slice(&2u16.to_le_bytes());
    mdl.extend_from_slice(&1u16.to_le_bytes());
    // 1 material offset: 16 ("/mt_a.mtrl")
    mdl.extend_from_slice(&16u32.to_le_bytes());
    // LOD0 VB (3 vertices * 12 B) + IB (6 u16 = 12 B)
    let vb_off = mdl.len() as u32;
    for _ in 0..3 {
        mdl.extend_from_slice(&0.0f32.to_le_bytes());
        mdl.extend_from_slice(&1.0f32.to_le_bytes());
        mdl.extend_from_slice(&0.0f32.to_le_bytes());
    }
    let ib_off = mdl.len() as u32;
    for idx in [0u16, 1, 2, 0, 2, 1] {
        mdl.extend_from_slice(&idx.to_le_bytes());
    }
    put_u32(&mut mdl, 0x10, vb_off);
    put_u32(&mut mdl, 0x1C, ib_off);
    put_u32(&mut mdl, 0x28, 36);
    put_u32(&mut mdl, 0x34, 12);

    let parsed = RawMdl::parse(&mdl).expect("parse synthetic MDL");
    assert_eq!(parsed.attributes, vec!["atr_ude", "atr_hij"]);
    assert_eq!(parsed.submeshes.len(), 2);
    assert_eq!(parsed.submeshes[0].attribute_index_mask, 0x0001);
    assert_eq!(parsed.submeshes[1].index_offset, 3);
    assert_eq!(parsed.submeshes[1].attribute_index_mask, 0x0003);
    assert_eq!(parsed.meshes[0].submesh_index, 0);
    assert_eq!(parsed.meshes[0].submesh_count, 2);
}
