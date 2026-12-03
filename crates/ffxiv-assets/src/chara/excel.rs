//! Generic Global 7.58 `ENpcBase` + `NpcEquip` + `ModelChara` appearance resolver.
//!
//! Reads only the matching EXD page for the requested row IDs via `exd_fast` (never scans all
//! 59,851 `ENpcBase` rows) and produces pure `assets::chara::excel` appearance descriptors with
//! zero `crate::scene` dependencies.

use anyhow::{Context, Result, bail};

use crate::assets::GameAssets;
use crate::assets::chara::paths::{AccessorySlot, EquipSlot, human_race_code};
use crate::assets::exd_fast::{
    self, ExdRowView, ExhLang, find_exd_page_row, find_page_for_row, parse_exh, pick_sheet_lang,
};

/// Sentinel on `ENpcBase` 32-bit equipment/accessory columns that explicitly suppresses an
/// inherited `NpcEquip` slot.
pub const ENPC_SUPPRESS_EQUIP_RAW: u32 = u32::MAX;

/// Sentinel on `ENpcBase` 64-bit weapon columns (`MainHand`/`OffHand`) that explicitly suppresses
/// an inherited `NpcEquip` weapon (64-bit all-ones form).
pub const ENPC_SUPPRESS_WEAPON_RAW: u64 = u64::MAX;

/// 32-bit all-ones sentinel observed on retail 7.58 `ENpcBase` weapon columns (e.g. Kojin
/// `1027015` `MainHand = 0x0000_0000_FFFF_FFFF` suppressing `NpcEquip[1300]`'s weapon).
pub const ENPC_SUPPRESS_WEAPON_U32_RAW: u64 = u32::MAX as u64;

fn is_suppressed_weapon_raw(raw: u64) -> bool {
    raw == ENPC_SUPPRESS_WEAPON_RAW
        || raw == ENPC_SUPPRESS_WEAPON_U32_RAW
        || (raw & 0xFFFF) == 0xFFFF
}

/// Resolved single armor or accessory slot with Global 7.x 2-channel dye indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnpcEquipSlot {
    pub model_id: u16,
    pub variant: u8,
    pub stain0: u8,
    pub stain1: u8,
}

/// Resolved main-hand or off-hand weapon slot (`wXXXX/bYYYY/vZZZZ`) with 2-channel dye indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnpcWeaponSlot {
    pub skeleton_id: u16,
    pub model_id: u16,
    pub variant: u16,
    pub stain0: u8,
    pub stain1: u8,
}

/// Merged 10-slot equipment & accessory set for an `ENpcBase` character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnpcEquipmentSet {
    pub head: Option<EnpcEquipSlot>,
    pub body: Option<EnpcEquipSlot>,
    pub hands: Option<EnpcEquipSlot>,
    pub legs: Option<EnpcEquipSlot>,
    pub feet: Option<EnpcEquipSlot>,
    pub ears: Option<EnpcEquipSlot>,
    pub neck: Option<EnpcEquipSlot>,
    pub wrists: Option<EnpcEquipSlot>,
    pub right_ring: Option<EnpcEquipSlot>,
    pub left_ring: Option<EnpcEquipSlot>,
}

impl EnpcEquipmentSet {
    #[must_use]
    pub const fn equip_slot(&self, slot: EquipSlot) -> Option<EnpcEquipSlot> {
        match slot {
            EquipSlot::Met => self.head,
            EquipSlot::Top => self.body,
            EquipSlot::Glv => self.hands,
            EquipSlot::Dwn => self.legs,
            EquipSlot::Sho => self.feet,
        }
    }

    #[must_use]
    pub const fn accessory_slot(&self, slot: AccessorySlot) -> Option<EnpcEquipSlot> {
        match slot {
            AccessorySlot::Ear => self.ears,
            AccessorySlot::Nek => self.neck,
            AccessorySlot::Wrs => self.wrists,
            AccessorySlot::Rir => self.right_ring,
            AccessorySlot::Ril => self.left_ring,
        }
    }
}

