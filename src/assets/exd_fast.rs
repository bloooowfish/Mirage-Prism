use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use crate::assets::{FastSqPack, SqPackReaderPool};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum ExhLang {
    None = 0,
    Ja = 1,
    En = 2,
    De = 3,
    Fr = 4,
    Chs = 5,
    Ko = 7,
    Tc = 8,
}

impl ExhLang {
    pub fn from_u16(raw: u16) -> Option<Self> {
        match raw {
            0 => Some(Self::None),
            1 => Some(Self::Ja),
            2 => Some(Self::En),
            3 => Some(Self::De),
            4 => Some(Self::Fr),
            5 => Some(Self::Chs),
            7 => Some(Self::Ko),
            8 => Some(Self::Tc),
            _ => None,
        }
    }

    pub const fn exd_suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Ja => "_ja",
            Self::En => "_en",
            Self::De => "_de",
            Self::Fr => "_fr",
            Self::Chs => "_chs",
            Self::Ko => "_ko",
            Self::Tc => "_tc",
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ja => "ja",
            Self::En => "en",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Chs => "chs",
            Self::Ko => "ko",
            Self::Tc => "tc",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::None => "Default",
            Self::Ja => "日本語 (JA)",
            Self::En => "English (EN)",
            Self::De => "Deutsch (DE)",
            Self::Fr => "Français (FR)",
            Self::Chs => "简体中文 (CHS)",
            Self::Ko => "한국어 (KO)",
            Self::Tc => "繁體中文 (TC)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExhColumn {
    pub data_type: u16,
    pub offset: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct ExhPage {
    pub start_id: u32,
    pub row_count: u32,
}

#[derive(Clone, Debug)]
pub struct ExhHeaderInfo {
    pub row_size: u16,
    pub row_kind: u8,
    pub columns: Vec<ExhColumn>,
    pub pages: Vec<ExhPage>,
    pub languages: Vec<ExhLang>,
}

fn be_u16(b: &[u8], off: usize) -> Result<u16> {
    let arr: [u8; 2] = b
        .get(off..off + 2)
        .context("EXH/EXD EOF (u16)")?
        .try_into()?;
    Ok(u16::from_be_bytes(arr))
}

fn be_u32(b: &[u8], off: usize) -> Result<u32> {
    let arr: [u8; 4] = b
        .get(off..off + 4)
        .context("EXH/EXD EOF (u32)")?
        .try_into()?;
    Ok(u32::from_be_bytes(arr))
}

fn be_u64(b: &[u8], off: usize) -> Result<u64> {
    let arr: [u8; 8] = b
        .get(off..off + 8)
        .context("EXH/EXD EOF (u64)")?
        .try_into()?;
    Ok(u64::from_be_bytes(arr))
}

fn be_f32(b: &[u8], off: usize) -> Result<f32> {
    Ok(f32::from_bits(be_u32(b, off)?))
}

fn le_u16(b: &[u8], off: usize) -> Result<u16> {
    let arr: [u8; 2] = b
        .get(off..off + 2)
        .context("EXH/EXD EOF (le u16)")?
        .try_into()?;
    Ok(u16::from_le_bytes(arr))
}

pub fn parse_exh(bytes: &[u8]) -> Result<ExhHeaderInfo> {
    if bytes.len() < 0x20 || &bytes[0..4] != b"EXHF" {
        return Err(crate::logging::ClassifiedError::new(
            "invalid_exh_header",
            "Invalid EXHF header",
        )
        .into());
    }
    let row_size = be_u16(bytes, 0x06)?;
    let col_cnt = usize::from(be_u16(bytes, 0x08)?);
    let page_cnt = usize::from(be_u16(bytes, 0x0A)?);
    let lang_cnt = usize::from(be_u16(bytes, 0x0C)?);
    let row_kind = bytes[0x11];

    let mut pos = 0x20;
    let mut columns = Vec::with_capacity(col_cnt);
    for _ in 0..col_cnt {
        let data_type = be_u16(bytes, pos)?;
        let offset = be_u16(bytes, pos + 2)?;
        columns.push(ExhColumn { data_type, offset });
        pos += 4;
    }
    let mut pages = Vec::with_capacity(page_cnt);
    for _ in 0..page_cnt {
        let start_id = be_u32(bytes, pos)?;
        let row_count = be_u32(bytes, pos + 4)?;
        pages.push(ExhPage {
            start_id,
            row_count,
        });
        pos += 8;
    }
    let mut languages = Vec::with_capacity(lang_cnt);
    for _ in 0..lang_cnt {
        let code = le_u16(bytes, pos)?;
        if let Some(lang) = ExhLang::from_u16(code) {
            languages.push(lang);
        }
        pos += 2;
    }
    Ok(ExhHeaderInfo {
        row_size,
        row_kind,
        columns,
        pages,
        languages,
    })
}

pub fn read_exh(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    sheet: &str,
) -> Result<ExhHeaderInfo> {
    let path = format!("exd/{}.exh", sheet.to_ascii_lowercase());
    let bytes = fast
        .read_with_pool(&path, pool)
        .with_context(|| format!("Reading EXH {path}"))?;
    parse_exh(&bytes)
}

pub fn detect_available_languages(fast: &FastSqPack, pool: &mut SqPackReaderPool) -> Vec<ExhLang> {
    let Ok(exh) = read_exh(fast, pool, "Item") else {
        return Vec::new();
    };
    let start_id = exh.pages.first().map_or(0, |p| p.start_id);
    exh.languages
        .into_iter()
        .filter(|&lang| {
            let path = format!("exd/item_{start_id}{}.exd", lang.exd_suffix());
            fast.exists(&path)
        })
        .collect()
}

pub struct ExdRowView<'a> {
    exh: &'a ExhHeaderInfo,
    page: &'a [u8],
    row_off: usize,
}

