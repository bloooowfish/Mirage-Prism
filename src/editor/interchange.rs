use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::catalog::HousingCatalog;
use crate::editor::document::PresetDocument;
use crate::editor::makeplace::{decode_preset_json as decode_mp_or_legacy, encode_makeplace_json};
use crate::i18n::UiLanguage;
use crate::scene::ids::ZoneScope;

/// Decodes preset JSON bytes saved in UTF-8 (with or without BOM) or UTF-16LE/BE
/// (such as ReMakePlace/UE saves that write UTF-16LE BOM when non-ASCII names appear).
pub fn decode_json_text_bytes(bytes: &[u8]) -> Result<String> {
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => decode_utf16_bytes(rest, true)?,
        [0xFE, 0xFF, rest @ ..] => decode_utf16_bytes(rest, false)?,
        [0xEF, 0xBB, 0xBF, rest @ ..] => {
            String::from_utf8(rest.to_vec()).context("Decoding UTF-8 preset JSON")?
        }
        [b'{', 0x00, ..] if bytes.len() >= 4 && bytes.len().is_multiple_of(2) => {
            decode_utf16_bytes(bytes, true)?
        }
        [0x00, b'{', ..] if bytes.len() >= 4 && bytes.len().is_multiple_of(2) => {
            decode_utf16_bytes(bytes, false)?
        }
        _ => String::from_utf8(bytes.to_vec()).context("Decoding UTF-8 preset JSON")?,
    };
    Ok(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned())
}

fn decode_utf16_bytes(bytes: &[u8], little_endian: bool) -> Result<String> {
    if !bytes.len().is_multiple_of(2) {
        bail!("Invalid UTF-16 preset JSON byte length");
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16(&units).context("Decoding UTF-16 preset JSON")
}

pub fn read_preset_json_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("Reading preset {}", path.display()))?;
    decode_json_text_bytes(&bytes).with_context(|| format!("Decoding preset {}", path.display()))
}

pub trait PresetCodec {
    fn encode(&self, doc: &PresetDocument) -> Result<String>;
    fn decode(&self, raw: &str) -> Result<PresetDocument>;
}

pub fn encode_preset_json(
    doc: &PresetDocument,
    catalog: Option<&HousingCatalog>,
) -> Result<String> {
    encode_makeplace_json(doc, catalog)
}

