use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::eqp::{EqpEquippedSets, MergedEqpFlags};
use crate::assets::chara::excel::read_glasses_equip_slot;
use crate::assets::chara::paths::{
    AccessorySlot, EquipSlot, EstKind, human_acc_imc, human_acc_mdl, human_acc_mtrl_dir,
    human_base_sklb, human_body_mdl, human_body_mtrl_dir, human_equip_imc, human_equip_mdl,
    human_equip_mtrl_dir, human_face_mdl, human_face_mtrl_dir, human_hair_mdl, human_hair_mtrl_dir,
    human_has_tail, human_has_zear, human_race_code, human_skin_race_code, human_tail_mdl,
    human_zear_mdl, resolve_face_ids,
};
use crate::character::spec::{CharacterAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec};

use super::enpc_adapter::convert_enpc_equip_slot;
use super::tables::{
    CharaAssemblyTables, read_imc_entry, resolve_race_with_eqdp, try_push_extra_sklb,
};
use super::{AssembledCharacterPlan, AssembledPartPlan, ExtraSkeletonRef, PartSlotKind};

fn resolve_human_race_code(spec: &HumanAppearanceSpec) -> u16 {
    if spec.skeleton_id != 0 {
        spec.skeleton_id
    } else {
        let c = &spec.customize;
        human_race_code(c[0], c[4], c[1], c[2].max(1))
    }
}

fn human_equip_slot_spec(spec: &HumanAppearanceSpec, slot: EquipSlot) -> EquipmentSlotSpec {
    match slot {
        EquipSlot::Met => spec.equipment.head,
        EquipSlot::Top => spec.equipment.body,
        EquipSlot::Glv => spec.equipment.hands,
        EquipSlot::Dwn => spec.equipment.legs,
        EquipSlot::Sho => spec.equipment.feet,
    }
}

fn human_acc_slot_spec(spec: &HumanAppearanceSpec, slot: AccessorySlot) -> EquipmentSlotSpec {
    match slot {
        AccessorySlot::Ear => spec.equipment.ears,
        AccessorySlot::Nek => spec.equipment.neck,
        AccessorySlot::Wrs => spec.equipment.wrists,
        AccessorySlot::Rir => spec.equipment.right_ring,
        AccessorySlot::Ril => spec.equipment.left_ring,
    }
}

fn probe_equip_mdl(
    assets: &mut GameAssets,
    target_race: u16,
    eqdp_model_race: u16,
    model_id: u16,
    slot: EquipSlot,
) -> Option<(u16, String)> {
    for candidate_race in [eqdp_model_race, target_race, 101] {
        let path = human_equip_mdl(candidate_race, model_id, slot);
        if assets.exists(&path) {
            return Some((candidate_race, path));
        }
    }
    None
}

fn probe_acc_mdl(
    assets: &mut GameAssets,
    target_race: u16,
    eqdp_model_race: u16,
    model_id: u16,
    slot: AccessorySlot,
) -> Option<(u16, String)> {
    for candidate_race in [eqdp_model_race, target_race, 101] {
        let path = human_acc_mdl(candidate_race, model_id, slot);
        if assets.exists(&path) {
            return Some((candidate_race, path));
        }
    }
    None
}

struct HumanEquipPushOut<'a> {
    extra_sklbs: &'a mut Vec<ExtraSkeletonRef>,
    parts: &'a mut Vec<AssembledPartPlan>,
}

