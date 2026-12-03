use std::collections::HashMap;

use crate::assets::GameAssets;
use crate::assets::chara::eqdp::{EqdpFile, EqdpSlotFlags, eqdp_path, resolve_slot_race};
use crate::assets::chara::eqp::{EQP_PATH, EqpFile};
use crate::assets::chara::est::EstFile;
use crate::assets::chara::imc::ImcFile;
use crate::assets::chara::paths::{EstKind, human_extra_sklb};
use crate::assets::chara::pbd::{HUMAN_PBD_PATH, HumanPbd};

use super::ExtraSkeletonRef;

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

pub(super) fn read_imc_entry(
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

pub(super) fn try_push_extra_sklb(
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
        if assets.exists(&path) {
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

pub(super) fn resolve_race_with_eqdp(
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
