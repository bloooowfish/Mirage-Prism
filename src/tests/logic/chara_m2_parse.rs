use glam::{Mat4, Vec3, Vec4};

use crate::assets::chara::eqdp::{
    EQDP_EMPTY_BLOCK, EqdpFile, EqdpSlotFlags, eqdp_path, resolve_slot_race,
};
use crate::assets::chara::eqp::{
    DEFAULT_EQP_MASK, EQP_BLOCK_ENTRIES, EqpEquippedSets, EqpFile, hidden_attributes_for_slot,
    is_attribute_hidden,
};
use crate::assets::chara::excel::{
    ENPC_SUPPRESS_EQUIP_RAW, ENPC_SUPPRESS_WEAPON_RAW, ENPC_SUPPRESS_WEAPON_U32_RAW, EnpcEquipSlot,
    EnpcModelChara, EnpcModelKind, EnpcWeaponSlot, RawEnpcBaseRow, RawEquipSlot, RawNpcEquipRow,
    RawWeaponSlot, merge_enpc_appearance, merge_weapon_slot,
};
use crate::assets::chara::paths::{AccessorySlot, EquipSlot};
use crate::assets::chara::pbd::HumanPbd;
use crate::assets::exd_fast::{
    ExhColumn, ExhHeaderInfo, ExhLang, ExhPage, find_exd_page_row, find_page_for_row,
    iter_exd_page_subrows,
};

type SubrowEntry = (u16, Vec<u8>);
type SubrowGroup<'a> = (u32, &'a [SubrowEntry]);

