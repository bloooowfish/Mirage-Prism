use anyhow::Result;

use crate::assets::GameAssets;
use crate::assets::chara::excel::{
    EnpcEquipSlot, EnpcEquipmentSet, EnpcModelKind, EnpcWeaponSlot, ResolvedEnpcAppearance,
    resolve_enpc_appearance,
};
use crate::character::spec::{
    CharacterAppearanceSpec, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
    HumanEquipmentSet, MonsterAppearanceSpec, WeaponModelSpec,
};

pub(super) fn convert_enpc_equip_slot(slot: Option<EnpcEquipSlot>) -> EquipmentSlotSpec {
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