/// Decoded `ModelChara` row fields relevant to character/NPC model assembly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnpcModelChara {
    pub row_id: u16,
    /// `1 = Human`, `2 = Demihuman`, `3 = Monster`.
    pub model_type: u8,
    pub model: u16,
    pub base: u8,
    pub variant: u8,
    pub radius: f32,
    pub height: f32,
}

/// Resolved model archetype and identity parameters for an `ENpcBase` character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnpcModelKind {
    Human {
        /// `cXXXX` skeleton code (derived from `CustomizeData` or non-zero `ModelChara.Model`).
        skeleton_id: u16,
        /// 26-byte retail `CustomizeData` payload (`ENpcBase` cols `36..=61`).
        customize: [u8; 26],
        /// Facewear/glasses IDs (`ENpcBase` cols `103..=104`, inheriting `NpcEquip` `38..=39`).
        glasses: [u16; 2],
        /// Visor state (`ENpcBase` col `74` / `NpcEquip` col `9`).
        visor_toggled: bool,
    },
    Demihuman {
        model_id: u16,
        base_id: u16,
        variant_id: u16,
    },
    Monster {
        model_id: u16,
        base_id: u16,
        variant_id: u16,
    },
}

/// Complete resolved appearance for an `ENpcBase` row after merging `NpcEquip` and `ModelChara`.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedEnpcAppearance {
    pub enpc_base_id: u32,
    pub scale: f32,
    pub model_chara: EnpcModelChara,
    pub kind: EnpcModelKind,
    pub equipment: EnpcEquipmentSet,
    pub main_hand: Option<EnpcWeaponSlot>,
    pub off_hand: Option<EnpcWeaponSlot>,
    /// Default standing idle `ActionTimeline` row ID (`ENpcBase.col[0]` at `+0xBC`; `0` falls back
    /// to `ActionTimeline[3]` `"normal/idle"` in retail 7.58 `ffxiv_dx11.exe`).
    pub default_action_timeline: u16,
    /// Resolved `ActionTimeline.Key` (`col[6]` at `+0x00`) for `default_action_timeline` when non-zero.
    pub default_idle_timeline_key: Option<String>,
    pub behavior: u16,
    pub not_rewrite_height: bool,
}

/// Raw packed 32-bit gear slot + 2-channel stains from `ENpcBase` or `NpcEquip`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawEquipSlot {
    pub raw: u32,
    pub stain0: u8,
    pub stain1: u8,
}

/// Raw packed 64-bit weapon slot + 2-channel stains from `ENpcBase` or `NpcEquip`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawWeaponSlot {
    pub raw: u64,
    pub stain0: u8,
    pub stain1: u8,
}

/// Raw decoded `ENpcBase` columns before `NpcEquip` / `ModelChara` resolution.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawEnpcBaseRow {
    /// Retail `ENpcBase.col[0]` (`+0xBC`, misnamed `EventHandler` in EXDSchema): default standing
    /// idle `ActionTimeline` row ID.
    pub default_action_timeline: u16,
    pub scale: f32,
    pub model_chara_id: u16,
    pub customize: [u8; 26],
    pub npc_equip_id: u16,
    pub behavior: u16,
    pub main_hand: RawWeaponSlot,
    pub off_hand: RawWeaponSlot,
    pub head: RawEquipSlot,
    pub visor: bool,
    pub not_rewrite_height: bool,
    pub body: RawEquipSlot,
    pub hands: RawEquipSlot,
    pub legs: RawEquipSlot,
    pub feet: RawEquipSlot,
    pub ears: RawEquipSlot,
    pub neck: RawEquipSlot,
    pub wrists: RawEquipSlot,
    pub left_ring: RawEquipSlot,
    pub right_ring: RawEquipSlot,
    pub glasses: [u16; 2],
}

