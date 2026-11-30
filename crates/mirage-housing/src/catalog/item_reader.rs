use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;

use crate::assets::FastSqPack;
use crate::assets::exd_fast::{ExdRowView, ExhLang, iter_exd_page_rows, pick_sheet_lang, read_exh};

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
