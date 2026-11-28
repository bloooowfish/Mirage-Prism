//! Pure multi-part character assembly planner (`CharacterAppearanceSpec` -> `AssembledCharacterPlan`).
//! Consumes `assets::chara` tables (`.est`, `.imc`, `human.cmp`) with zero D3D11/Win32/app imports.

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::est::EstFile;
use crate::assets::chara::imc::ImcFile;
use crate::assets::chara::paths::{
    AccessorySlot, EquipSlot, EstKind, demihuman_equip_imc, demihuman_equip_mdl,
    demihuman_equip_mtrl_dir, demihuman_sklb, human_acc_imc, human_acc_mdl, human_acc_mtrl_dir,
    human_base_sklb, human_body_mdl, human_body_mtrl_dir, human_equip_imc, human_equip_mdl,
    human_equip_mtrl_dir, human_extra_sklb, human_face_mdl, human_face_mtrl_dir, human_hair_mdl,
    human_hair_mtrl_dir, human_has_tail, human_has_zear, human_race_code, human_tail_mdl,
    human_zear_mdl, monster_body_imc, monster_body_mdl, monster_body_mtrl_dir, monster_sklb,
    resolve_face_ids, resolve_mdl_material_path,
};
use crate::scene::character::spec::{
    CharacterAppearanceSpec, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
    MonsterAppearanceSpec,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PartSlotKind {
    Face,
    Hair,
    BodyOrEquip(EquipSlot),
    Accessory(AccessorySlot),
    Tail,
    Zear,
    DemihumanEquip(EquipSlot),
    MonsterBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraSkeletonRef {
    pub kind: EstKind,
    pub sklb_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssembledPartPlan {
    pub slot: PartSlotKind,
    pub mdl_path: String,
    pub material_dir: String,
    pub material_id: u8,
    pub attribute_mask: u16,
    pub stain0: u8,
    pub stain1: u8,
    pub face_mtrl_id_override: Option<u16>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssembledCharacterPlan {
    pub race_code: u16,
    pub body_id: u16,
    pub customize: [u8; 26],
    pub effective_scale: f32,
    pub base_sklb_path: String,
    pub extra_sklb_paths: Vec<ExtraSkeletonRef>,
    pub parts: Vec<AssembledPartPlan>,
}

/// Cached read-only character assembly tables loaded lazily from SqPack.
#[derive(Clone, Debug, Default)]
pub struct CharaAssemblyTables {
    pub face_est: Option<EstFile>,
    pub hair_est: Option<EstFile>,
    pub met_est: Option<EstFile>,
    pub top_est: Option<EstFile>,
}

impl CharaAssemblyTables {
    pub fn load(assets: &mut GameAssets) -> Self {
        let load_est = |assets: &mut GameAssets, kind: EstKind| -> Option<EstFile> {
            let bytes = assets.try_read_bytes(kind.path())?;
            EstFile::parse(&bytes).ok()
        };
        Self {
            face_est: load_est(assets, EstKind::Face),
            hair_est: load_est(assets, EstKind::Hair),
            met_est: load_est(assets, EstKind::Met),
            top_est: load_est(assets, EstKind::Top),
        }
    }

    pub fn lookup_extra(&self, kind: EstKind, race_code: u16, set_id: u16) -> Option<u16> {
        let table = match kind {
            EstKind::Face => self.face_est.as_ref(),
            EstKind::Hair => self.hair_est.as_ref(),
            EstKind::Met => self.met_est.as_ref(),
            EstKind::Top => self.top_est.as_ref(),
        };
        table?.lookup(race_code, set_id)
    }
}

/// Resolves all material paths declared inside a part `.mdl` using verified Global 7.58
/// shared skin, cross-race hair, and Au Ra Xaela split-face routing rules.
#[must_use]
pub fn resolve_part_material_paths(
    plan: &AssembledCharacterPlan,
    part: &AssembledPartPlan,
    raw_material_names: &[String],
) -> Vec<String> {
    raw_material_names
        .iter()
        .map(|raw| {
            resolve_mdl_material_path(
                raw,
                plan.race_code,
                plan.body_id,
                &part.material_dir,
                part.face_mtrl_id_override,
            )
        })
        .collect()
}

fn read_imc_entry(
    assets: &mut GameAssets,
    imc_path: &str,
    variant: u16,
    part_slot: u8,
) -> (u8, u16) {
    let Some(bytes) = assets.try_read_bytes(imc_path) else {
        return (1, 0x03FF);
    };
    let Ok(imc) = ImcFile::parse(&bytes) else {
        return (1, 0x03FF);
    };
    imc.entry(variant, part_slot).map_or((1, 0x03FF), |e| {
        (e.effective_material_id(), e.attribute_mask)
    })
}

fn try_push_extra_sklb(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    race_code: u16,
    kind: EstKind,
    set_id: u16,
    out: &mut Vec<ExtraSkeletonRef>,
) {
    let candidate_id = tables
        .lookup_extra(kind, race_code, set_id)
        .unwrap_or(set_id);
    if candidate_id == 0 {
        return;
    }
    let path = human_extra_sklb(race_code, kind, candidate_id);
    if assets.try_read_bytes(&path).is_some()
        && !out.iter().any(|existing| existing.sklb_path == path)
    {
        out.push(ExtraSkeletonRef {
            kind,
            sklb_path: path,
        });
    }
}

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

fn push_human_equip_part(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    race_code: u16,
    slot: EquipSlot,
    eq: EquipmentSlotSpec,
    extra_sklbs: &mut Vec<ExtraSkeletonRef>,
    parts: &mut Vec<AssembledPartPlan>,
) {
    if !eq.is_empty() {
        let mdl_path = human_equip_mdl(race_code, eq.model_id, slot);
        if assets.try_read_bytes(&mdl_path).is_some() {
            let imc_path = human_equip_imc(eq.model_id);
            let (mat_id, attr_mask) = read_imc_entry(
                assets,
                &imc_path,
                u16::from(eq.variant),
                slot.imc_part_slot(),
            );
            if slot == EquipSlot::Met {
                try_push_extra_sklb(
                    assets,
                    tables,
                    race_code,
                    EstKind::Met,
                    eq.model_id,
                    extra_sklbs,
                );
            } else if slot == EquipSlot::Top {
                try_push_extra_sklb(
                    assets,
                    tables,
                    race_code,
                    EstKind::Top,
                    eq.model_id,
                    extra_sklbs,
                );
            }
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::BodyOrEquip(slot),
                mdl_path,
                material_dir: human_equip_mtrl_dir(eq.model_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
            });
            return;
        }
    }

    if slot != EquipSlot::Met {
        let body_mdl = human_body_mdl(race_code, 1, slot);
        if assets.try_read_bytes(&body_mdl).is_some() {
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::BodyOrEquip(slot),
                mdl_path: body_mdl,
                material_dir: human_body_mtrl_dir(race_code, 1),
                material_id: 1,
                attribute_mask: 0x03FF,
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
            });
        }
    }
}

fn assemble_human(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    cmp: Option<&HumanCmp>,
    spec: &HumanAppearanceSpec,
) -> AssembledCharacterPlan {
    let race_code = resolve_human_race_code(spec);
    let cust = spec.customize;
    let base_scale = CharacterAppearanceSpec::Human(spec.clone()).effective_scale();
    let height_mul = cmp.map_or(1.0, |c| {
        c.height_scale(cust[0x04].max(1), cust[0x01], cust[0x02].max(1), cust[0x03])
    });

    let mut extra_sklb_paths = Vec::new();
    let mut parts = Vec::with_capacity(12);

    // 1. Face (+ Highlander +100 / Au Ra Xaela split MDL vs MTRL)
    let raw_face = cust[0x05].max(1);
    let (mdl_face, mtrl_face) = resolve_face_ids(cust[0x04], raw_face);
    try_push_extra_sklb(
        assets,
        tables,
        race_code,
        EstKind::Face,
        mdl_face,
        &mut extra_sklb_paths,
    );
    let face_mdl = human_face_mdl(race_code, mdl_face);
    if assets.try_read_bytes(&face_mdl).is_some() {
        parts.push(AssembledPartPlan {
            slot: PartSlotKind::Face,
            mdl_path: face_mdl,
            material_dir: human_face_mtrl_dir(race_code, mtrl_face),
            material_id: 1,
            // Customize[0x0C] bits 0..6 toggle optional face features (`atr_fv_a..g`).
            attribute_mask: u16::from(cust[0x0C] & 0x7F),
            stain0: 0,
            stain1: 0,
            face_mtrl_id_override: (mdl_face != mtrl_face).then_some(mtrl_face),
        });
    }

    // 2. Hair
    let hair_id = u16::from(cust[0x06]).max(1);
    try_push_extra_sklb(
        assets,
        tables,
        race_code,
        EstKind::Hair,
        hair_id,
        &mut extra_sklb_paths,
    );
    let hair_mdl = human_hair_mdl(race_code, hair_id);
    if assets.try_read_bytes(&hair_mdl).is_some() {
        parts.push(AssembledPartPlan {
            slot: PartSlotKind::Hair,
            mdl_path: hair_mdl,
            material_dir: human_hair_mtrl_dir(race_code, hair_id),
            material_id: 1,
            attribute_mask: 0x03FF,
            stain0: 0,
            stain1: 0,
            face_mtrl_id_override: None,
        });
    }

    // 3. Racial tail / Viera ears
    let tail_or_ear_id = u16::from(cust[0x16]).max(1);
    if human_has_tail(race_code) {
        let tail_mdl = human_tail_mdl(race_code, tail_or_ear_id);
        if assets.try_read_bytes(&tail_mdl).is_some() {
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::Tail,
                mdl_path: tail_mdl,
                material_dir: format!(
                    "chara/human/c{race_code:04}/obj/tail/t{tail_or_ear_id:04}/material/v0001"
                ),
                material_id: 1,
                attribute_mask: 0x03FF,
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
            });
        }
    } else if human_has_zear(race_code) {
        let zear_mdl = human_zear_mdl(race_code, tail_or_ear_id);
        if assets.try_read_bytes(&zear_mdl).is_some() {
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::Zear,
                mdl_path: zear_mdl,
                material_dir: format!(
                    "chara/human/c{race_code:04}/obj/zear/z{tail_or_ear_id:04}/material/v0001"
                ),
                material_id: 1,
                attribute_mask: 0x03FF,
                stain0: 0,
                stain1: 0,
                face_mtrl_id_override: None,
            });
        }
    }

    // 4. Armor slots (met, top, glv, dwn, sho)
    for slot in [
        EquipSlot::Met,
        EquipSlot::Top,
        EquipSlot::Glv,
        EquipSlot::Dwn,
        EquipSlot::Sho,
    ] {
        if slot == EquipSlot::Met && spec.hat_hidden {
            continue;
        }
        let eq = human_equip_slot_spec(spec, slot);
        push_human_equip_part(
            assets,
            tables,
            race_code,
            slot,
            eq,
            &mut extra_sklb_paths,
            &mut parts,
        );
    }

    // 5. Accessory slots (ear, nek, wrs, rir, ril)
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
        let mdl_path = human_acc_mdl(race_code, eq.model_id, slot);
        if assets.try_read_bytes(&mdl_path).is_some() {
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
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
            });
        }
    }

    AssembledCharacterPlan {
        race_code,
        body_id: 1,
        customize: cust,
        effective_scale: base_scale * height_mul,
        base_sklb_path: human_base_sklb(race_code),
        extra_sklb_paths,
        parts,
    }
}