/// Raw decoded `NpcEquip` columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawNpcEquipRow {
    pub main_hand: RawWeaponSlot,
    pub off_hand: RawWeaponSlot,
    pub head: RawEquipSlot,
    pub visor: bool,
    pub body: RawEquipSlot,
    pub hands: RawEquipSlot,
    pub legs: RawEquipSlot,
    pub feet: RawEquipSlot,
    pub ears: RawEquipSlot,
    pub neck: RawEquipSlot,
    pub wrists: RawEquipSlot,
    pub left_ring: RawEquipSlot,
    pub right_ring: RawEquipSlot,
    pub glasses: [u16; 2],
}

fn decode_equip_raw(raw: u32, stain0: u8, stain1: u8) -> Option<EnpcEquipSlot> {
    if raw == 0 || raw == ENPC_SUPPRESS_EQUIP_RAW {
        return None;
    }
    let model_id = (raw & 0xFFFF) as u16;
    if model_id == 0 {
        return None;
    }
    let variant = ((raw >> 16) & 0xFF) as u8;
    Some(EnpcEquipSlot {
        model_id,
        variant,
        stain0,
        stain1,
    })
}

fn decode_weapon_raw(raw: u64, stain0: u8, stain1: u8) -> Option<EnpcWeaponSlot> {
    if raw == 0 || is_suppressed_weapon_raw(raw) {
        return None;
    }
    let skeleton_id = (raw & 0xFFFF) as u16;
    if skeleton_id == 0 {
        return None;
    }
    let model_id = ((raw >> 16) & 0xFFFF) as u16;
    let variant = ((raw >> 32) & 0xFFFF) as u16;
    Some(EnpcWeaponSlot {
        skeleton_id,
        model_id,
        variant,
        stain0,
        stain1,
    })
}

/// Merges a single `ENpcBase` armor/accessory slot over an optional `NpcEquip` fallback slot.
///
/// - `base.raw == u32::MAX` explicitly suppresses the slot (returns `None`).
/// - `base.raw != 0` overrides the `NpcEquip` slot using `base`'s own stains.
/// - `base.raw == 0` inherits `fallback`, allowing non-zero stains on `base` to tint it.
#[must_use]
pub fn merge_equip_slot(
    base: RawEquipSlot,
    fallback: Option<RawEquipSlot>,
) -> Option<EnpcEquipSlot> {
    if base.raw == ENPC_SUPPRESS_EQUIP_RAW {
        return None;
    }
    if base.raw != 0 {
        return decode_equip_raw(base.raw, base.stain0, base.stain1);
    }
    let fb = fallback?;
    let stain0 = if base.stain0 != 0 {
        base.stain0
    } else {
        fb.stain0
    };
    let stain1 = if base.stain1 != 0 {
        base.stain1
    } else {
        fb.stain1
    };
    decode_equip_raw(fb.raw, stain0, stain1)
}

/// Merges a single `ENpcBase` weapon slot over an optional `NpcEquip` fallback weapon.
///
/// - `base.raw == u64::MAX` explicitly suppresses the weapon (returns `None`).
/// - `base.raw != 0` overrides `fallback` using `base`'s own stains.
/// - `base.raw == 0` inherits `fallback`, allowing non-zero stains on `base` to tint it.
#[must_use]
pub fn merge_weapon_slot(
    base: RawWeaponSlot,
    fallback: Option<RawWeaponSlot>,
) -> Option<EnpcWeaponSlot> {
    if is_suppressed_weapon_raw(base.raw) {
        return None;
    }
    if base.raw != 0 {
        return decode_weapon_raw(base.raw, base.stain0, base.stain1);
    }
    let fb = fallback?;
    let stain0 = if base.stain0 != 0 {
        base.stain0
    } else {
        fb.stain0
    };
    let stain1 = if base.stain1 != 0 {
        base.stain1
    } else {
        fb.stain1
    };
    decode_weapon_raw(fb.raw, stain0, stain1)
}