impl<'a> ExdRowView<'a> {
    fn col(&self, idx: usize) -> Option<ExhColumn> {
        self.exh.columns.get(idx).copied()
    }

    pub fn u8(&self, idx: usize) -> u8 {
        let Some(c) = self.col(idx) else { return 0 };
        self.page
            .get(self.row_off + usize::from(c.offset))
            .copied()
            .unwrap_or(0)
    }

    pub fn u16(&self, idx: usize) -> u16 {
        let Some(c) = self.col(idx) else { return 0 };
        let off = self.row_off + usize::from(c.offset);
        match c.data_type {
            0x02 | 0x03 => u16::from(self.page.get(off).copied().unwrap_or(0)),
            0x04 | 0x05 => be_u16(self.page, off).unwrap_or(0),
            0x06 | 0x07 => u16::try_from(be_u32(self.page, off).unwrap_or(0)).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn u32(&self, idx: usize) -> u32 {
        let Some(c) = self.col(idx) else { return 0 };
        let off = self.row_off + usize::from(c.offset);
        match c.data_type {
            0x02 | 0x03 => u32::from(self.page.get(off).copied().unwrap_or(0)),
            0x04 | 0x05 => u32::from(be_u16(self.page, off).unwrap_or(0)),
            0x06 | 0x07 => be_u32(self.page, off).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn i32(&self, idx: usize) -> i32 {
        let Some(c) = self.col(idx) else { return 0 };
        let off = self.row_off + usize::from(c.offset);
        match c.data_type {
            0x02 => i32::from(self.page.get(off).copied().unwrap_or(0) as i8),
            0x03 => i32::from(self.page.get(off).copied().unwrap_or(0)),
            0x04 => i32::from(be_u16(self.page, off).unwrap_or(0) as i16),
            0x05 => i32::from(be_u16(self.page, off).unwrap_or(0)),
            0x06 | 0x07 => be_u32(self.page, off).unwrap_or(0) as i32,
            _ => 0,
        }
    }

    pub fn u64(&self, idx: usize) -> u64 {
        let Some(c) = self.col(idx) else { return 0 };
        let off = self.row_off + usize::from(c.offset);
        match c.data_type {
            0x02 | 0x03 => u64::from(self.page.get(off).copied().unwrap_or(0)),
            0x04 | 0x05 => u64::from(be_u16(self.page, off).unwrap_or(0)),
            0x06 | 0x07 => u64::from(be_u32(self.page, off).unwrap_or(0)),
            0x0A..=0x0C => be_u64(self.page, off).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn f32(&self, idx: usize) -> f32 {
        let Some(c) = self.col(idx) else {
            return 0.0;
        };
        let off = self.row_off + usize::from(c.offset);
        match c.data_type {
            0x09 => be_f32(self.page, off).unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn bool_flag(&self, idx: usize) -> bool {
        let Some(c) = self.col(idx) else {
            return false;
        };
        let Some(&b) = self.page.get(self.row_off + usize::from(c.offset)) else {
            return false;
        };
        match c.data_type {
            0x01 => b != 0,
            0x19..=0x20 => {
                let bit = c.data_type - 0x19;
                (b & (1 << bit)) != 0
            }
            _ => false,
        }
    }

    pub fn string(&self, idx: usize) -> String {
        let Some(c) = self.col(idx) else {
            return String::new();
        };
        if c.data_type != 0x00 {
            return String::new();
        }
        let Ok(rel) = be_u32(self.page, self.row_off + usize::from(c.offset)) else {
            return String::new();
        };
        let str_base = self.row_off + usize::from(self.exh.row_size) + rel as usize;
        let Some(tail) = self.page.get(str_base..) else {
            return String::new();
        };
        let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
        decode_sestring_plain(&tail[..end])
    }
}

/// Strips FFXIV SeString control payloads (`0x02 <type> <varlen> <data> 0x03`) into plain UTF-8 text.
pub fn decode_sestring_plain(raw: &[u8]) -> String {
    let mut text_bytes = Vec::with_capacity(raw.len());
    let mut pos = 0usize;
    while pos < raw.len() {
        let b = raw[pos];
        if b == 0x02 {
            pos += 1;
            let Some(&chunk_type) = raw.get(pos) else {
                break;
            };
            pos += 1;
            let payload_len = read_sestring_int(raw, &mut pos) as usize;
            pos = pos.saturating_add(payload_len).min(raw.len());
            if raw.get(pos) == Some(&0x03) {
                pos += 1;
            }
            if chunk_type == 0x10 {
                text_bytes.push(b' ');
            } else if chunk_type == 0x1F {
                text_bytes.push(b'-');
            }
            continue;
        }
        text_bytes.push(b);
        pos += 1;
    }
    String::from_utf8_lossy(&text_bytes).into_owned()
}

fn read_sestring_int(raw: &[u8], pos: &mut usize) -> u32 {
    let Some(&marker) = raw.get(*pos) else {
        return 0;
    };
    *pos += 1;
    if marker < 0xD0 {
        return u32::from(marker.saturating_sub(1));
    }
    let mask = marker.wrapping_add(1) & 0x0F;
    let mut buf = [0u8; 4];
    for i in (0..4).rev() {
        if (mask & (1 << i)) != 0 {
            let Some(&byte) = raw.get(*pos) else {
                break;
            };
            *pos += 1;
            buf[i] = byte;
        }
    }
    u32::from_le_bytes(buf)
}

pub fn iter_exd_page_rows(
    exh: &ExhHeaderInfo,
    page: &[u8],
    mut visit: impl FnMut(u32, ExdRowView<'_>),
) -> Result<()> {
    if exh.row_kind != 1 {
        bail!(
            "fast EXD reader expects single-row sheet (kind={})",
            exh.row_kind
        );
    }
    if page.len() < 0x20 || &page[0..4] != b"EXDF" {
        return Err(
            crate::logging::ClassifiedError::new("invalid_exd_page", "Invalid EXDF page").into(),
        );
    }
    let offset_table_bytes = usize::try_from(be_u32(page, 0x08)?)?;
    let mut off = 0x20usize;
    let end = (0x20 + offset_table_bytes).min(page.len());
    while off + 8 <= end {
        let row_id = be_u32(page, off)?;
        let sec_off = usize::try_from(be_u32(page, off + 4)?)?;
        let row_off = sec_off + 6;
        if row_off + usize::from(exh.row_size) <= page.len() {
            visit(row_id, ExdRowView { exh, page, row_off });
        }
        off += 8;
    }
    Ok(())
}

pub fn read_sheet_rows(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    sheet: &str,
    preferred_lang: ExhLang,
    mut visit: impl FnMut(u32, ExdRowView<'_>),
) -> Result<ExhLang> {
    let exh = read_exh(fast, pool, sheet)?;
    let lang = pick_sheet_lang(&exh, preferred_lang);
    let lower = sheet.to_ascii_lowercase();
    for page_def in &exh.pages {
        let path = format!("exd/{lower}_{}{}.exd", page_def.start_id, lang.exd_suffix());
        let Ok(page) = fast.read_with_pool(&path, pool) else {
            continue;
        };
        iter_exd_page_rows(&exh, &page, &mut visit)?;
    }
    Ok(lang)
}

/// Iterates all `(row_id, subrow_id, view)` entries in an EXDF page for a subrow sheet
/// (`exh.row_kind == 2`, e.g. `HousingEmploymentNpcList`).
pub fn iter_exd_page_subrows(
    exh: &ExhHeaderInfo,
    page: &[u8],
    mut visit: impl FnMut(u32, u16, ExdRowView<'_>),
) -> Result<()> {
    if exh.row_kind != 2 {
        bail!(
            "fast EXD subrow reader expects subrow sheet (kind={})",
            exh.row_kind
        );
    }
    if page.len() < 0x20 || &page[0..4] != b"EXDF" {
        bail!("Invalid EXDF subrow page header");
    }
    let offset_table_bytes = usize::try_from(be_u32(page, 0x08)?)?;
    let row_size = usize::from(exh.row_size);
    let subrow_stride = 2usize
        .checked_add(row_size)
        .context("EXD subrow stride overflow")?;
    let mut off = 0x20usize;
    let end = (0x20 + offset_table_bytes).min(page.len());
    while off + 8 <= end {
        let row_id = be_u32(page, off)?;
        let sec_off = usize::try_from(be_u32(page, off + 4)?)?;
        if sec_off + 6 <= page.len() {
            let data_size = usize::try_from(be_u32(page, sec_off)?)?;
            let subrow_count = usize::from(be_u16(page, sec_off + 4)?);
            let data_start = sec_off + 6;
            let data_end = data_start.saturating_add(data_size).min(page.len());
            for sub_idx in 0..subrow_count {
                let entry_off = data_start + sub_idx * subrow_stride;
                let row_off = entry_off + 2;
                if row_off + row_size > data_end {
                    break;
                }
                let subrow_id = be_u16(page, entry_off)?;
                visit(row_id, subrow_id, ExdRowView { exh, page, row_off });
            }
        }
        off += 8;
    }
    Ok(())
}

/// Reads all pages of a subrow Excel sheet (`exh.row_kind == 2`), invoking `visit(row_id, subrow_id, view)`.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Consumed by M2-B/M3 EXD readers")
)]
pub fn read_sheet_subrows(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    sheet: &str,
    preferred_lang: ExhLang,
    mut visit: impl FnMut(u32, u16, ExdRowView<'_>),
) -> Result<ExhLang> {
    let exh = read_exh(fast, pool, sheet)?;
    let lang = pick_sheet_lang(&exh, preferred_lang);
    let lower = sheet.to_ascii_lowercase();
    for page_def in &exh.pages {
        let path = format!("exd/{lower}_{}{}.exd", page_def.start_id, lang.exd_suffix());
        let Ok(page) = fast.read_with_pool(&path, pool) else {
            continue;
        };
        iter_exd_page_subrows(&exh, &page, &mut visit)?;
    }
    Ok(lang)
}

/// Returns the EXH page definition whose ID range can contain `target_row_id`.
#[must_use]
pub fn find_page_for_row(exh: &ExhHeaderInfo, target_row_id: u32) -> Option<ExhPage> {
    let idx = exh
        .pages
        .partition_point(|p| p.start_id <= target_row_id)
        .checked_sub(1)?;
    exh.pages.get(idx).copied()
}

/// Binary-searches a single-row (`row_kind == 1`) EXDF page for `target_row_id`.
pub fn find_exd_page_row<T>(
    exh: &ExhHeaderInfo,
    page: &[u8],
    target_row_id: u32,
    visit: impl FnOnce(ExdRowView<'_>) -> T,
) -> Result<Option<T>> {
    if exh.row_kind != 1 {
        bail!(
            "fast EXD single-row lookup expects single-row sheet (kind={})",
            exh.row_kind
        );
    }
    if page.len() < 0x20 || &page[0..4] != b"EXDF" {
        bail!("Invalid EXDF page header");
    }
    let offset_table_bytes = usize::try_from(be_u32(page, 0x08)?)?;
    let end = (0x20 + offset_table_bytes).min(page.len());
    let entry_count = end.saturating_sub(0x20) / 8;

    let mut lo = 0usize;
    let mut hi = entry_count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let off = 0x20 + mid * 8;
        let row_id = be_u32(page, off)?;
        match row_id.cmp(&target_row_id) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let sec_off = usize::try_from(be_u32(page, off + 4)?)?;
                let row_off = sec_off + 6;
                if row_off + usize::from(exh.row_size) > page.len() {
                    return Ok(None);
                }
                return Ok(Some(visit(ExdRowView { exh, page, row_off })));
            }
        }
    }
    Ok(None)
}

/// Reads only the single EXD page containing `target_row_id` and decodes that row.
pub fn read_sheet_row<T>(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    sheet: &str,
    preferred_lang: ExhLang,
    target_row_id: u32,
    visit: impl FnOnce(ExdRowView<'_>) -> T,
) -> Result<Option<T>> {
    let exh = read_exh(fast, pool, sheet)?;
    let Some(page_def) = find_page_for_row(&exh, target_row_id) else {
        return Ok(None);
    };
    let lang = pick_sheet_lang(&exh, preferred_lang);
    let lower = sheet.to_ascii_lowercase();
    let path = format!("exd/{lower}_{}{}.exd", page_def.start_id, lang.exd_suffix());
    let Ok(page) = fast.read_with_pool(&path, pool) else {
        return Ok(None);
    };
    find_exd_page_row(&exh, &page, target_row_id, visit)
}

pub fn pick_sheet_lang(exh: &ExhHeaderInfo, preferred: ExhLang) -> ExhLang {
    if exh.languages.contains(&preferred) {
        return preferred;
    }
    for fallback in [ExhLang::None, ExhLang::En, ExhLang::Ja] {
        if exh.languages.contains(&fallback) {
            return fallback;
        }
    }
    exh.languages.first().copied().unwrap_or(ExhLang::None)
}

#[derive(Clone, Debug)]
pub struct RawItemRow {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub icon_id: u32,
    pub filter_group: u8,
    pub additional_data: u32,
    pub ui_category: u8,
    pub subcategory_sort: u16,
    pub dye_count: u8,
}

/// Scans `Item` pages across up to 4 threads, decoding only housing-relevant rows and 8 columns.
pub fn read_housing_items_parallel(
    fast: &Arc<FastSqPack>,
    lang: ExhLang,
    explicit_ids: &HashSet<u32>,
) -> Result<HashMap<u32, RawItemRow>> {
    let mut pool = fast.new_reader_pool();
    let exh = read_exh(fast, &mut pool, "Item")?;
    let active_lang = pick_sheet_lang(&exh, lang);
    let page_paths: Vec<String> = exh
        .pages
        .iter()
        .map(|p| format!("exd/item_{}{}.exd", p.start_id, active_lang.exd_suffix()))
        .collect();
    if page_paths.is_empty() {
        return Ok(HashMap::new());
    }

    let workers = page_paths.len().min(4);
    let chunk_size = page_paths.len().div_ceil(workers);
    let results: Result<Vec<Vec<RawItemRow>>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in page_paths.chunks(chunk_size) {
            let fast_ref = Arc::clone(fast);
            let exh_ref = &exh;
            handles.push(scope.spawn(move || {
                let mut local_pool = fast_ref.new_reader_pool();
                let mut rows = Vec::with_capacity(1400);
                for path in chunk {
                    let Ok(page) = fast_ref.read_with_pool(path, &mut local_pool) else {
                        continue;
                    };
                    iter_exd_page_rows(exh_ref, &page, |row_id, row| {
                        if let Some(item) = decode_item_if_housing(row_id, &row, explicit_ids) {
                            rows.push(item);
                        }
                    })?;
                }
                Ok::<_, anyhow::Error>(rows)
            }));
        }
        let mut collected = Vec::with_capacity(handles.len());
        for h in handles {
            collected.push(
                h.join()
                    .map_err(|_| anyhow::anyhow!("Item EXD worker thread panicked"))??,
            );
        }
        Ok(collected)
    });

    let est_rows = exh
        .pages
        .iter()
        .map(|p| p.row_count as usize)
        .sum::<usize>()
        .min(6000);
    let mut map = HashMap::with_capacity(est_rows);
    for chunk in results? {
        for item in chunk {
            map.insert(item.id, item);
        }
    }
    Ok(map)
}

fn decode_item_if_housing(
    row_id: u32,
    row: &ExdRowView<'_>,
    explicit_ids: &HashSet<u32>,
) -> Option<RawItemRow> {
    let filter_group = row.u8(13);
    let ui_category = row.u8(15);
    let is_housing_cat = matches!(filter_group, 14 | 15 | 33 | 34)
        || matches!(ui_category, 47 | 55 | 57 | 61 | 65..=80 | 95);
    if !is_housing_cat && !explicit_ids.contains(&row_id) {
        return None;
    }
    Some(RawItemRow {
        id: row_id,
        name: row.string(9),
        description: row.string(8),
        icon_id: row.u32(10),
        filter_group,
        additional_data: row.u32(14),
        ui_category,
        subcategory_sort: row.u16(19),
        dye_count: row.u8(28),
    })
}
