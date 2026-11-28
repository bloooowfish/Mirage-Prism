use anyhow::{Result, bail};

use crate::assets::{read_u16, read_u32};

/// Parsed `.est` (`ExtraSkeletonTemplate`: `faceSkeletonTemplate.est`,
/// `hairSkeletonTemplate.est`, `extra_met.est`, `extra_top.est`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EstFile {
    /// Sorted by `(race_code, set_id)` for O(log N) binary search.
    entries: Vec<(u16, u16, u16)>,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Consumed in M1 Wave 2 / M2 character skeleton resolution"
    )
)]
impl EstFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 4 {
            bail!("EST file too small ({} bytes)", data.len());
        }
        let count = read_u32(data, 0)? as usize;
        let values_off = 4 + count * 4;
        let expected_len = values_off + count * 2;
        if data.len() < expected_len {
            bail!(
                "EST truncated: {} bytes (expected at least {} for {} entries)",
                data.len(),
                expected_len,
                count
            );
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let key_off = 4 + i * 4;
            let set_id = read_u16(data, key_off)?;
            let race_code = read_u16(data, key_off + 2)?;
            let extra_skel_id = read_u16(data, values_off + i * 2)?;
            entries.push((race_code, set_id, extra_skel_id));
        }
        entries.sort_unstable_by_key(|&(race, set, _)| (race, set));
        Ok(Self { entries })
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the extra skeleton ID mapped to `(race_code, set_id)`, if present.
    #[must_use]
    pub fn lookup(&self, race_code: u16, set_id: u16) -> Option<u16> {
        let idx = self
            .entries
            .binary_search_by_key(&(race_code, set_id), |&(r, s, _)| (r, s))
            .ok()?;
        Some(self.entries[idx].2)
    }
}