/// Pure merge combining decoded `ENpcBase`, optional `NpcEquip`, and `ModelChara` into a
/// `ResolvedEnpcAppearance`. Testable without SqPack assets.
#[must_use]
pub fn merge_enpc_appearance(
    enpc_base_id: u32,
    base: &RawEnpcBaseRow,
    npc_equip: Option<&RawNpcEquipRow>,
    model_chara: EnpcModelChara,
) -> ResolvedEnpcAppearance {
    let scale = if base.scale.is_finite() && base.scale > 0.0 {
        base.scale
    } else {
        1.0
    };

    let equipment = EnpcEquipmentSet {
        head: merge_equip_slot(base.head, npc_equip.map(|e| e.head)),
        body: merge_equip_slot(base.body, npc_equip.map(|e| e.body)),
        hands: merge_equip_slot(base.hands, npc_equip.map(|e| e.hands)),
        legs: merge_equip_slot(base.legs, npc_equip.map(|e| e.legs)),
        feet: merge_equip_slot(base.feet, npc_equip.map(|e| e.feet)),
        ears: merge_equip_slot(base.ears, npc_equip.map(|e| e.ears)),
        neck: merge_equip_slot(base.neck, npc_equip.map(|e| e.neck)),
        wrists: merge_equip_slot(base.wrists, npc_equip.map(|e| e.wrists)),
        right_ring: merge_equip_slot(base.right_ring, npc_equip.map(|e| e.right_ring)),
        left_ring: merge_equip_slot(base.left_ring, npc_equip.map(|e| e.left_ring)),
    };

    let main_hand = merge_weapon_slot(base.main_hand, npc_equip.map(|e| e.main_hand));
    let off_hand = merge_weapon_slot(base.off_hand, npc_equip.map(|e| e.off_hand));

    let glasses = [
        if base.glasses[0] != 0 {
            base.glasses[0]
        } else {
            npc_equip.map_or(0, |e| e.glasses[0])
        },
        if base.glasses[1] != 0 {
            base.glasses[1]
        } else {
            npc_equip.map_or(0, |e| e.glasses[1])
        },
    ];
    let visor_toggled = if base.head.raw == ENPC_SUPPRESS_EQUIP_RAW {
        false
    } else if base.head.raw != 0 {
        base.visor
    } else {
        base.visor || npc_equip.is_some_and(|e| e.visor)
    };

    let kind = match model_chara.model_type {
        2 => EnpcModelKind::Demihuman {
            model_id: model_chara.model,
            base_id: u16::from(model_chara.base),
            variant_id: u16::from(model_chara.variant),
        },
        3 => EnpcModelKind::Monster {
            model_id: model_chara.model,
            base_id: u16::from(model_chara.base),
            variant_id: u16::from(model_chara.variant),
        },
        _ => {
            let skeleton_id = if model_chara.model > 0 {
                model_chara.model
            } else {
                human_race_code(
                    base.customize[0],
                    base.customize[4],
                    base.customize[1],
                    base.customize[2],
                )
            };
            EnpcModelKind::Human {
                skeleton_id,
                customize: base.customize,
                glasses,
                visor_toggled,
            }
        }
    };

    ResolvedEnpcAppearance {
        enpc_base_id,
        scale,
        model_chara,
        kind,
        equipment,
        main_hand,
        off_hand,
        default_action_timeline: base.default_action_timeline,
        default_idle_timeline_key: None,
        behavior: base.behavior,
        not_rewrite_height: base.not_rewrite_height,
    }
}

fn read_equip_slot_view(row: &ExdRowView<'_>, model_col: usize) -> RawEquipSlot {
    RawEquipSlot {
        raw: row.u32(model_col),
        stain0: row.u8(model_col + 1),
        stain1: row.u8(model_col + 2),
    }
}