fn assemble_demihuman(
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
        if assets.try_read_bytes(&mdl_path).is_some() {
            let imc_path = demihuman_equip_imc(spec.model_id, equip_id);
            let (mat_id, attr_mask) =
                read_imc_entry(assets, &imc_path, variant, slot.imc_part_slot());
            parts.push(AssembledPartPlan {
                slot: PartSlotKind::DemihumanEquip(slot),
                mdl_path,
                material_dir: demihuman_equip_mtrl_dir(spec.model_id, equip_id, mat_id),
                material_id: mat_id,
                attribute_mask: attr_mask,
                stain0: eq.stain0,
                stain1: eq.stain1,
                face_mtrl_id_override: None,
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

fn assemble_monster(
    assets: &mut GameAssets,
    spec: &MonsterAppearanceSpec,
) -> AssembledCharacterPlan {
    let base_scale = CharacterAppearanceSpec::Monster(*spec).effective_scale();
    let body_id = spec.base_id.max(1);
    let primary_sklb = monster_sklb(spec.model_id, body_id);
    let base_sklb_path = if assets.try_read_bytes(&primary_sklb).is_some() {
        primary_sklb
    } else {
        monster_sklb(spec.model_id, 1)
    };
    let mut parts = Vec::with_capacity(1);
    let mdl_path = monster_body_mdl(spec.model_id, body_id);
    if assets.try_read_bytes(&mdl_path).is_some() {
        let imc_path = monster_body_imc(spec.model_id, body_id);
        let (mat_id, attr_mask) = read_imc_entry(assets, &imc_path, spec.variant_id, 0);
        parts.push(AssembledPartPlan {
            slot: PartSlotKind::MonsterBody,
            mdl_path,
            material_dir: monster_body_mtrl_dir(spec.model_id, body_id, mat_id),
            material_id: mat_id,
            attribute_mask: attr_mask,
            stain0: 0,
            stain1: 0,
            face_mtrl_id_override: None,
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

/// Assembles any `CharacterAppearanceSpec` into concrete Global 7.58 `.sklb`, `.mdl`, and material
/// directories ready for GPU material & rig preparation.
pub fn assemble_character(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    cmp: Option<&HumanCmp>,
    spec: &CharacterAppearanceSpec,
) -> Result<AssembledCharacterPlan> {
    let plan = match spec {
        CharacterAppearanceSpec::Human(h) => assemble_human(assets, tables, cmp, h),
        CharacterAppearanceSpec::Demihuman(d) => assemble_demihuman(assets, d),
        CharacterAppearanceSpec::Monster(m) => assemble_monster(assets, m),
    };
    if plan.parts.is_empty() {
        anyhow::bail!(
            "Assembled character produced 0 loadable parts (base skeleton: {})",
            plan.base_sklb_path
        );
    }
    let _ = assets
        .try_read_bytes(&plan.base_sklb_path)
        .with_context(|| format!("Missing base skeleton {}", plan.base_sklb_path))?;
    Ok(plan)
}