fn push_human_equip_part(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    race_code: u16,
    slot: EquipSlot,
    eq: EquipmentSlotSpec,
    merged_eqp: MergedEqpFlags,
    out: &mut HumanEquipPushOut<'_>,
) {
    let mut hidden_attrs: Vec<String> = merged_eqp
        .hidden_attributes_for_slot(slot)
        .into_iter()
        .map(str::to_string)
        .collect();
    hidden_attrs.sort();

    if !eq.is_empty() {
        let (eqdp_model_race, eqdp_mat_race) = resolve_race_with_eqdp(
            assets,
            tables,
            race_code,
            slot.imc_part_slot(),
            eq.model_id,
            false,
        );
        if let Some((resolved_race, mdl_path)) =
            probe_equip_mdl(assets, race_code, eqdp_model_race, eq.model_id, slot)
        {
            let imc_path = human_equip_imc(eq.model_id);
            let (mat_id, attr_mask) = read_imc_entry(
                assets,
                &imc_path,
                u16::from(eq.variant),
                slot.imc_part_slot(),
            );
            let fallback_race = (resolved_race != race_code).then_some(resolved_race);
            if slot == EquipSlot::Met {
                try_push_extra_sklb(
                    assets,
                    tables,
                    race_code,
                    fallback_race,
                    EstKind::Met,
                    eq.model_id,
                    out.extra_sklbs,
                );
            } else if slot == EquipSlot::Top {
                try_push_extra_sklb(
                    assets,
                    tables,
                    race_code,
                    fallback_race,
                    EstKind::Top,
                    eq.model_id,
                    out.extra_sklbs,
                );
            }
            out.parts.push(AssembledPartPlan {
                slot: PartSlotKind::BodyOrEquip(slot),
                mdl_path,
                material_dir: human_equip_mtrl_dir(eq.model_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                hidden_attrs,
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
                source_race_code: fallback_race,
                mat_race_override: (eqdp_mat_race != resolved_race).then_some(eqdp_mat_race),
            });
            return;
        }
    }

    if slot != EquipSlot::Met {
        let body_mdl = human_body_mdl(race_code, 1, slot);
        if assets.exists(&body_mdl) {
            out.parts.push(AssembledPartPlan {
                slot: PartSlotKind::BodyOrEquip(slot),
                mdl_path: body_mdl,
                material_dir: human_body_mtrl_dir(human_skin_race_code(race_code), 1),
                material_id: 1,
                attribute_mask: 0x03FF,
                hidden_attrs,
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
                source_race_code: None,
                mat_race_override: None,
            });
        }
    }
}

fn push_human_glasses(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    race_code: u16,
    glasses_ids: [u16; 2],
    parts: &mut Vec<AssembledPartPlan>,
) {
    for &gid in &glasses_ids {
        let Some(eq) =
            read_glasses_equip_slot(assets, gid).map(|s| convert_enpc_equip_slot(Some(s)))
        else {
            continue;
        };
        let (eqdp_model_race, eqdp_mat_race) = resolve_race_with_eqdp(
            assets,
            tables,
            race_code,
            EquipSlot::Met.imc_part_slot(),
            eq.model_id,
            false,
        );
        if let Some((resolved_race, mdl_path)) = probe_equip_mdl(
            assets,
            race_code,
            eqdp_model_race,
            eq.model_id,
            EquipSlot::Met,
        ) {
            let imc_path = human_equip_imc(eq.model_id);
            let (mat_id, attr_mask) = read_imc_entry(
                assets,
                &imc_path,
                u16::from(eq.variant),
                EquipSlot::Met.imc_part_slot(),
            );
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::Glasses,
                mdl_path,
                material_dir: human_equip_mtrl_dir(eq.model_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                hidden_attrs: Vec::new(),
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
                source_race_code: (resolved_race != race_code).then_some(resolved_race),
                mat_race_override: (eqdp_mat_race != resolved_race).then_some(eqdp_mat_race),
            });
        }
    }
}