fn read_weapon_slot_view(row: &ExdRowView<'_>, model_col: usize) -> RawWeaponSlot {
    RawWeaponSlot {
        raw: row.u64(model_col),
        stain0: row.u8(model_col + 1),
        stain1: row.u8(model_col + 2),
    }
}

fn decode_enpc_base_row(row: &ExdRowView<'_>) -> RawEnpcBaseRow {
    let mut customize = [0u8; 26];
    for (i, slot) in customize.iter_mut().enumerate() {
        *slot = row.u8(36 + i);
    }
    RawEnpcBaseRow {
        default_action_timeline: row.u16(0),
        scale: row.f32(34),
        model_chara_id: row.u16(35),
        customize,
        npc_equip_id: row.u16(63),
        behavior: row.u16(64),
        main_hand: read_weapon_slot_view(row, 65),
        off_hand: read_weapon_slot_view(row, 68),
        head: read_equip_slot_view(row, 71),
        visor: row.bool_flag(74),
        not_rewrite_height: row.bool_flag(75),
        body: read_equip_slot_view(row, 76),
        hands: read_equip_slot_view(row, 79),
        legs: read_equip_slot_view(row, 82),
        feet: read_equip_slot_view(row, 85),
        ears: read_equip_slot_view(row, 88),
        neck: read_equip_slot_view(row, 91),
        wrists: read_equip_slot_view(row, 94),
        left_ring: read_equip_slot_view(row, 97),
        right_ring: read_equip_slot_view(row, 100),
        glasses: [row.u16(103), row.u16(104)],
    }
}

fn decode_npc_equip_row(row: &ExdRowView<'_>) -> RawNpcEquipRow {
    RawNpcEquipRow {
        main_hand: read_weapon_slot_view(row, 0),
        off_hand: read_weapon_slot_view(row, 3),
        head: read_equip_slot_view(row, 6),
        visor: row.bool_flag(9),
        body: read_equip_slot_view(row, 11),
        hands: read_equip_slot_view(row, 14),
        legs: read_equip_slot_view(row, 17),
        feet: read_equip_slot_view(row, 20),
        ears: read_equip_slot_view(row, 23),
        neck: read_equip_slot_view(row, 26),
        wrists: read_equip_slot_view(row, 29),
        left_ring: read_equip_slot_view(row, 32),
        right_ring: read_equip_slot_view(row, 35),
        glasses: [row.u16(38), row.u16(39)],
    }
}

fn decode_model_chara_row(row_id: u16, row: &ExdRowView<'_>) -> EnpcModelChara {
    EnpcModelChara {
        row_id,
        model_type: row.u8(0),
        model: row.u16(1),
        base: row.u8(2),
        variant: row.u8(3),
        radius: row.f32(19),
        height: row.f32(20),
    }
}

