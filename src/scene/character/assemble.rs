//! Pure multi-part character assembly planner (`CharacterAppearanceSpec` -> `AssembledCharacterPlan`).
//! Consumes `assets::chara` tables (`.est`, `.eqp`, `.eqdp`, `.pbd`, `.imc`, `human.cmp`, `ENpcBase`)
//! with zero D3D11/Win32/app imports.

use std::collections::HashMap;

use anyhow::{Context, Result};

use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::eqdp::{EqdpFile, EqdpSlotFlags, eqdp_path, resolve_slot_race};
use crate::assets::chara::eqp::{EQP_PATH, EqpEquippedSets, EqpFile, MergedEqpFlags};
use crate::assets::chara::est::EstFile;
use crate::assets::chara::excel::{
    EnpcEquipSlot, EnpcEquipmentSet, EnpcModelKind, EnpcWeaponSlot, ResolvedEnpcAppearance,
    resolve_enpc_appearance,
};
use crate::assets::chara::imc::ImcFile;
use crate::assets::chara::paths::{
    AccessorySlot, EquipSlot, EstKind, demihuman_equip_imc, demihuman_equip_mdl,
    demihuman_equip_mtrl_dir, demihuman_sklb, human_acc_imc, human_acc_mdl, human_acc_mtrl_dir,
    human_base_sklb, human_body_mdl, human_body_mtrl_dir, human_equip_imc, human_equip_mdl,
    human_equip_mtrl_dir, human_extra_sklb, human_face_mdl, human_face_mtrl_dir, human_hair_mdl,
    human_hair_mtrl_dir, human_has_tail, human_has_zear, human_race_code, human_skin_race_code,
    human_tail_mdl, human_zear_mdl, monster_body_imc, monster_body_mdl, monster_body_mtrl_dir,
    monster_sklb, resolve_face_ids, resolve_mdl_material_path,
};
use crate::assets::chara::pbd::{HUMAN_PBD_PATH, HumanPbd};
use crate::assets::exd_fast::{
    ExhLang, find_exd_page_row, find_page_for_row, parse_exh, pick_sheet_lang,
};
use crate::scene::character::spec::{
    CharacterAppearanceSpec, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
    HumanEquipmentSet, MonsterAppearanceSpec, WeaponModelSpec,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PartSlotKind {
    Face,
    Hair,
    BodyOrEquip(EquipSlot),
    Accessory(AccessorySlot),
    Glasses,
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
    /// Cross-slot `.eqp` hidden attribute names (`atr_hiz`, `atr_sne`, `atr_ude`, `atr_kam`, etc.).
    pub hidden_attrs: Vec<String>,
    pub stain0: u8,
    pub stain1: u8,
    pub face_mtrl_id_override: Option<u16>,
    /// Source race skeleton code when `.eqdp` fell back to another race (`Some(src)` triggers `.pbd` deformer).
    pub source_race_code: Option<u16>,
    /// Material race override when `.eqdp` resolved a different race for materials than geometry.
    pub mat_race_override: Option<u16>,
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
    pub eqp: Option<EqpFile>,
    pub pbd: Option<HumanPbd>,
    eqdp_cache: HashMap<(u16, bool), Option<EqdpFile>>,
}

impl CharaAssemblyTables {
    pub fn load(assets: &mut GameAssets) -> Self {
        let load_est = |assets: &mut GameAssets, kind: EstKind| -> Option<EstFile> {
            let bytes = assets.try_read_bytes(kind.path())?;
            EstFile::parse(&bytes).ok()
        };
        let eqp = assets
            .try_read_bytes(EQP_PATH)
            .and_then(|b| EqpFile::parse(&b).ok());
        let pbd = assets
            .try_read_bytes(HUMAN_PBD_PATH)
            .and_then(|b| HumanPbd::parse(&b).ok());
        Self {
            face_est: load_est(assets, EstKind::Face),
            hair_est: load_est(assets, EstKind::Hair),
            met_est: load_est(assets, EstKind::Met),
            top_est: load_est(assets, EstKind::Top),
            eqp,
            pbd,
            eqdp_cache: HashMap::new(),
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

    /// Lazily loads and queries `(race_code, is_accessory)` `.eqdp` slot availability flags.
    pub fn eqdp_slot_flags(
        &mut self,
        assets: &mut GameAssets,
        race_code: u16,
        set_id: u16,
        slot_idx: u8,
        is_accessory: bool,
    ) -> Option<EqdpSlotFlags> {
        let key = (race_code, is_accessory);
        self.eqdp_cache
            .entry(key)
            .or_insert_with(|| {
                let path = eqdp_path(race_code, is_accessory);
                assets
                    .try_read_bytes(&path)
                    .and_then(|b| EqdpFile::parse(&b).ok())
            })
            .as_ref()
            .map(|eqdp| eqdp.slot_flags(set_id, slot_idx))
    }
}

fn convert_enpc_equip_slot(slot: Option<EnpcEquipSlot>) -> EquipmentSlotSpec {
    slot.map_or(EquipmentSlotSpec::default(), |s| EquipmentSlotSpec {
        model_id: s.model_id,
        variant: s.variant,
        stain0: s.stain0,
        stain1: s.stain1,
    })
}

fn convert_enpc_equipment(eq: &EnpcEquipmentSet) -> HumanEquipmentSet {
    HumanEquipmentSet {
        head: convert_enpc_equip_slot(eq.head),
        body: convert_enpc_equip_slot(eq.body),
        hands: convert_enpc_equip_slot(eq.hands),
        legs: convert_enpc_equip_slot(eq.legs),
        feet: convert_enpc_equip_slot(eq.feet),
        ears: convert_enpc_equip_slot(eq.ears),
        neck: convert_enpc_equip_slot(eq.neck),
        wrists: convert_enpc_equip_slot(eq.wrists),
        right_ring: convert_enpc_equip_slot(eq.right_ring),
        left_ring: convert_enpc_equip_slot(eq.left_ring),
    }
}

fn convert_enpc_weapon(w: Option<EnpcWeaponSlot>) -> Option<WeaponModelSpec> {
    w.map(|w| WeaponModelSpec {
        skeleton_id: w.skeleton_id,
        model_id: w.model_id,
        variant: w.variant,
        stain0: w.stain0,
        stain1: w.stain1,
    })
}

/// Converts a pure `assets::chara::excel::ResolvedEnpcAppearance` into a generic
/// `CharacterAppearanceSpec` consumable by `Renderer::spawn_character`.
#[must_use]
pub fn appearance_from_resolved_enpc(resolved: &ResolvedEnpcAppearance) -> CharacterAppearanceSpec {
    let equipment = convert_enpc_equipment(&resolved.equipment);
    let main_hand = convert_enpc_weapon(resolved.main_hand);
    let off_hand = convert_enpc_weapon(resolved.off_hand);
    match &resolved.kind {
        EnpcModelKind::Human {
            skeleton_id,
            customize,
            glasses,
            visor_toggled,
        } => CharacterAppearanceSpec::Human(HumanAppearanceSpec {
            skeleton_id: *skeleton_id,
            customize: *customize,
            scale: resolved.scale,
            equipment,
            glasses: *glasses,
            main_hand,
            off_hand,
            visor_toggled: *visor_toggled,
            hat_hidden: false,
        }),
        EnpcModelKind::Demihuman {
            model_id,
            base_id,
            variant_id,
        } => CharacterAppearanceSpec::Demihuman(DemihumanAppearanceSpec {
            model_id: *model_id,
            base_id: *base_id,
            variant_id: *variant_id,
            scale: resolved.scale,
            equipment,
            main_hand,
            off_hand,
        }),
        EnpcModelKind::Monster {
            model_id,
            base_id,
            variant_id,
        } => CharacterAppearanceSpec::Monster(MonsterAppearanceSpec {
            model_id: *model_id,
            base_id: *base_id,
            variant_id: *variant_id,
            scale: resolved.scale,
        }),
    }
}

/// Returns the non-default `ENpcBase.col[0]` idle `ActionTimeline.Key` (or `None` for `"normal/idle"`).
#[must_use]
pub fn default_idle_timeline_key(resolved: &ResolvedEnpcAppearance) -> Option<String> {
    let key = resolved.default_idle_timeline_key.as_deref()?.trim();
    (!key.is_empty() && !key.eq_ignore_ascii_case("normal/idle")).then(|| key.to_owned())
}

/// Resolves an `ENpcBase` row ID into a generic `CharacterAppearanceSpec`.
pub fn resolve_enpc_appearance_spec(
    assets: &mut GameAssets,
    enpc_base_id: u32,
) -> Result<CharacterAppearanceSpec> {
    let resolved = resolve_enpc_appearance(assets, enpc_base_id)?;
    Ok(appearance_from_resolved_enpc(&resolved))
}

/// Resolves an `ENpcBase` row ID into both its appearance and retail `ENpcBase.col[0]` idle key.
pub fn resolve_enpc_appearance_and_timeline(
    assets: &mut GameAssets,
    enpc_base_id: u32,
) -> Result<(CharacterAppearanceSpec, Option<String>)> {
    let resolved = resolve_enpc_appearance(assets, enpc_base_id)?;
    Ok((
        appearance_from_resolved_enpc(&resolved),
        default_idle_timeline_key(&resolved),
    ))
}

/// Resolves all material paths declared inside a part `.mdl` using verified Global 7.58
/// shared skin, cross-race hair, `.eqdp` material race fallback, and Au Ra Xaela split-face rules.
#[must_use]
pub fn resolve_part_material_paths(
    plan: &AssembledCharacterPlan,
    part: &AssembledPartPlan,
    raw_material_names: &[String],
) -> Vec<String> {
    raw_material_names
        .iter()
        .map(|raw| {
            let mut path = resolve_mdl_material_path(
                raw,
                plan.race_code,
                plan.body_id,
                &part.material_dir,
                part.face_mtrl_id_override,
            );
            if let Some(mat_race) = part.mat_race_override
                && let Some((dir, file)) = path.rsplit_once('/')
                && let Some(rest) = file.strip_prefix("mt_c")
                && rest.len() >= 6
                && rest[0..4].bytes().all(|b| b.is_ascii_digit())
                && matches!(rest.as_bytes()[4], b'e' | b'a')
            {
                let rewritten = format!("{dir}/mt_c{mat_race:04}{}", &rest[4..]);
                path = rewritten;
            }
            path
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

fn read_glasses_equip_slot(assets: &mut GameAssets, glasses_id: u16) -> Option<EquipmentSlotSpec> {
    if glasses_id == 0 {
        return None;
    }
    let exh_bytes = assets.try_read_bytes("exd/glasses.exh")?;
    let exh = parse_exh(&exh_bytes).ok()?;
    let page_def = find_page_for_row(&exh, u32::from(glasses_id))?;
    let lang = pick_sheet_lang(&exh, ExhLang::En);
    let page_path = format!("exd/glasses_{}{}.exd", page_def.start_id, lang.exd_suffix());
    let page_bytes = assets.try_read_bytes(&page_path)?;
    let raw = find_exd_page_row(&exh, &page_bytes, u32::from(glasses_id), |row| row.u32(0))
        .ok()
        .flatten()?;
    let model_id = (raw & 0xFFFF) as u16;
    if model_id == 0 {
        return None;
    }
    let variant = ((raw >> 16) & 0xFF) as u8;
    Some(EquipmentSlotSpec {
        model_id,
        variant: variant.max(1),
        stain0: 0,
        stain1: 0,
    })
}

fn try_push_extra_sklb(
    assets: &mut GameAssets,
    tables: &CharaAssemblyTables,
    race_code: u16,
    fallback_race: Option<u16>,
    kind: EstKind,
    set_id: u16,
    out: &mut Vec<ExtraSkeletonRef>,
) {
    for &probe_race in [Some(race_code), fallback_race].iter().flatten() {
        let candidate_id = tables
            .lookup_extra(kind, probe_race, set_id)
            .unwrap_or(set_id);
        if candidate_id == 0 {
            continue;
        }
        let path = human_extra_sklb(probe_race, kind, candidate_id);
        if assets.try_read_bytes(&path).is_some() {
            if !out.iter().any(|existing| existing.sklb_path == path) {
                out.push(ExtraSkeletonRef {
                    kind,
                    sklb_path: path,
                });
            }
            return;
        }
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

fn resolve_race_with_eqdp(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    target_race: u16,
    slot_idx: u8,
    set_id: u16,
    is_accessory: bool,
) -> (u16, u16) {
    let pbd = tables.pbd.clone();
    resolve_slot_race(
        target_race,
        slot_idx,
        set_id,
        |r, sid, sidx| tables.eqdp_slot_flags(assets, r, sid, sidx, is_accessory),
        |r| pbd.as_ref().and_then(|tree| tree.parent_race(r)),
    )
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
        if assets.try_read_bytes(&path).is_some() {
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
        if assets.try_read_bytes(&path).is_some() {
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
        if assets.try_read_bytes(&body_mdl).is_some() {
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
        let Some(eq) = read_glasses_equip_slot(assets, gid) else {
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
    if assets.try_read_bytes(&face_mdl).is_some() {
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
        if assets.try_read_bytes(&hair_mdl).is_some() {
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
        if assets.try_read_bytes(&tail_mdl).is_some() {
            parts.push(AssembledPartPlan {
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
        if assets.try_read_bytes(&zear_mdl).is_some() {
            parts.push(AssembledPartPlan {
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
}

fn assemble_human(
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

/// Assembles any `CharacterAppearanceSpec` into concrete Global 7.58 `.sklb`, `.mdl`, and material
/// directories ready for GPU material & rig preparation.
pub fn assemble_character(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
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
