//! Pure multi-part character assembly planner (`CharacterAppearanceSpec` -> `AssembledCharacterPlan`).
//! Consumes `assets::chara` tables (`.est`, `.eqp`, `.eqdp`, `.pbd`, `.imc`, `human.cmp`, `ENpcBase`)
//! with zero D3D11/Win32/app imports.

mod enpc_adapter;
mod human;
mod non_human;
mod tables;

use anyhow::Result;

use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::paths::{AccessorySlot, EquipSlot, EstKind, resolve_mdl_material_path};
use crate::character::spec::CharacterAppearanceSpec;

pub use enpc_adapter::{
    appearance_from_resolved_enpc, default_idle_timeline_key, resolve_enpc_appearance_and_timeline,
    resolve_enpc_appearance_spec,
};
pub use tables::CharaAssemblyTables;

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

/// Assembles any `CharacterAppearanceSpec` into concrete Global 7.58 `.sklb`, `.mdl`, and material
/// directories ready for GPU material & rig preparation.
pub fn assemble_character(
    assets: &mut GameAssets,
    tables: &mut CharaAssemblyTables,
    cmp: Option<&HumanCmp>,
    spec: &CharacterAppearanceSpec,
) -> Result<AssembledCharacterPlan> {
    let plan = match spec {
        CharacterAppearanceSpec::Human(h) => human::assemble_human(assets, tables, cmp, h),
        CharacterAppearanceSpec::Demihuman(d) => non_human::assemble_demihuman(assets, d),
        CharacterAppearanceSpec::Monster(m) => non_human::assemble_monster(assets, m),
    };
    if plan.parts.is_empty() {
        anyhow::bail!(
            "Assembled character produced 0 loadable parts (base skeleton: {})",
            plan.base_sklb_path
        );
    }
    anyhow::ensure!(
        assets.exists(&plan.base_sklb_path),
        "Missing base skeleton {}",
        plan.base_sklb_path
    );
    Ok(plan)
}