fn read_single_sheet_row<T>(
    assets: &mut GameAssets,
    sheet: &str,
    row_id: u32,
    visit: impl FnOnce(ExdRowView<'_>) -> T,
) -> Result<Option<T>> {
    let lower = sheet.to_ascii_lowercase();
    let exh_path = format!("exd/{lower}.exh");
    let exh_bytes = assets
        .read_shared(&exh_path)
        .with_context(|| format!("Reading EXH {exh_path}"))?;
    let exh = parse_exh(&exh_bytes)?;
    let Some(page_def) = find_page_for_row(&exh, row_id) else {
        return Ok(None);
    };
    let lang = pick_sheet_lang(&exh, ExhLang::None);
    let page_path = format!("exd/{lower}_{}{}.exd", page_def.start_id, lang.exd_suffix());
    let page_bytes = assets
        .read_shared(&page_path)
        .with_context(|| format!("Reading EXD page {page_path}"))?;
    find_exd_page_row(&exh, &page_bytes, row_id, visit)
}

/// Resolves an `ENpcBase` row into a complete `ResolvedEnpcAppearance` by reading only the
/// matching EXD pages of `ENpcBase`, `NpcEquip` (when referenced), and `ModelChara`.
pub fn resolve_enpc_appearance(
    assets: &mut GameAssets,
    enpc_base_id: u32,
) -> Result<ResolvedEnpcAppearance> {
    let base = read_single_sheet_row(assets, "ENpcBase", enpc_base_id, |row| {
        decode_enpc_base_row(&row)
    })?
    .ok_or_else(|| anyhow::anyhow!("ENpcBase row {enpc_base_id} not found"))?;

    let npc_equip = if base.npc_equip_id > 0 {
        read_single_sheet_row(assets, "NpcEquip", u32::from(base.npc_equip_id), |row| {
            decode_npc_equip_row(&row)
        })?
    } else {
        None
    };

    let model_chara = read_single_sheet_row(
        assets,
        "ModelChara",
        u32::from(base.model_chara_id),
        |row| decode_model_chara_row(base.model_chara_id, &row),
    )?
    .unwrap_or(EnpcModelChara {
        row_id: base.model_chara_id,
        model_type: 1,
        ..EnpcModelChara::default()
    });

    if model_chara.model_type == 0 {
        bail!(
            "ENpcBase {enpc_base_id} resolved to invalid ModelChara {} (type=0)",
            base.model_chara_id
        );
    }

    let mut resolved = merge_enpc_appearance(enpc_base_id, &base, npc_equip.as_ref(), model_chara);
    if base.default_action_timeline != 0 {
        resolved.default_idle_timeline_key = read_single_sheet_row(
            assets,
            "ActionTimeline",
            u32::from(base.default_action_timeline),
            |row| row.string(6).trim().to_owned(),
        )?
        .filter(|k| !k.is_empty());
    }
    Ok(resolved)
}

/// Helper using `&exd_fast` directly when callers already hold `FastSqPack` + `SqPackReaderPool`.
pub fn resolve_enpc_appearance_fast(
    fast: &crate::assets::FastSqPack,
    pool: &mut crate::assets::SqPackReaderPool,
    enpc_base_id: u32,
) -> Result<ResolvedEnpcAppearance> {
    let base =
        exd_fast::read_sheet_row(fast, pool, "ENpcBase", ExhLang::None, enpc_base_id, |r| {
            decode_enpc_base_row(&r)
        })?
        .ok_or_else(|| anyhow::anyhow!("ENpcBase row {enpc_base_id} not found"))?;

    let npc_equip = if base.npc_equip_id > 0 {
        exd_fast::read_sheet_row(
            fast,
            pool,
            "NpcEquip",
            ExhLang::None,
            u32::from(base.npc_equip_id),
            |r| decode_npc_equip_row(&r),
        )?
    } else {
        None
    };

    let model_chara = exd_fast::read_sheet_row(
        fast,
        pool,
        "ModelChara",
        ExhLang::None,
        u32::from(base.model_chara_id),
        |r| decode_model_chara_row(base.model_chara_id, &r),
    )?
    .unwrap_or(EnpcModelChara {
        row_id: base.model_chara_id,
        model_type: 1,
        ..EnpcModelChara::default()
    });

    let mut resolved = merge_enpc_appearance(enpc_base_id, &base, npc_equip.as_ref(), model_chara);
    if base.default_action_timeline != 0 {
        resolved.default_idle_timeline_key = exd_fast::read_sheet_row(
            fast,
            pool,
            "ActionTimeline",
            ExhLang::None,
            u32::from(base.default_action_timeline),
            |r| r.string(6).trim().to_owned(),
        )?
        .filter(|k| !k.is_empty());
    }
    Ok(resolved)
}

/// Resolves a Dawntrail `Glasses` row ID into head-slot equipment specs via `exd/glasses`.
pub fn read_glasses_equip_slot(assets: &mut GameAssets, glasses_id: u16) -> Option<EnpcEquipSlot> {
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
    Some(EnpcEquipSlot {
        model_id,
        variant: variant.max(1),
        stain0: 0,
        stain1: 0,
    })
}
