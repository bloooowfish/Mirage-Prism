//! Relative tables in an SGB's embedded SCN1 layer groups.

const GROUP_SIZE: usize = 16;
const REFERENCE_SIZE: usize = 4;

#[derive(Clone, Copy)]
struct Table {
    start: usize,
    len: usize,
    stride: usize,
}

impl Table {
    fn read(data: &[u8], base: usize, field: usize, stride: usize, limit: usize) -> Option<Self> {
        let header = data.get(base..)?.get(field..)?.get(..8)?;
        let rel = i32::from_le_bytes(header[..4].try_into().ok()?);
        let count = i32::from_le_bytes(header[4..].try_into().ok()?);
        let start = base.checked_add_signed(rel as isize)?;
        // A truncated table still owns its readable prefix.
        let available = data.get(start..)?.len() / stride;
        let len = usize::try_from(count).ok()?.min(limit).min(available);
        Some(Self { start, len, stride })
    }

    fn offsets(self) -> impl Iterator<Item = usize> {
        (0..self.len).map_while(move |i| self.start.checked_add(i.checked_mul(self.stride)?))
    }
}

/// Both group-to-layer and layer-to-object reference tables use a +8 header field.
/// Each entry is relative to the beginning of its own table, including entries after the first.
pub(crate) fn member_offsets(
    data: &[u8],
    parent: usize,
    limit: usize,
) -> impl Iterator<Item = usize> + '_ {
    Table::read(data, parent, 8, REFERENCE_SIZE, limit)
        .into_iter()
        .flat_map(move |table| {
            table.offsets().filter_map(move |slot| {
                let rel = i32::from_le_bytes(data.get(slot..)?.get(..4)?.try_into().ok()?);
                let target = table.start.checked_add_signed(rel as isize)?;
                (target < data.len()).then_some(target)
            })
        })
}

/// The caller selects its SCN1 discovery policy and search limits.
pub(crate) fn layer_offsets(
    data: &[u8],
    scn: usize,
    group_limit: usize,
    layer_limit: usize,
) -> impl Iterator<Item = usize> + '_ {
    scn.checked_add(8)
        .and_then(|body| Table::read(data, body, 0, GROUP_SIZE, group_limit))
        .into_iter()
        .flat_map(Table::offsets)
        .flat_map(move |group| member_offsets(data, group, layer_limit))
}