fn resolve_human_tail_or_zear_path(
    assets: &mut GameAssets,
    race_code: u16,
    cust: [u8; 26],
    merged_eqp: MergedEqpFlags,
) -> Option<AssembledPartPlan> {
    let tail_or_ear_id = u16::from(cust[0x16]).max(1);
    if human_has_tail(race_code) && !merged_eqp.is_tail_hidden() {
        let is_xaela = cust[0x04] == 12 && matches!(race_code, 1301 | 1304 | 1401 | 1404);
        let tail_mdl_id = if is_xaela && (101..=104).contains(&tail_or_ear_id) {
            tail_or_ear_id - 100
        } else {
            tail_or_ear_id
        };
        let tail_mtrl_id = if is_xaela && (1..=4).contains(&tail_mdl_id) {
            tail_mdl_id + 100
        } else {
            tail_mdl_id
        };
        let tail_mdl = human_tail_mdl(race_code, tail_mdl_id);
        if assets.exists(&tail_mdl) {
            return Some(AssembledPartPlan {
                slot: PartSlotKind::Tail,
                mdl_path: tail_mdl,
                material_dir: format!(
                    "chara/human/c{race_code:04}/obj/tail/t{tail_mtrl_id:04}/material/v0001"
                ),
                material_id: 1,
                attribute_mask: 0x03FF,
                hidden_attrs: Vec::new(),
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: (tail_mtrl_id != tail_mdl_id).then_some(tail_mtrl_id),
                source_race_code: None,
                mat_race_override: None,
            });
        }
    } else if human_has_zear(race_code) && !merged_eqp.is_zear_hidden() {
        let zear_mdl = human_zear_mdl(race_code, tail_or_ear_id);
        if assets.exists(&zear_mdl) {
            return Some(AssembledPartPlan {
                slot: PartSlotKind::Zear,
                mdl_path: zear_mdl,
                material_dir: format!(
                    "chara/human/c{race_code:04}/obj/zear/z{tail_or_ear_id:04}/material/v0001"
                ),
                material_id: 1,
                attribute_mask: 0x03FF,
                hidden_attrs: Vec::new(),
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
                source_race_code: None,
                mat_race_override: None,
            });
        }
    }
    None
}

fn push_human_head_and_racial_parts(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    race_code: u16,
    cust: [u8; 26],
    merged_eqp: MergedEqpFlags,
    extra_sklb_paths: &mut Vec<ExtraSkeletonRef>,
    parts: &mut Vec<AssembledPartPlan>,
) {
    // 1. Face (+ Highlander +100 / Au Ra Xaela split MDL vs MTRL + headwear ear/horn hiding)
    let raw_face = cust[0x05].max(1);
    let (mdl_face, mtrl_face) = resolve_face_ids(cust[0x04], raw_face);
    try_push_extra_sklb(
        assets,
        tables,
        race_code,
        None,
        EstKind::Face,
        mdl_face,
        extra_sklb_paths,
    );
    let face_mdl = human_face_mdl(race_code, mdl_face);
    if assets.exists(&face_mdl) {
        let mut face_hidden = Vec::new();
        if merged_eqp.is_ear_hidden() {
            face_hidden.push("atr_mim".to_string());
        }
        if merged_eqp.is_zear_hidden() {
            face_hidden.push("atr_top".to_string());
        }
        if merged_eqp.is_horn_hidden() {
            face_hidden.push("atr_hrn".to_string());
        }
        parts.push(AssembledPartPlan {
            slot: PartSlotKind::Face,
            mdl_path: face_mdl,
            material_dir: human_face_mtrl_dir(race_code, mtrl_face),
            material_id: 1,
            // Customize[0x0C] bits 0..6 toggle optional face features (`atr_fv_a..g`).
            attribute_mask: u16::from(cust[0x0C] & 0x7F),
            hidden_attrs: face_hidden,
            stain0: 0,
            stain1: 0,
            face_mtrl_id_override: (mdl_face != mtrl_face).then_some(mtrl_face),
            source_race_code: None,
            mat_race_override: None,
        });
    }

    // 2. Hair (respects EQP full-hair hide and `atr_kam`/`atr_bak`/`atr_mim`/`atr_top`/`atr_hrn`)
    if !merged_eqp.is_hair_hidden() {
        let hair_id = u16::from(cust[0x06]).max(1);
        try_push_extra_sklb(
            assets,
            tables,
            race_code,
            None,
            EstKind::Hair,
            hair_id,
            extra_sklb_paths,
        );
        let hair_mdl = human_hair_mdl(race_code, hair_id);
        if assets.exists(&hair_mdl) {
            let mut hair_hidden: Vec<String> = merged_eqp
                .hidden_hair_attributes()
                .into_iter()
                .map(str::to_string)
                .collect();
            hair_hidden.sort();
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::Hair,
                mdl_path: hair_mdl,
                material_dir: human_hair_mtrl_dir(race_code, hair_id),
                material_id: 1,
                attribute_mask: 0x03FF,
                hidden_attrs: hair_hidden,
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
                source_race_code: None,
                mat_race_override: None,
            });
        }
    }

    // 3. Racial tail / Viera ears (respects EQP tail/zear hide)
    if let Some(racial_part) = resolve_human_tail_or_zear_path(assets, race_code, cust, merged_eqp)
    {
        parts.push(racial_part);
    }
}