pub fn decode_preset_json(
    raw: &str,
    fallback_name: Option<&str>,
    catalog: Option<&HousingCatalog>,
) -> Result<PresetDocument> {
    decode_mp_or_legacy(raw, fallback_name, catalog)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NativeMprismCodec;

impl PresetCodec for NativeMprismCodec {
    fn encode(&self, doc: &PresetDocument) -> Result<String> {
        encode_makeplace_json(doc, None)
    }

    fn decode(&self, raw: &str) -> Result<PresetDocument> {
        decode_mp_or_legacy(raw, None, None)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShoppingItemRow {
    pub catalog_id: u16,
    pub item_id: u32,
    pub stain: u8,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShoppingList {
    pub preset_name: String,
    pub scope: ZoneScope,
    pub items: Vec<ShoppingItemRow>,
    pub stains: BTreeMap<u8, usize>,
}

pub fn build_shopping_list(doc: &PresetDocument, scope: ZoneScope) -> ShoppingList {
    let mut item_counts: BTreeMap<(u16, u32, u8), usize> = BTreeMap::new();
    let mut stain_counts: BTreeMap<u8, usize> = BTreeMap::new();

    for obj in doc.scope_objects(scope) {
        *item_counts
            .entry((obj.catalog_id, obj.item_id, obj.stain))
            .or_insert(0) += 1;
        if obj.stain > 0 {
            *stain_counts.entry(obj.stain).or_insert(0) += 1;
        }
    }
    let items = item_counts
        .into_iter()
        .map(|((catalog_id, item_id, stain), count)| ShoppingItemRow {
            catalog_id,
            item_id,
            stain,
            count,
        })
        .collect();
    ShoppingList {
        preset_name: doc.meta.name.clone(),
        scope,
        items,
        stains: stain_counts,
    }
}

pub fn export_shopping_csv(
    list: &ShoppingList,
    resolve_item_name: impl Fn(u16, u32) -> String,
    resolve_stain_name: impl Fn(u8) -> String,
) -> String {
    export_shopping_csv_for_lang(list, UiLanguage::En, resolve_item_name, resolve_stain_name)
}

pub fn export_shopping_csv_for_lang(
    list: &ShoppingList,
    lang: UiLanguage,
    resolve_item_name: impl Fn(u16, u32) -> String,
    resolve_stain_name: impl Fn(u8) -> String,
) -> String {
    let header = lang.pick(
        "구분,카탈로그_ID,아이템_ID,염색_ID,이름,염색명,수량\n",
        "kind,id,item_id,stain_id,name,stain_name,count\n",
        "種別,カタログID,アイテムID,染色ID,名前,染色名,数量\n",
    );
    let furniture_kind = lang.pick("가구", "furniture", "家具");
    let dye_kind = lang.pick("염료", "dye", "カララント");
    let mut out = String::from(header);
    for row in &list.items {
        let name = csv_escape(&resolve_item_name(row.catalog_id, row.item_id));
        let stain_name = csv_escape(&resolve_stain_name(row.stain));
        let _ = writeln!(
            out,
            "{furniture_kind},{},{},{},{name},{stain_name},{}",
            row.catalog_id, row.item_id, row.stain, row.count
        );
    }
    for (&stain, &count) in &list.stains {
        let stain_name = csv_escape(&resolve_stain_name(stain));
        let _ = writeln!(
            out,
            "{dye_kind},{stain},0,{stain},{stain_name},{stain_name},{count}"
        );
    }
    out
}

pub fn export_shopping_markdown(
    list: &ShoppingList,
    resolve_item_name: impl Fn(u16, u32) -> String,
    resolve_stain_name: impl Fn(u8) -> String,
) -> String {
    export_shopping_markdown_for_lang(list, UiLanguage::En, resolve_item_name, resolve_stain_name)
}

pub fn export_shopping_markdown_for_lang(
    list: &ShoppingList,
    lang: UiLanguage,
    resolve_item_name: impl Fn(u16, u32) -> String,
    resolve_stain_name: impl Fn(u8) -> String,
) -> String {
    let title_label = lang.pick("쇼핑 리스트", "Shopping List", "買物リスト");
    let scope_label = match list.scope {
        ZoneScope::Interior => lang.pick("실내", "Interior", "室内"),
        ZoneScope::Exterior => lang.pick("실외", "Exterior", "庭"),
    };
    let mut out = format!("# {} — {title_label} ({scope_label})\n\n", list.preset_name);
    out.push_str(lang.pick(
        "## 가구\n| 가구 | 염색 | 수량 |\n|---|---|---:|\n",
        "## Furniture\n| Item | Stain | Count |\n|---|---|---:|\n",
        "## 家具\n| 家具 | 染色 | 数量 |\n|---|---|---:|\n",
    ));
    for row in &list.items {
        let name = resolve_item_name(row.catalog_id, row.item_id);
        let stain = if row.stain == 0 {
            "-".to_owned()
        } else {
            resolve_stain_name(row.stain)
        };
        let _ = writeln!(out, "| {name} | {stain} | {} |", row.count);
    }
    if !list.stains.is_empty() {
        out.push_str(lang.pick(
            "\n## 염료\n| 염료 | 수량 |\n|---|---:|\n",
            "\n## Dyes\n| Dye | Count |\n|---|---:|\n",
            "\n## カララント\n| カララント | 数量 |\n|---|---:|\n",
        ));
        for (&stain, &count) in &list.stains {
            let _ = writeln!(out, "| {} | {count} |", resolve_stain_name(stain));
        }
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_list(scope: ZoneScope) -> ShoppingList {
        let mut stains = BTreeMap::new();
        stains.insert(5, 2);
        ShoppingList {
            preset_name: "Tea House".to_owned(),
            scope,
            items: vec![
                ShoppingItemRow {
                    catalog_id: 10,
                    item_id: 100,
                    stain: 0,
                    count: 1,
                },
                ShoppingItemRow {
                    catalog_id: 10,
                    item_id: 100,
                    stain: 5,
                    count: 2,
                },
            ],
            stains,
        }
    }

    #[test]
    fn shopping_csv_delegates_to_english_and_localizes_ko_ja() {
        let list = sample_list(ZoneScope::Interior);
        let item = |cat: u16, _item: u32| format!("Item, #{cat}");
        let stain = |s: u8| {
            if s == 0 {
                "None".to_owned()
            } else {
                format!("Dye {s}")
            }
        };

        let default_csv = export_shopping_csv(&list, item, stain);
        let en_csv = export_shopping_csv_for_lang(&list, UiLanguage::En, item, stain);
        assert_eq!(default_csv, en_csv);
        assert!(en_csv.starts_with("kind,id,item_id,stain_id,name,stain_name,count\n"));
        assert!(en_csv.contains("furniture,10,100,5,\"Item, #10\",Dye 5,2"));
        assert!(en_csv.contains("dye,5,0,5,Dye 5,Dye 5,2"));

        let ko_csv = export_shopping_csv_for_lang(&list, UiLanguage::Ko, item, stain);
        assert!(ko_csv.starts_with("구분,카탈로그_ID,아이템_ID,염색_ID,이름,염색명,수량\n"));
        assert!(ko_csv.contains("가구,10,100,5,\"Item, #10\",Dye 5,2"));
        assert!(ko_csv.contains("염료,5,0,5,Dye 5,Dye 5,2"));

        let ja_csv = export_shopping_csv_for_lang(&list, UiLanguage::Ja, item, stain);
        assert!(ja_csv.starts_with("種別,カタログID,アイテムID,染色ID,名前,染色名,数量\n"));
        assert!(ja_csv.contains("家具,10,100,5,\"Item, #10\",Dye 5,2"));
        assert!(ja_csv.contains("カララント,5,0,5,Dye 5,Dye 5,2"));
    }

    #[test]
    fn shopping_markdown_delegates_to_english_and_localizes_ko_ja() {
        let int_list = sample_list(ZoneScope::Interior);
        let ext_list = sample_list(ZoneScope::Exterior);
        let item = |cat: u16, _item: u32| format!("Item #{cat}");
        let stain = |s: u8| format!("Dye {s}");

        let default_md = export_shopping_markdown(&int_list, item, stain);
        let en_md = export_shopping_markdown_for_lang(&int_list, UiLanguage::En, item, stain);
        assert_eq!(default_md, en_md);
        assert!(en_md.contains("# Tea House — Shopping List (Interior)"));
        assert!(en_md.contains("## Furniture\n| Item | Stain | Count |"));
        assert!(en_md.contains("\n## Dyes\n| Dye | Count |"));

        let ko_md = export_shopping_markdown_for_lang(&int_list, UiLanguage::Ko, item, stain);
        assert!(ko_md.contains("# Tea House — 쇼핑 리스트 (실내)"));
        assert!(ko_md.contains("## 가구\n| 가구 | 염색 | 수량 |"));
        assert!(ko_md.contains("\n## 염료\n| 염료 | 수량 |"));

        let ja_md = export_shopping_markdown_for_lang(&ext_list, UiLanguage::Ja, item, stain);
        assert!(ja_md.contains("# Tea House — 買物リスト (庭)"));
        assert!(ja_md.contains("## 家具\n| 家具 | 染色 | 数量 |"));
        assert!(ja_md.contains("\n## カララント\n| カララント | 数量 |"));
    }
}