fn build_subrow_exd_page(row_size: u16, rows: &[SubrowGroup<'_>]) -> Vec<u8> {
    let mut header = vec![0u8; 0x20];
    header[0..4].copy_from_slice(b"EXDF");
    let offset_table_bytes = (rows.len() * 8) as u32;
    header[0x08..0x0C].copy_from_slice(&offset_table_bytes.to_be_bytes());

    let mut offset_table = Vec::with_capacity(rows.len() * 8);
    let mut sections = Vec::new();
    let sections_base = 0x20 + rows.len() * 8;

    for &(row_id, subrows) in rows {
        let sec_off = (sections_base + sections.len()) as u32;
        offset_table.extend_from_slice(&row_id.to_be_bytes());
        offset_table.extend_from_slice(&sec_off.to_be_bytes());

        let mut payload = Vec::new();
        for (sub_id, data) in subrows {
            assert_eq!(data.len(), usize::from(row_size));
            payload.extend_from_slice(&sub_id.to_be_bytes());
            payload.extend_from_slice(data);
        }
        // Pad to 4-byte boundary just like retail EXDF subrow chunks (e.g. row 0 of HousingEmploymentNpcList)
        while payload.len() % 4 != 0 {
            payload.push(0);
        }
        sections.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        sections.extend_from_slice(&(subrows.len() as u16).to_be_bytes());
        sections.extend_from_slice(&payload);
    }

    let mut out = header;
    out.extend_from_slice(&offset_table);
    out.extend_from_slice(&sections);
    out
}

fn build_single_row_exd_page(rows: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut header = vec![0u8; 0x20];
    header[0..4].copy_from_slice(b"EXDF");
    let offset_table_bytes = (rows.len() * 8) as u32;
    header[0x08..0x0C].copy_from_slice(&offset_table_bytes.to_be_bytes());

    let mut offset_table = Vec::with_capacity(rows.len() * 8);
    let mut sections = Vec::new();
    let sections_base = 0x20 + rows.len() * 8;

    for (row_id, data) in rows {
        let sec_off = (sections_base + sections.len()) as u32;
        offset_table.extend_from_slice(&row_id.to_be_bytes());
        offset_table.extend_from_slice(&sec_off.to_be_bytes());

        sections.extend_from_slice(&(data.len() as u32).to_be_bytes());
        sections.extend_from_slice(&1u16.to_be_bytes());
        sections.extend_from_slice(data);
    }

    let mut out = header;
    out.extend_from_slice(&offset_table);
    out.extend_from_slice(&sections);
    out
}

#[test]
fn quick_no_assets_exd_subrows_and_single_row_lookup() {
    // 1. Subrow sheet (row_kind == 2, matching HousingEmploymentNpcList layout)
    let sub_exh = ExhHeaderInfo {
        row_size: 12,
        row_kind: 2,
        columns: vec![
            ExhColumn {
                data_type: 0x03,
                offset: 8,
            }, // Race (u8)
            ExhColumn {
                data_type: 0x07,
                offset: 0,
            }, // ENpcBase[0] (u32)
            ExhColumn {
                data_type: 0x07,
                offset: 4,
            }, // ENpcBase[1] (u32)
        ],
        pages: vec![ExhPage {
            start_id: 0,
            row_count: 3,
        }],
        languages: vec![ExhLang::None],
    };

    let make_sub = |race: u8, e0: u32, e1: u32| {
        let mut buf = vec![0u8; 12];
        buf[0..4].copy_from_slice(&e0.to_be_bytes());
        buf[4..8].copy_from_slice(&e1.to_be_bytes());
        buf[8] = race;
        buf
    };
    let page = build_subrow_exd_page(
        12,
        &[
            (0, &[(0, make_sub(0, 0, 0))]),
            (
                1,
                &[
                    (0, make_sub(1, 1_008_837, 1_008_838)),
                    (1, make_sub(2, 1_008_839, 1_008_840)),
                ],
            ),
        ],
    );

    let mut visited = Vec::new();
    iter_exd_page_subrows(&sub_exh, &page, |row_id, subrow_id, view| {
        visited.push((row_id, subrow_id, view.u8(0), view.u32(1), view.u32(2)));
    })
    .expect("valid subrow EXDF");
    assert_eq!(
        visited,
        vec![
            (0, 0, 0, 0, 0),
            (1, 0, 1, 1_008_837, 1_008_838),
            (1, 1, 2, 1_008_839, 1_008_840),
        ]
    );

    // Wrong row_kind must fail
    let mut wrong_kind = sub_exh.clone();
    wrong_kind.row_kind = 1;
    assert!(iter_exd_page_subrows(&wrong_kind, &page, |_, _, _| {}).is_err());

    // 2. Single-row O(log N) lookup with u64 (0x0B) and f32 (0x09)
    let single_exh = ExhHeaderInfo {
        row_size: 16,
        row_kind: 1,
        columns: vec![
            ExhColumn {
                data_type: 0x0B,
                offset: 0,
            }, // u64 weapon
            ExhColumn {
                data_type: 0x09,
                offset: 8,
            }, // f32 scale
            ExhColumn {
                data_type: 0x07,
                offset: 12,
            }, // u32 head
        ],
        pages: vec![
            ExhPage {
                start_id: 1_000_000,
                row_count: 500,
            },
            ExhPage {
                start_id: 1_000_500,
                row_count: 500,
            },
        ],
        languages: vec![ExhLang::None],
    };

    assert_eq!(
        find_page_for_row(&single_exh, 1_000_750).map(|p| p.start_id),
        Some(1_000_500)
    );
    assert!(find_page_for_row(&single_exh, 999_999).is_none());

    let make_single = |w: u64, scale: f32, head: u32| {
        let mut buf = vec![0u8; 16];
        buf[0..8].copy_from_slice(&w.to_be_bytes());
        buf[8..12].copy_from_slice(&scale.to_bits().to_be_bytes());
        buf[12..16].copy_from_slice(&head.to_be_bytes());
        buf
    };
    let spage = build_single_row_exd_page(&[
        (
            1_000_500,
            make_single(0x0001_0002_0003_0004, 0.85, 0x0001_1394),
        ),
        (1_000_505, make_single(u64::MAX, 1.0, 0)),
        (1_000_510, make_single(0, 1.25, 0x0002_0054)),
    ]);

    let r0 = find_exd_page_row(&single_exh, &spage, 1_000_500, |v| {
        (v.u64(0), v.f32(1), v.u32(2))
    })
    .expect("lookup ok")
    .expect("row found");
    assert_eq!(r0.0, 0x0001_0002_0003_0004);
    assert!((r0.1 - 0.85).abs() < 1e-6);
    assert_eq!(r0.2, 0x0001_1394);

    let r1 = find_exd_page_row(&single_exh, &spage, 1_000_505, |v| v.u64(0))
        .expect("lookup ok")
        .expect("row found");
    assert_eq!(r1, u64::MAX);

    let missing = find_exd_page_row(&single_exh, &spage, 1_000_507, |v| v.u32(2)).expect("ok");
    assert!(missing.is_none());
}

fn build_synthetic_eqp() -> (u64, EqpFile) {
    // Populate blocks 0 and 3 (set IDs 1..159 and 480..639)
    let block_mask: u64 = (1u64 << 0) | (1u64 << 3);
    let mut raw = vec![0u8; 2 * EQP_BLOCK_ENTRIES * 8];
    raw[0..8].copy_from_slice(&block_mask.to_le_bytes());

    let mut write_entry = |set_id: u16, bytes: [u8; 8]| {
        let blk = usize::from(set_id) / EQP_BLOCK_ENTRIES;
        let idx = usize::from(set_id) % EQP_BLOCK_ENTRIES;
        let pop = (block_mask & ((1u64 << blk) - 1)).count_ones() as usize;
        let off = (pop * EQP_BLOCK_ENTRIES + idx) * 8;
        raw[off..off + 8].copy_from_slice(&bytes);
    };

    // Retail e0084 bytes: knee-high boots (sho byte4=0x0f -> mode 3) hide dwn atr_hiz & atr_sne
    write_entry(84, [0x03, 0x6F, 0x61, 0x13, 0x0F, 0xE0, 0x3F, 0x00]);
    // Long-sleeve gloves (glv byte3=0x07 -> active + mode 3) + hat (met byte5=0x13 -> hair_mode=1 + neck flag)
    write_entry(50, [0x01, 0x3F, 0x61, 0x07, 0x03, 0x13, 0x23, 0x00]);
    // Spectacles (e5012-like: met byte5=0xE1 -> hair_mode=0, byte6=0x3F -> hides NOTHING on hair)
    write_entry(51, [0x00, 0x3F, 0x60, 0x78, 0x08, 0xE1, 0x3F, 0x03]);
    // Bonnet / hood (met byte5=0xED -> hair_mode=6 -> hides atr_kam + atr_bak, keeps hair mesh)
    write_entry(52, [0x00, 0x3F, 0x60, 0x78, 0x08, 0xED, 0x3F, 0x00]);
    // Full-body robe in block 3 (set_id = 485): top byte1 bits 0..2 clear -> overrides met/glv/dwn; met byte5=0x05 -> hair_mode=2 hides hair
    write_entry(485, [0x01, 0x20, 0x61, 0x70, 0x00, 0x05, 0x00, 0x00]);

    (
        block_mask,
        EqpFile::parse(&raw).expect("valid synthetic EQP"),
    )
}

#[test]
fn quick_no_assets_chara_m2_eqp_sparse_and_merge() {
    let (block_mask, eqp) = build_synthetic_eqp();
    assert_eq!(eqp.block_mask(), block_mask);
    assert!(eqp.entry(0).is_none(), "set_id 0 is the block mask header");
    assert!(eqp.entry(200).is_none(), "block 1 is unmapped");
    assert_eq!(
        eqp.entry(84),
        Some([0x03, 0x6F, 0x61, 0x13, 0x0F, 0xE0, 0x3F, 0x00])
    );
    assert_eq!(
        eqp.entry(485),
        Some([0x01, 0x20, 0x61, 0x70, 0x00, 0x05, 0x00, 0x00])
    );

    // Naked character keeps retail default mask and hides nothing
    let naked = eqp.merge_equipped(EqpEquippedSets::default(), false);
    assert_eq!(naked.bytes(), DEFAULT_EQP_MASK);
    assert!(hidden_attributes_for_slot(naked, EquipSlot::Dwn).is_empty());

    // e0084 full outfit: boots hide atr_hiz & atr_sne on dwn; atr_lpd stays visible on sho
    let m84 = eqp.merge_equipped(
        EqpEquippedSets {
            met: 0,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(is_attribute_hidden(m84, EquipSlot::Dwn, "atr_hiz"));
    assert!(is_attribute_hidden(m84, EquipSlot::Dwn, "atr_sne"));
    assert!(!is_attribute_hidden(m84, EquipSlot::Sho, "atr_lpd"));
    assert!(!is_attribute_hidden(m84, EquipSlot::Top, "atr_ude"));
    assert!(!is_attribute_hidden(m84, EquipSlot::Top, "atr_hij"));

    // Full-body robe (set 485) hides glv, dwn, met slots and hides hair/ears/horns
    let robe = eqp.merge_equipped(
        EqpEquippedSets {
            met: 50,
            top: 485,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(robe.is_slot_hidden(EquipSlot::Met));
    assert!(robe.is_slot_hidden(EquipSlot::Glv));
    assert!(robe.is_slot_hidden(EquipSlot::Dwn));
    assert!(robe.is_hair_hidden());
    assert!(robe.is_tail_hidden());
    assert!(robe.is_zear_hidden());
    assert!(robe.is_horn_hidden());
}

#[test]
fn quick_no_assets_chara_m2_eqp_headwear_hair_modes() {
    let (_, eqp) = build_synthetic_eqp();

    // Long gloves + hat (hair_mode=1) hide atr_ude, atr_hij, atr_nek on Top and atr_kam on Hair (NOT full hair)
    let m50 = eqp.merge_equipped(
        EqpEquippedSets {
            met: 50,
            top: 84,
            glv: 50,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(is_attribute_hidden(m50, EquipSlot::Top, "atr_ude"));
    assert!(is_attribute_hidden(m50, EquipSlot::Top, "atr_hij"));
    assert!(is_attribute_hidden(m50, EquipSlot::Top, "atr_nek"));
    assert!(!m50.is_hair_hidden());
    assert!(m50.hidden_hair_attributes().contains("atr_kam"));
    assert!(m50.is_ear_hidden());

    // Spectacles (hair_mode=0) hide nothing on hair; hair_mode=6 hides atr_kam + atr_bak without hiding full hair
    let m51 = eqp.merge_equipped(
        EqpEquippedSets {
            met: 51,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(!m51.is_hair_hidden());
    assert!(m51.hidden_hair_attributes().is_empty());

    let m52 = eqp.merge_equipped(
        EqpEquippedSets {
            met: 52,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(!m52.is_hair_hidden());
    assert!(m52.hidden_hair_attributes().contains("atr_kam"));
    assert!(m52.hidden_hair_attributes().contains("atr_bak"));

    let m50_no_hat = eqp.merge_equipped(
        EqpEquippedSets {
            met: 50,
            top: 84,
            glv: 50,
            dwn: 84,
            sho: 84,
        },
        true,
    );
    assert!(!is_attribute_hidden(m50_no_hat, EquipSlot::Top, "atr_nek"));
    assert!(m50_no_hat.hidden_hair_attributes().is_empty());
}

fn build_synthetic_eqdp(block_size: u16, block_count: u16, entries: &[(u16, u16)]) -> Vec<u8> {
    let mut block_offsets = vec![EQDP_EMPTY_BLOCK; usize::from(block_count)];
    let mut data_blocks: Vec<Vec<u16>> = Vec::new();
    for &(set_id, val) in entries {
        let bi = usize::from(set_id) / usize::from(block_size);
        let ei = usize::from(set_id) % usize::from(block_size);
        if block_offsets[bi] == EQDP_EMPTY_BLOCK {
            block_offsets[bi] = (data_blocks.len() * usize::from(block_size)) as u16;
            data_blocks.push(vec![0u16; usize::from(block_size)]);
        }
        let blk_slot = usize::from(block_offsets[bi]) / usize::from(block_size);
        data_blocks[blk_slot][ei] = val;
    }

    let mut raw = Vec::new();
    raw.extend_from_slice(&257u16.to_le_bytes());
    raw.extend_from_slice(&block_size.to_le_bytes());
    raw.extend_from_slice(&block_count.to_le_bytes());
    for bo in block_offsets {
        raw.extend_from_slice(&bo.to_le_bytes());
    }
    for blk in data_blocks {
        for v in blk {
            raw.extend_from_slice(&v.to_le_bytes());
        }
    }
    raw
}

#[test]
fn quick_no_assets_chara_m2_eqdp_parse_and_fallback() {
    assert_eq!(
        eqdp_path(1801, false),
        "chara/xls/charadb/equipmentdeformerparameter/c1801.eqdp"
    );
    assert_eq!(
        eqdp_path(101, true),
        "chara/xls/charadb/accessorydeformerparameter/c0101.eqdp"
    );

    // c0101 has e0084 top/glv/dwn/sho (0x03FC) and e0070 met mat+mdl (0x0003)
    let c0101 = EqdpFile::parse(&build_synthetic_eqdp(64, 4, &[(84, 0x03FC), (70, 0x0003)]))
        .expect("c0101 eqdp");
    // c0201 has e0070 met model-only (0x0002 -> mat falls back to c0101!)
    let c0201 = EqdpFile::parse(&build_synthetic_eqdp(64, 4, &[(70, 0x0002)])).expect("c0201 eqdp");
    // c1801 has empty table
    let c1801 = EqdpFile::parse(&build_synthetic_eqdp(64, 4, &[])).expect("c1801 eqdp");

    assert_eq!(c0101.id(), 257);
    assert_eq!(c0101.block_size(), 64);
    assert_eq!(c0101.block_count(), 4);
    assert_eq!(
        c0101.equip_slot_flags(84, EquipSlot::Top),
        EqdpSlotFlags {
            has_material: true,
            has_model: true,
        }
    );
    assert_eq!(
        c0101.equip_slot_flags(84, EquipSlot::Met),
        EqdpSlotFlags {
            has_material: false,
            has_model: false,
        }
    );
    assert_eq!(
        c0101.accessory_slot_flags(84, AccessorySlot::Nek),
        EqdpSlotFlags {
            has_material: true,
            has_model: true,
        }
    );

    let parent_fn = |race: u16| match race {
        1801 => Some(201),
        201 => Some(101),
        _ => None,
    };
    let lookup = |race: u16, set_id: u16, slot_idx: u8| match race {
        101 => Some(c0101.slot_flags(set_id, slot_idx)),
        201 => Some(c0201.slot_flags(set_id, slot_idx)),
        1801 => Some(c1801.slot_flags(set_id, slot_idx)),
        _ => None,
    };

    // Split model vs material resolution: c1801 -> c0201 (model) -> c0101 (material)
    assert_eq!(
        resolve_slot_race(1801, EquipSlot::Met.imc_part_slot(), 70, lookup, parent_fn),
        (201, 101)
    );
    // Full fallback to root c0101
    assert_eq!(
        resolve_slot_race(1801, EquipSlot::Top.imc_part_slot(), 84, lookup, parent_fn),
        (101, 101)
    );
}

fn encode_pbd_block(bones: &[(&str, [f32; 12])]) -> Vec<u8> {
    let bc = bones.len();
    let name_offs_len = 4 + bc * 2;
    let mat_start = (name_offs_len + 3) & !3;
    let str_start = mat_start + bc * 48;

    let mut strs = Vec::new();
    let mut rel_offs = Vec::with_capacity(bc);
    for (name, _) in bones {
        rel_offs.push((str_start + strs.len()) as u16);
        strs.extend_from_slice(name.as_bytes());
        strs.push(0);
    }

    let mut blk = Vec::new();
    blk.extend_from_slice(&(bc as u32).to_le_bytes());
    for ro in rel_offs {
        blk.extend_from_slice(&ro.to_le_bytes());
    }
    while blk.len() < mat_start {
        blk.push(0);
    }
    for (_, m) in bones {
        for f in m {
            blk.extend_from_slice(&f.to_le_bytes());
        }
    }
    blk.extend_from_slice(&strs);
    while blk.len() % 4 != 0 {
        blk.push(0);
    }
    blk
}

#[test]
fn quick_no_assets_chara_m2_pbd_tree_and_deformer() {
    // 4-node tree: c0101 (root, node 0) -> c0201 (node 1) -> c1801 (node 2), and c0301 (node 3) under c0101
    let b201 = encode_pbd_block(&[(
        "j_kosi",
        [0.8, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, -0.1, 0.0, 0.0, 0.8, 0.0],
    )]);
    let b1801 = encode_pbd_block(&[(
        "j_kosi",
        [0.9, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 0.0, 0.95, 0.0],
    )]);
    let b301 = encode_pbd_block(&[(
        "j_kosi",
        [1.2, 0.0, 0.0, 0.0, 0.0, 1.1, 0.0, 0.2, 0.0, 0.0, 1.2, 0.0],
    )]);

    let count = 4usize;
    let base_blocks = 4 + count * 12 + count * 8;
    let off_201 = base_blocks as u32;
    let off_1801 = off_201 + b201.len() as u32;
    let off_301 = off_1801 + b1801.len() as u32;

    let mut raw = Vec::new();
    raw.extend_from_slice(&(count as u32).to_le_bytes());
    // Headers: (race, tree_idx, offset, scale)
    for (race, tidx, off, scale) in [
        (101u16, 0u16, 0u32, 1.525f32),
        (201, 1, off_201, 1.418),
        (1801, 2, off_1801, 1.418),
        (301, 3, off_301, 1.600),
    ] {
        raw.extend_from_slice(&race.to_le_bytes());
        raw.extend_from_slice(&tidx.to_le_bytes());
        raw.extend_from_slice(&off.to_le_bytes());
        raw.extend_from_slice(&scale.to_le_bytes());
    }
    // Tree nodes: (parent, first_child, next_sibling, header_idx)
    for (par, fc, ns, hidx) in [
        (-1i16, 1i16, -1i16, 0i16),
        (0, 2, 3, 1),
        (1, -1, -1, 2),
        (0, -1, -1, 3),
    ] {
        raw.extend_from_slice(&par.to_le_bytes());
        raw.extend_from_slice(&fc.to_le_bytes());
        raw.extend_from_slice(&ns.to_le_bytes());
        raw.extend_from_slice(&hidx.to_le_bytes());
    }
    raw.extend_from_slice(&b201);
    raw.extend_from_slice(&b1801);
    raw.extend_from_slice(&b301);

    let pbd = HumanPbd::parse(&raw).expect("valid synthetic PBD");
    assert_eq!(pbd.entry_count(), 4);
    assert_eq!(pbd.entry(101).map(|e| e.race_code), Some(101));
    assert!((pbd.race_scale(101).unwrap_or(0.0) - 1.525).abs() < 1e-4);
    assert_eq!(pbd.parent_race(101), None);
    assert_eq!(pbd.parent_race(201), Some(101));
    assert_eq!(pbd.parent_race(1801), Some(201));
    assert_eq!(pbd.parent_race(301), Some(101));

    // Same race -> empty
    assert!(pbd.compute_deformer(101, 101).is_empty());

    // Direct parent -> child (c0201 -> c1801)
    let d_201_1801 = pbd.compute_deformer(1801, 201);
    let m_direct = d_201_1801["j_kosi"];
    let p_in = Vec4::new(1.0, 2.0, 1.0, 1.0);
    let p_out = m_direct * p_in;
    assert!((p_out.x - 0.9).abs() < 1e-5);
    assert!((p_out.y - 2.05).abs() < 1e-5);
    assert!((p_out.z - 0.95).abs() < 1e-5);

    // Multi-hop ancestor -> descendant (c0101 -> c1801 = D[1801] * D[201])
    let d_101_1801 = pbd.compute_deformer(1801, 101);
    let m_chain = d_101_1801["j_kosi"];
    let m201 = pbd.bone_deformers(201).unwrap()["j_kosi"];
    let m1801 = pbd.bone_deformers(1801).unwrap()["j_kosi"];
    let expected_chain = m1801 * m201;
    assert!(m_chain.abs_diff_eq(expected_chain, 1e-5));

    // Cross-branch (c0301 -> c1801 = D[1801] * D[201] * D[301].inverse())
    let d_301_1801 = pbd.compute_deformer(1801, 301);
    let m301 = pbd.bone_deformers(301).unwrap()["j_kosi"];
    let expected_cross = expected_chain * m301.inverse();
    assert!(d_301_1801["j_kosi"].abs_diff_eq(expected_cross, 1e-5));
    let roundtrip = d_301_1801["j_kosi"] * (m301 * Vec4::from((Vec3::new(0.5, 1.0, -0.3), 1.0)));
    let direct_target = expected_chain * Vec4::new(0.5, 1.0, -0.3, 1.0);
    assert!((roundtrip - direct_target).length() < 1e-5);
    assert!(Mat4::IDENTITY.abs_diff_eq(Mat4::IDENTITY, 1e-6));
}

#[test]
fn quick_no_assets_chara_m2_enpc_merge_rules() {
    let mut customize = [0u8; 26];
    customize[0] = 6; // Au Ra
    customize[1] = 1; // Female
    customize[2] = 1; // Adult
    customize[4] = 12; // Xaela -> c1401

    let base = RawEnpcBaseRow {
        scale: 0.0, // <= 0 must default to 1.0
        model_chara_id: 0,
        customize,
        npc_equip_id: 42,
        behavior: 30045,
        main_hand: RawWeaponSlot {
            raw: ENPC_SUPPRESS_WEAPON_RAW, // Explicit suppress (Kojin rule)
            stain0: 0,
            stain1: 0,
        },
        off_hand: RawWeaponSlot::default(),
        head: RawEquipSlot {
            raw: 0x0001_1394, // e5012 v1 override
            stain0: 44,
            stain1: 77,
        },
        visor: true,
        not_rewrite_height: false,
        body: RawEquipSlot {
            raw: 0, // inherit NpcEquip body, override stain1
            stain0: 0,
            stain1: 99,
        },
        hands: RawEquipSlot {
            raw: ENPC_SUPPRESS_EQUIP_RAW, // suppress NpcEquip hands
            stain0: 0,
            stain1: 0,
        },
        glasses: [0, 12],
        ..RawEnpcBaseRow::default()
    };

    let npc_equip = RawNpcEquipRow {
        main_hand: RawWeaponSlot {
            raw: 0x0001_0002_0065,
            stain0: 1,
            stain1: 2,
        },
        off_hand: RawWeaponSlot {
            raw: (3u64 << 32) | (4u64 << 16) | 201u64,
            stain0: 5,
            stain1: 6,
        },
        head: RawEquipSlot {
            raw: 0x0001_000A,
            stain0: 10,
            stain1: 11,
        },
        body: RawEquipSlot {
            raw: 0x0002_0054, // e0084 v2
            stain0: 15,
            stain1: 16,
        },
        hands: RawEquipSlot {
            raw: 0x0001_0054,
            stain0: 0,
            stain1: 0,
        },
        glasses: [7, 8],
        ..RawNpcEquipRow::default()
    };

    let human = merge_enpc_appearance(
        1_018_663,
        &base,
        Some(&npc_equip),
        EnpcModelChara {
            row_id: 0,
            model_type: 1,
            model: 0,
            base: 0,
            variant: 0,
            radius: 0.5,
            height: 1.5,
        },
    );
    assert!((human.scale - 1.0).abs() < 1e-6);
    assert_eq!(
        human.kind,
        EnpcModelKind::Human {
            skeleton_id: 1401,
            customize,
            glasses: [7, 12],
            visor_toggled: true,
        }
    );
    assert_eq!(
        human.main_hand, None,
        "u64::MAX must suppress NpcEquip weapon"
    );
    assert_eq!(
        merge_weapon_slot(
            RawWeaponSlot {
                raw: ENPC_SUPPRESS_WEAPON_U32_RAW,
                stain0: 0,
                stain1: 0,
            },
            Some(npc_equip.main_hand),
        ),
        None,
        "0xFFFF_FFFF (Kojin retail sentinel) must suppress NpcEquip weapon"
    );
    assert_eq!(
        human.off_hand,
        Some(EnpcWeaponSlot {
            skeleton_id: 201,
            model_id: 4,
            variant: 3,
            stain0: 5,
            stain1: 6,
        })
    );
    assert_eq!(
        human.equipment.head,
        Some(EnpcEquipSlot {
            model_id: 5012,
            variant: 1,
            stain0: 44,
            stain1: 77,
        })
    );
    assert_eq!(
        human.equipment.body,
        Some(EnpcEquipSlot {
            model_id: 84,
            variant: 2,
            stain0: 15,
            stain1: 99,
        })
    );
    assert_eq!(
        human.equipment.hands, None,
        "u32::MAX must suppress NpcEquip armor"
    );
    assert_eq!(
        human.equipment.equip_slot(EquipSlot::Met),
        human.equipment.head
    );
    assert_eq!(human.equipment.accessory_slot(AccessorySlot::Ear), None);
}

#[test]
fn quick_no_assets_chara_m2_enpc_merge_demihuman_and_monster() {
    // Demihuman with Scale = 0.85 (Loporrit)
    let demi_base = RawEnpcBaseRow {
        scale: 0.85,
        ..RawEnpcBaseRow::default()
    };
    let demi = merge_enpc_appearance(
        1_045_258,
        &demi_base,
        None,
        EnpcModelChara {
            row_id: 3263,
            model_type: 2,
            model: 1052,
            base: 1,
            variant: 1,
            radius: 0.4,
            height: 0.8,
        },
    );
    assert!((demi.scale - 0.85).abs() < 1e-6);
    assert_eq!(
        demi.kind,
        EnpcModelKind::Demihuman {
            model_id: 1052,
            base_id: 1,
            variant_id: 1,
        }
    );

    // Monster (Namazu)
    let mon = merge_enpc_appearance(
        1_025_717,
        &RawEnpcBaseRow {
            scale: 1.0,
            ..RawEnpcBaseRow::default()
        },
        None,
        EnpcModelChara {
            row_id: 1793,
            model_type: 3,
            model: 405,
            base: 1,
            variant: 1,
            radius: 0.5,
            height: 1.0,
        },
    );
    assert_eq!(
        mon.kind,
        EnpcModelKind::Monster {
            model_id: 405,
            base_id: 1,
            variant_id: 1,
        }
    );
}