pub(super) fn assemble_human(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    cmp: Option<&HumanCmp>,
    spec: &HumanAppearanceSpec,
) -> AssembledCharacterPlan {
    let race_code = resolve_human_race_code(spec);
    let cust = spec.customize;
    let base_scale = CharacterAppearanceSpec::Human(spec.clone()).effective_scale();
    let height_mul = cmp.map_or(1.0, |c| {
        c.height_scale(cust[0x04].max(1), cust[0x01], cust[0x02].max(1), cust[0x03])
    });

    let eqp_sets = EqpEquippedSets {
        met: if spec.hat_hidden {
            0
        } else {
            spec.equipment.head.model_id
        },
        top: spec.equipment.body.model_id,
        glv: spec.equipment.hands.model_id,
        dwn: spec.equipment.legs.model_id,
        sho: spec.equipment.feet.model_id,
    };
    let merged_eqp = tables
        .eqp
        .as_ref()
        .map_or_else(MergedEqpFlags::default, |eqp| {
            eqp.merge_equipped(eqp_sets, spec.hat_hidden)
        });

    let mut extra_sklb_paths = Vec::new();
    let mut parts = Vec::with_capacity(14);

    push_human_head_and_racial_parts(
        assets,
        tables,
        race_code,
        cust,
        merged_eqp,
        &mut extra_sklb_paths,
        &mut parts,
    );

    // 4. Armor slots (met, top, glv, dwn, sho) with EQP slot-hiding + EQDP/PBD fallback
    for slot in [
        EquipSlot::Met,
        EquipSlot::Top,
        EquipSlot::Glv,
        EquipSlot::Dwn,
        EquipSlot::Sho,
    ] {
        if (slot == EquipSlot::Met && spec.hat_hidden) || merged_eqp.is_slot_hidden(slot) {
            continue;
        }
        let eq = human_equip_slot_spec(spec, slot);
        let mut push_out = HumanEquipPushOut {
            extra_sklbs: &mut extra_sklb_paths,
            parts: &mut parts,
        };
        push_human_equip_part(
            assets,
            tables,
            race_code,
            slot,
            eq,
            merged_eqp,
            &mut push_out,
        );
    }

    // 5. Dawntrail 7.0+ facewear / glasses
    push_human_glasses(assets, tables, race_code, spec.glasses, &mut parts);

    // 6. Accessory slots (ear, nek, wrs, rir, ril) with EQDP/PBD fallback
    for slot in [
        AccessorySlot::Ear,
        AccessorySlot::Nek,
        AccessorySlot::Wrs,
        AccessorySlot::Rir,
        AccessorySlot::Ril,
    ] {
        let eq = human_acc_slot_spec(spec, slot);
        if eq.is_empty() {
            continue;
        }
        let (eqdp_model_race, eqdp_mat_race) = resolve_race_with_eqdp(
            assets,
            tables,
            race_code,
            slot.imc_part_slot(),
            eq.model_id,
            true,
        );
        if let Some((resolved_race, mdl_path)) =
            probe_acc_mdl(assets, race_code, eqdp_model_race, eq.model_id, slot)
        {
            let imc_path = human_acc_imc(eq.model_id);
            let (mat_id, attr_mask) = read_imc_entry(
                assets,
                &imc_path,
                u16::from(eq.variant),
                slot.imc_part_slot(),
            );
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::Accessory(slot),
                mdl_path,
                material_dir: human_acc_mtrl_dir(eq.model_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                hidden_attrs: Vec::new(),
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
                source_race_code: (resolved_race != race_code).then_some(resolved_race),
                mat_race_override: (eqdp_mat_race != resolved_race).then_some(eqdp_mat_race),
            });
        }
    }

    let body_id = if cust[0x04] == 12 && matches!(race_code, 1301 | 1304 | 1401 | 1404) {
        101
    } else {
        1
    };

    AssembledCharacterPlan {
        race_code,
        body_id,
        customize: cust,
        effective_scale: base_scale * height_mul,
        base_sklb_path: human_base_sklb(race_code),
        extra_sklb_paths,
        parts,
    }
}
