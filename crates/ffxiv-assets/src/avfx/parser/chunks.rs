use super::read_i32_le;

/// Decoded 4-byte-aligned AVFX sub-chunk header and clamped payload slice.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AvfxChunk<'a> {
    pub(crate) tag: [u8; 4],
    tag_len: u8,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) payload: &'a [u8],
}

impl AvfxChunk<'_> {
    pub(crate) fn tag_str(&self) -> &str {
        std::str::from_utf8(&self.tag[..usize::from(self.tag_len)]).unwrap_or("")
    }

    pub(crate) fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }
}

/// Iterates 4-byte-aligned AVFX sub-chunks within `data[start..end]`.
pub(crate) fn iter_chunks(
    data: &[u8],
    start: usize,
    end: usize,
) -> impl Iterator<Item = AvfxChunk<'_>> {
    let end = end.min(data.len());
    let mut pos = start.min(end);
    std::iter::from_fn(move || {
        if pos + 8 > end {
            return None;
        }
        let sz_i = read_i32_le(data, pos + 4)?;
        if sz_i < 0 {
            return None;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let pe = ps.saturating_add(sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);
        let mut tag = [0u8; 4];
        let mut tag_len = 0usize;
        for &b in data[pos..pos + 4].iter().rev() {
            if b != 0 && b.is_ascii_graphic() {
                tag[tag_len] = b;
                tag_len += 1;
            }
        }
        let chunk = AvfxChunk {
            tag,
            tag_len: tag_len as u8,
            start: ps,
            end: pe,
            payload: &data[ps..pe],
        };
        pos = if next_pos <= pos { end } else { next_pos };
        Some(chunk)
    })
}
