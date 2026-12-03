use std::collections::HashMap;

use crate::assets::GameAssets;
use crate::assets::chara::eqdp::{EqdpFile, eqdp_path, resolve_slot_race};
use crate::assets::chara::eqp::{EQP_PATH, EqpEquippedSets, EqpFile, is_attribute_hidden};
use crate::assets::chara::excel::{
    EnpcModelKind, resolve_enpc_appearance, resolve_enpc_appearance_fast,
};
use crate::assets::chara::paths::EquipSlot;
use crate::assets::chara::pbd::{HUMAN_PBD_PATH, HumanPbd};
use crate::assets::exd_fast::{self, ExhLang};
use crate::tests::core_fixtures::game_dir;

#[test]
fn retail_eqp_e0084_hides_dwn_knee_flaps() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");
    let bytes = assets
        .read_bytes(EQP_PATH)
        .expect("read equipmentparameter.eqp");
    let eqp = EqpFile::parse(&bytes).expect("parse EQP");

    assert!(eqp.entry(0).is_none());
    let e84 = eqp.entry(84).expect("e0084 entry present");
    assert_eq!(e84, [0x03, 0x6F, 0x61, 0x13, 0x0F, 0xE0, 0x3F, 0x00]);

    let merged = eqp.merge_equipped(
        EqpEquippedSets {
            met: 0,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(
        is_attribute_hidden(merged, EquipSlot::Dwn, "atr_hiz"),
        "e0084 boots must hide dwn knee flaps (atr_hiz)"
    );
    assert!(
        is_attribute_hidden(merged, EquipSlot::Dwn, "atr_sne"),
        "e0084 boots must hide dwn shins (atr_sne)"
    );
    assert!(
        !is_attribute_hidden(merged, EquipSlot::Sho, "atr_lpd"),
        "e0084 sho atr_lpd stays visible"
    );
    assert!(
        !is_attribute_hidden(merged, EquipSlot::Top, "atr_ude"),
        "e0084 wrist gloves do not hide top sleeves"
    );

    // Retail headwear hair-mode regression checks (0x140447a45..0x140447cb5):
    // - e5012 Oval Reading Glasses (hair_mode=0): must hide NOTHING on hair
    let glasses = eqp.merge_equipped(
        EqpEquippedSets {
            met: 5012,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(
        !glasses.is_hair_hidden(),
        "e5012 spectacles must not hide hair"
    );
    assert!(
        !glasses.hidden_hair_attributes().contains("atr_kam"),
        "e5012 spectacles must not hide scalp atr_kam"
    );

    // - e0007 Hempen Hat (hair_mode=1): hides atr_kam scalp only, keeps lower hair mesh visible
    let hat = eqp.merge_equipped(
        EqpEquippedSets {
            met: 7,
            top: 84,
            glv: 84,
            dwn: 84,
            sho: 84,
        },
        false,
    );
    assert!(!hat.is_hair_hidden(), "e0007 hat keeps lower hair visible");
    assert!(
        hat.hidden_hair_attributes().contains("atr_kam"),
        "e0007 hat hides scalp atr_kam"
    );

    // - Full helms (e0003 Celata hm=2, e0081 Allagan Helm hm=3, e0105 Mask hm=4): hide entire hair mesh
    for helm_id in [3u16, 81, 105] {
        let helm = eqp.merge_equipped(
            EqpEquippedSets {
                met: helm_id,
                top: 84,
                glv: 84,
                dwn: 84,
                sho: 84,
            },
            false,
        );
        assert!(
            helm.is_hair_hidden(),
            "full helm e{helm_id:04} must hide entire hair mesh"
        );
    }
}

#[test]
fn retail_pbd_and_eqdp_cross_race_resolution() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");
    let pbd_bytes = assets.read_bytes(HUMAN_PBD_PATH).expect("read human.pbd");
    let pbd = HumanPbd::parse(&pbd_bytes).expect("parse human.pbd");

    assert_eq!(pbd.entry_count(), 31);
    assert_eq!(pbd.parent_race(101), None);
    assert_eq!(pbd.parent_race(201), Some(101));
    assert_eq!(pbd.parent_race(801), Some(201));
    assert_eq!(pbd.parent_race(1201), Some(1101));
    assert_eq!(pbd.parent_race(1501), Some(901));
    assert_eq!(pbd.parent_race(1801), Some(201));

    // Lalafell F -> M deformer is near-identity
    let lala = pbd.compute_deformer(1201, 1101);
    let lala_kosi = lala.get("j_kosi").expect("j_kosi in c1201");
    assert!(
        lala_kosi.abs_diff_eq(glam::Mat4::IDENTITY, 1e-4),
        "c1201 relative to c1101 should be identity, got {lala_kosi:?}"
    );

    // Hyur M -> Viera F composes D[c1801] * D[c0201]
    let viera = pbd.compute_deformer(1801, 101);
    let sebo = viera.get("j_sebo_a").expect("j_sebo_a in c1801<-c0101");
    let expected = pbd.bone_deformers(1801).unwrap()["j_sebo_a"]
        * pbd.bone_deformers(201).unwrap()["j_sebo_a"];
    assert!(sebo.abs_diff_eq(expected, 1e-5));

    // Load retail 7.58 .eqdp files for c0101, c0201, c1801
    let mut eqdp_cache: HashMap<u16, EqdpFile> = HashMap::new();
    for race in [101u16, 201, 1801] {
        let bytes = assets
            .read_bytes(&eqdp_path(race, false))
            .expect("read retail .eqdp");
        let file = EqdpFile::parse(&bytes).expect("parse .eqdp");
        assert_eq!(
            file.block_size(),
            64,
            "Global 7.58 .eqdp uses block_size=64"
        );
        eqdp_cache.insert(race, file);
    }

    let lookup = |race: u16, set_id: u16, slot_idx: u8| {
        eqdp_cache
            .get(&race)
            .map(|f| f.slot_flags(set_id, slot_idx))
    };

    // e0084 Top on c1801 falls back all the way to c0101
    assert_eq!(
        resolve_slot_race(1801, EquipSlot::Top.imc_part_slot(), 84, lookup, |r| {
            pbd.parent_race(r)
        }),
        (101, 101)
    );
    // e5012 (spectacles) Met on c1801 uses c0201 model + c0101 material!
    assert_eq!(
        resolve_slot_race(1801, EquipSlot::Met.imc_part_slot(), 5012, lookup, |r| {
            pbd.parent_race(r)
        }),
        (201, 101)
    );
}

#[test]
fn retail_exd_subrows_housing_employment_npc_list() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let assets = GameAssets::open(game_dir()).expect("open GameAssets");
    let fast = assets.fast_sqpack();
    let mut pool = fast.new_reader_pool();

    let mut primary_rows = std::collections::HashSet::new();
    let mut total_subrows = 0usize;
    let mut row1_sub0 = None;
    exd_fast::read_sheet_subrows(
        &fast,
        &mut pool,
        "HousingEmploymentNpcList",
        ExhLang::None,
        |row_id, subrow_id, row| {
            primary_rows.insert(row_id);
            total_subrows += 1;
            if row_id == 1 && subrow_id == 0 {
                row1_sub0 = Some((row.u8(0), row.u32(1), row.u32(2)));
            }
        },
    )
    .expect("read HousingEmploymentNpcList subrows");

    assert_eq!(primary_rows.len(), 39);
    assert_eq!(total_subrows, 116);
    assert_eq!(row1_sub0, Some((0, 1_008_837, 1_008_838)));
}

#[test]
fn retail_enpc_appearance_human_demihuman_monster() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");

    // 1. Human: Hyur Highlander Male (1008837), Au Ra Male (1013117), Hyur Female w/ spectacles (1018663)
    let hyur_m = resolve_enpc_appearance(&mut assets, 1_008_837).expect("1008837");
    assert!(matches!(
        hyur_m.kind,
        EnpcModelKind::Human {
            skeleton_id: 301,
            ..
        }
    ));
    assert!(hyur_m.equipment.body.is_some());

    let aura_m = resolve_enpc_appearance(&mut assets, 1_013_117).expect("1013117");
    assert!(matches!(
        aura_m.kind,
        EnpcModelKind::Human {
            skeleton_id: 1301,
            ..
        }
    ));

    let specs_f = resolve_enpc_appearance(&mut assets, 1_018_663).expect("1018663");
    assert!(matches!(
        specs_f.kind,
        EnpcModelKind::Human {
            skeleton_id: 201,
            ..
        }
    ));
    assert_eq!(specs_f.equipment.head.map(|h| h.model_id), Some(5012));

    let fast = assets.fast_sqpack();
    let mut pool = fast.new_reader_pool();
    let specs_f_fast = resolve_enpc_appearance_fast(&fast, &mut pool, 1_018_663).expect("fast");
    assert_eq!(specs_f_fast, specs_f);

    // 2. Demihuman: Ananta (1025043 -> d1029), Kojin weapon suppressed (1027015 -> d1028), Loporrit Scale=0.85 (1045258 -> d1052)
    let ananta = resolve_enpc_appearance(&mut assets, 1_025_043).expect("1025043");
    assert_eq!(
        ananta.kind,
        EnpcModelKind::Demihuman {
            model_id: 1029,
            base_id: 1,
            variant_id: 1,
        }
    );

    let kojin = resolve_enpc_appearance(&mut assets, 1_027_015).expect("1027015");
    assert_eq!(
        kojin.kind,
        EnpcModelKind::Demihuman {
            model_id: 1028,
            base_id: 1,
            variant_id: 1,
        }
    );
    assert_eq!(
        kojin.main_hand, None,
        "Kojin 1027015 must suppress inherited NpcEquip weapon via 0xFFFF_FFFF"
    );

    let loporrit = resolve_enpc_appearance(&mut assets, 1_045_258).expect("1045258");
    assert_eq!(
        loporrit.kind,
        EnpcModelKind::Demihuman {
            model_id: 1052,
            base_id: 1,
            variant_id: 1,
        }
    );
    assert!((loporrit.scale - 0.85).abs() < 1e-5);

    // 3. Monster: Allagan Node (1025039), Namazu (1025717 m0405 & 1026169 m0494), Felyne (1056020 v1 & 1056024 v2)
    let allagan = resolve_enpc_appearance(&mut assets, 1_025_039).expect("1025039");
    assert!(matches!(
        allagan.kind,
        EnpcModelKind::Monster { model_id: 278, .. }
    ));

    let namazu = resolve_enpc_appearance(&mut assets, 1_025_717).expect("1025717");
    assert_eq!(
        namazu.kind,
        EnpcModelKind::Monster {
            model_id: 405,
            base_id: 1,
            variant_id: 1,
        }
    );

    let festive_namazu = resolve_enpc_appearance(&mut assets, 1_026_169).expect("1026169");
    assert_eq!(
        festive_namazu.kind,
        EnpcModelKind::Monster {
            model_id: 494,
            base_id: 2,
            variant_id: 1,
        }
    );

    let felyne_brown = resolve_enpc_appearance(&mut assets, 1_056_020).expect("1056020");
    assert_eq!(
        felyne_brown.kind,
        EnpcModelKind::Monster {
            model_id: 966,
            base_id: 2,
            variant_id: 1,
        }
    );

    let felyne_white = resolve_enpc_appearance(&mut assets, 1_056_024).expect("1056024");
    assert_eq!(
        felyne_white.kind,
        EnpcModelKind::Monster {
            model_id: 966,
            base_id: 2,
            variant_id: 2,
        }
    );
}
