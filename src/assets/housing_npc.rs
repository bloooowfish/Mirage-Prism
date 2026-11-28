//! Pure Global 7.58 `HousingEmploymentNpcList`, `HousingEmploymentNpcRace`, and paged
//! `ENpcResident` loaders + deterministic variation resolution.
//!
//! Zero `scene`, `renderer`, `db`, `catalog`, `editor`, or UI imports so both `HousingCatalog`
//! and `SceneBuilder` (including headless `--estate` CLI runs) share one source of truth.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result};

use crate::assets::exd_fast::{
    ExhLang, find_exd_page_row, find_page_for_row, iter_exd_page_subrows, parse_exh,
    pick_sheet_lang, read_exh, read_sheet_rows, read_sheet_subrows,
};
use crate::assets::{FastSqPack, GameAssets, SqPackReaderPool};

/// Single subrow from `HousingEmploymentNpcList` (`row_kind == 2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EmploymentNpcSubrow {
    pub subrow_id: u16,
    /// `HousingEmploymentNpcRace` row ID (`0..=15`).
    pub race_id: u8,
    /// `ENpcBase` row ID for male (or unisex / non-human) slot (`col[1]`).
    pub male_enpc: u32,
    /// `ENpcBase` row ID for female slot (`col[2]`; `0` on single-gender/non-human permits).
    pub female_enpc: u32,
}

impl EmploymentNpcSubrow {
    #[must_use]
    pub const fn has_any_enpc(self) -> bool {
        self.male_enpc != 0 || self.female_enpc != 0
    }
}

/// Resolved concrete `ENpcBase` selection inside a `HousingEmploymentNpcList` permit entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedEmploymentNpcEntry {
    pub subrow_id: u16,
    pub race_id: u8,
    /// `0` = Male / Unisex, `1` = Female.
    pub gender: u8,
    pub enpc_base_id: u32,
}

/// Complete parsed `HousingEmploymentNpcList` table keyed by `npc_list_id` (`UsageParameter`).
#[derive(Clone, Debug, Default)]
pub struct EmploymentNpcListTable {
    pub lists: HashMap<u32, Vec<EmploymentNpcSubrow>>,
}

impl EmploymentNpcListTable {
    #[must_use]
    pub fn len(&self) -> usize {
        self.lists.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }

    #[must_use]
    pub fn get(&self, npc_list_id: u32) -> Option<&[EmploymentNpcSubrow]> {
        self.lists.get(&npc_list_id).map(Vec::as_slice)
    }

    /// Deterministically resolves an `ENpcBase` ID for `npc_list_id` using the same fallback
    /// hierarchy as [`resolve_enpc_in_list`].
    #[must_use]
    pub fn resolve(
        &self,
        npc_list_id: u32,
        race_id: Option<u8>,
        gender: Option<u8>,
        explicit_enpc_id: u32,
    ) -> Option<ResolvedEmploymentNpcEntry> {
        let subrows = self.get(npc_list_id)?;
        resolve_enpc_in_list(subrows, race_id, gender, explicit_enpc_id)
    }

    /// Returns all unique non-zero `ENpcBase` IDs referenced across every permit list, sorted.
    #[must_use]
    pub fn all_enpc_base_ids(&self) -> Vec<u32> {
        let mut ids = BTreeSet::new();
        for subrows in self.lists.values() {
            for sub in subrows {
                if sub.male_enpc != 0 {
                    ids.insert(sub.male_enpc);
                }
                if sub.female_enpc != 0 {
                    ids.insert(sub.female_enpc);
                }
            }
        }
        ids.into_iter().collect()
    }
}

/// Pure deterministic resolver mapping optional `(race_id, gender, explicit_enpc_id)` against a
/// permit's `HousingEmploymentNpcList` subrows:
/// 1. If `explicit_enpc_id != 0` matches a valid entry in `subrows`, honor that exact pin.
/// 2. Otherwise match `race_id` (falling back to the first valid subrow if missing/stale).
/// 3. Pick `gender` (`1` = female when `female_enpc != 0`, otherwise clamp `1 -> 0` for
///    single-gender / non-human permits).
#[must_use]
pub fn resolve_enpc_in_list(
    subrows: &[EmploymentNpcSubrow],
    race_id: Option<u8>,
    gender: Option<u8>,
    explicit_enpc_id: u32,
) -> Option<ResolvedEmploymentNpcEntry> {
    if explicit_enpc_id != 0 {
        for sub in subrows {
            if sub.male_enpc == explicit_enpc_id {
                return Some(ResolvedEmploymentNpcEntry {
                    subrow_id: sub.subrow_id,
                    race_id: sub.race_id,
                    gender: 0,
                    enpc_base_id: explicit_enpc_id,
                });
            }
            if sub.female_enpc == explicit_enpc_id {
                return Some(ResolvedEmploymentNpcEntry {
                    subrow_id: sub.subrow_id,
                    race_id: sub.race_id,
                    gender: 1,
                    enpc_base_id: explicit_enpc_id,
                });
            }
        }
    }

    let matched = race_id
        .and_then(|rid| {
            subrows
                .iter()
                .find(|s| s.race_id == rid && s.has_any_enpc())
        })
        .or_else(|| subrows.iter().find(|s| s.has_any_enpc()))?;

    let want_female = gender.unwrap_or(0) != 0;
    if want_female && matched.female_enpc != 0 {
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: matched.subrow_id,
            race_id: matched.race_id,
            gender: 1,
            enpc_base_id: matched.female_enpc,
        })
    } else if matched.male_enpc != 0 {
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: matched.subrow_id,
            race_id: matched.race_id,
            gender: 0,
            enpc_base_id: matched.male_enpc,
        })
    } else if matched.female_enpc != 0 {
        Some(ResolvedEmploymentNpcEntry {
            subrow_id: matched.subrow_id,
            race_id: matched.race_id,
            gender: 1,
            enpc_base_id: matched.female_enpc,
        })
    } else {
        None
    }
}

