//! Hydrated localized employment NPC permit variation options for `HousingCatalog`.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;

use crate::assets::exd_fast::ExhLang;
use crate::assets::housing_npc::{
    EmploymentNpcSubrow, read_employment_npc_lists_fast, read_employment_npc_races_fast,
    resolve_enpc_in_list,
};
use crate::assets::{FastSqPack, SqPackReaderPool};
use crate::db::EmploymentNpcVariant;

/// One concrete gender/appearance choice within a permit race/style option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmploymentNpcVariantChoice {
    /// `0` = Male / Unisex, `1` = Female.
    pub gender: u8,
    pub enpc_base_id: u32,
}

/// One race/style row in a permit's variation picker (e.g. Hyur, Au Ra, Festive Namazu).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmploymentNpcRaceOption {
    pub subrow_id: u16,
    pub race_id: u8,
    pub race_name: String,
    pub male: Option<EmploymentNpcVariantChoice>,
    pub female: Option<EmploymentNpcVariantChoice>,
}

impl EmploymentNpcRaceOption {
    #[must_use]
    pub const fn has_both_genders(&self) -> bool {
        self.male.is_some() && self.female.is_some()
    }
}

/// Fully resolved display + identity option for a placed employment NPC permit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedEmploymentNpcOption {
    pub subrow_id: u16,
    pub race_id: u8,
    pub gender: u8,
    pub enpc_base_id: u32,
    pub race_name: String,
}

/// Hydrates `employment_npc_lists` for `HousingCatalog` using `assets::housing_npc` and
/// localized `HousingEmploymentNpcRace` lookups (supporting extra language packs).
pub(crate) fn load_employment_npc_catalog(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    ext_source: Option<&Arc<FastSqPack>>,
    primary_lang: ExhLang,
    active_lang: ExhLang,
) -> Result<HashMap<u32, Vec<EmploymentNpcRaceOption>>> {
    let table = read_employment_npc_lists_fast(fast, pool)?;
    if table.is_empty() {
        return Ok(HashMap::new());
    }

    let mut race_names = read_employment_npc_races_fast(fast, pool, primary_lang)?;
    if let Some(ext) = ext_source {
        let mut ext_pool = ext.new_reader_pool();
        if let Ok(ext_races) = read_employment_npc_races_fast(ext, &mut ext_pool, active_lang) {
            for (rid, name) in ext_races {
                if !name.is_empty() {
                    race_names.insert(rid, name);
                }
            }
        }
    }

    let mut out = HashMap::with_capacity(table.len());
    for (list_id, subrows) in table.lists {
        let mut options = Vec::with_capacity(subrows.len());
        for sub in subrows {
            let race_name = race_names
                .get(&sub.race_id)
                .cloned()
                .unwrap_or_else(|| format!("Race #{}", sub.race_id));
            let male = (sub.male_enpc != 0).then_some(EmploymentNpcVariantChoice {
                gender: 0,
                enpc_base_id: sub.male_enpc,
            });
            let female = (sub.female_enpc != 0).then_some(EmploymentNpcVariantChoice {
                gender: 1,
                enpc_base_id: sub.female_enpc,
            });
            if male.is_some() || female.is_some() {
                options.push(EmploymentNpcRaceOption {
                    subrow_id: sub.subrow_id,
                    race_id: sub.race_id,
                    race_name,
                    male,
                    female,
                });
            }
        }
        if !options.is_empty() {
            out.insert(list_id, options);
        }
    }
    Ok(out)
}

/// Pure deterministic resolver against hydrated `EmploymentNpcRaceOption` entries.
#[must_use]
pub fn resolve_permit_variant_in_options(
    options: &[EmploymentNpcRaceOption],
    variant: Option<EmploymentNpcVariant>,
) -> Option<ResolvedEmploymentNpcOption> {
    let subrows: Vec<EmploymentNpcSubrow> = options
        .iter()
        .map(|opt| EmploymentNpcSubrow {
            subrow_id: opt.subrow_id,
            race_id: opt.race_id,
            male_enpc: opt.male.as_ref().map_or(0, |m| m.enpc_base_id),
            female_enpc: opt.female.as_ref().map_or(0, |f| f.enpc_base_id),
        })
        .collect();
    let (race_id, gender, explicit_id) = match variant {
        Some(v) => (Some(v.race_id), Some(v.gender), v.enpc_base_id),
        None => (None, None, 0),
    };
    let resolved = resolve_enpc_in_list(&subrows, race_id, gender, explicit_id)?;
    let opt = options
        .iter()
        .find(|o| o.subrow_id == resolved.subrow_id && o.race_id == resolved.race_id)
        .or_else(|| options.iter().find(|o| o.race_id == resolved.race_id))?;
    Some(ResolvedEmploymentNpcOption {
        subrow_id: resolved.subrow_id,
        race_id: resolved.race_id,
        gender: resolved.gender,
        enpc_base_id: resolved.enpc_base_id,
        race_name: opt.race_name.clone(),
    })
}
