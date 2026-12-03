use crate::assets::GameAssets;
use crate::assets::chara::paths::{
    EquipSlot, demihuman_equip_imc, demihuman_equip_mdl, demihuman_equip_mtrl_dir, demihuman_sklb,
    monster_body_imc, monster_body_mdl, monster_body_mtrl_dir, monster_sklb,
};
use crate::character::spec::{
    CharacterAppearanceSpec, DemihumanAppearanceSpec, MonsterAppearanceSpec,
};

use super::tables::read_imc_entry;
use super::{AssembledCharacterPlan, AssembledPartPlan, PartSlotKind};

pub(super) fn assemble_demihuman(
    assets: &mut GameAssets,
    spec: &DemihumanAppearanceSpec,
) -> AssembledCharacterPlan {
    let base_scale = CharacterAppearanceSpec::Demihuman(spec.clone()).effective_scale();
    let slots = [
        (EquipSlot::Met, spec.equipment.head),
        (EquipSlot::Top, spec.equipment.body),
        (EquipSlot::Glv, spec.equipment.hands),
        (EquipSlot::Dwn, spec.equipment.legs),
        (EquipSlot::Sho, spec.equipment.feet),
    ];
    let mut parts = Vec::with_capacity(5);
    for (slot, eq) in slots {
        let equip_id = if eq.model_id != 0 {
            eq.model_id
        } else {
            spec.base_id.max(1)
        };
        let variant = if eq.variant != 0 {
            u16::from(eq.variant)
        } else {
            spec.variant_id
        };
        let mdl_path = demihuman_equip_mdl(spec.model_id, equip_id, slot);
        if assets.exists(&mdl_path) {
            let imc_path = demihuman_equip_imc(spec.model_id, equip_id);
            let (mat_id, attr_mask) =
                read_imc_entry(assets, &imc_path, variant, slot.imc_part_slot());
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::DemihumanEquip(slot),
                mdl_path,
                material_dir: demihuman_equip_mtrl_dir(spec.model_id, equip_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                hidden_attrs: Vec::new(),
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
                source_race_code: None,
                mat_race_override: None,
            });
        }
    }
    AssembledCharacterPlan {
        race_code: 0,
        body_id: spec.base_id.max(1),
        customize: [0; 26],
        effective_scale: base_scale,
        base_sklb_path: demihuman_sklb(spec.model_id),
        extra_sklb_paths: Vec::new(),
        parts,
    }
}

pub(super) fn assemble_monster(
    assets: &mut GameAssets,
    spec: &MonsterAppearanceSpec,
) -> AssembledCharacterPlan {
    let base_scale = CharacterAppearanceSpec::Monster(*spec).effective_scale();
    let body_id = spec.base_id.max(1);
    let primary_sklb = monster_sklb(spec.model_id, body_id);
    let base_sklb_path = if assets.exists(&primary_sklb) {
        primary_sklb
    } else {
        monster_sklb(spec.model_id, 1)
    };
    let mut parts = Vec::with_capacity(1);
    let mdl_path = monster_body_mdl(spec.model_id, body_id);
    if assets.exists(&mdl_path) {
        let imc_path = monster_body_imc(spec.model_id, body_id);
        let (mat_id, attr_mask) = read_imc_entry(assets, &imc_path, spec.variant_id, 0);
        parts.push(AssembledPartPlan {
            slot: PartSlotKind::MonsterBody,
            mdl_path,
            material_dir: monster_body_mtrl_dir(spec.model_id, body_id, mat_id),
            material_id: mat_id,
            attribute_mask: attr_mask,
            hidden_attrs: Vec::new(),
            stain0: 0,
            stain1: 0,
            face_mtrl_id_override: None,
            source_race_code: None,
            mat_race_override: None,
        });
    }
    AssembledCharacterPlan {
        race_code: 0,
        body_id,
        customize: [0; 26],
        effective_scale: base_scale,
        base_sklb_path,
        extra_sklb_paths: Vec::new(),
        parts,
    }
}