/// Deterministic idle-loop phase offset in `[0.0, 2.5)` seconds derived from an actor seed
/// (`user_tag` / `ObjectId`) so adjacent placed NPCs do not breathe in lockstep.
#[must_use]
pub fn deterministic_idle_phase(seed: u64) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    // Map upper 24 bits uniformly into [0.0, 2.5)
    let unit = ((z >> 40) as f32) / ((1u32 << 24) as f32);
    (unit * 2.5).clamp(0.0, 2.499_999)
}

/// Trims leading/trailing whitespace and trailing FFXIV sentence punctuation (`.` / `。`)
/// from a `HousingEmploymentNpcRace` label.
#[must_use]
pub fn clean_race_label(raw: &str) -> String {
    raw.trim().trim_end_matches(['.', '。']).trim().to_owned()
}

/// Parses `HousingEmploymentNpcList` (`row_kind == 2`) directly from `FastSqPack`.
pub fn read_employment_npc_lists_fast(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
) -> Result<EmploymentNpcListTable> {
    let mut lists: HashMap<u32, Vec<EmploymentNpcSubrow>> = HashMap::with_capacity(40);
    read_sheet_subrows(
        fast,
        pool,
        "HousingEmploymentNpcList",
        ExhLang::None,
        |row_id, subrow_id, row| {
            let sub = EmploymentNpcSubrow {
                subrow_id,
                race_id: row.u8(0),
                male_enpc: row.u32(1),
                female_enpc: row.u32(2),
            };
            if sub.has_any_enpc() {
                lists.entry(row_id).or_default().push(sub);
            }
        },
    )?;
    for subrows in lists.values_mut() {
        subrows.sort_by_key(|s| s.subrow_id);
    }
    Ok(EmploymentNpcListTable { lists })
}

/// Loads `HousingEmploymentNpcList` via `GameAssets::read_shared` (cached in `raw_cache`).
pub fn load_employment_npc_lists(assets: &mut GameAssets) -> Result<EmploymentNpcListTable> {
    let exh_bytes = assets
        .read_shared("exd/housingemploymentnpclist.exh")
        .context("Reading EXH exd/housingemploymentnpclist.exh")?;
    let exh = parse_exh(&exh_bytes)?;
    let lang = pick_sheet_lang(&exh, ExhLang::None);
    let mut lists: HashMap<u32, Vec<EmploymentNpcSubrow>> = HashMap::with_capacity(40);
    for page_def in &exh.pages {
        let path = format!(
            "exd/housingemploymentnpclist_{}{}.exd",
            page_def.start_id,
            lang.exd_suffix()
        );
        let Ok(page_bytes) = assets.read_shared(&path) else {
            continue;
        };
        iter_exd_page_subrows(&exh, &page_bytes, |row_id, subrow_id, row| {
            let sub = EmploymentNpcSubrow {
                subrow_id,
                race_id: row.u8(0),
                male_enpc: row.u32(1),
                female_enpc: row.u32(2),
            };
            if sub.has_any_enpc() {
                lists.entry(row_id).or_default().push(sub);
            }
        })?;
    }
    for subrows in lists.values_mut() {
        subrows.sort_by_key(|s| s.subrow_id);
    }
    Ok(EmploymentNpcListTable { lists })
}

/// Parses localized `HousingEmploymentNpcRace` labels (`HashMap<race_id, cleaned_name>`).
pub fn read_employment_npc_races_fast(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    lang: ExhLang,
) -> Result<HashMap<u8, String>> {
    let mut races = HashMap::with_capacity(20);
    read_sheet_rows(fast, pool, "HousingEmploymentNpcRace", lang, |row_id, r| {
        if let Ok(race_id) = u8::try_from(row_id) {
            let label = clean_race_label(&r.string(0));
            if !label.is_empty() {
                races.insert(race_id, label);
            }
        }
    })?;
    Ok(races)
}

/// Reads localized `ENpcResident` `Singular` (`col[0]`) names ONLY for the requested `enpc_ids`
/// using paged binary search (`find_exd_page_row`) without iterating all 59,851 rows.
pub fn read_enpc_resident_names_fast(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    lang: ExhLang,
    enpc_ids: &[u32],
) -> Result<HashMap<u32, String>> {
    if enpc_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let exh = read_exh(fast, pool, "ENpcResident")?;
    let active_lang = pick_sheet_lang(&exh, lang);

    // Group requested IDs by EXD page start_id so each page is read at most once.
    let mut by_page: HashMap<u32, Vec<u32>> = HashMap::new();
    for &id in enpc_ids {
        if id == 0 {
            continue;
        }
        if let Some(page) = find_page_for_row(&exh, id) {
            by_page.entry(page.start_id).or_default().push(id);
        }
    }

    let mut names = HashMap::with_capacity(enpc_ids.len());
    for (start_id, ids) in by_page {
        let path = format!(
            "exd/enpcresident_{start_id}{}.exd",
            active_lang.exd_suffix()
        );
        let Ok(page_bytes) = fast.read_with_pool(&path, pool) else {
            continue;
        };
        for id in ids {
            if let Ok(Some(name)) =
                find_exd_page_row(&exh, &page_bytes, id, |row| row.string(0).trim().to_owned())
                && !name.is_empty()
            {
                names.insert(id, name);
            }
        }
    }
    Ok(names)
}
