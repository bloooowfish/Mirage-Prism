use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::catalog::HousingCatalog;
use crate::editor::document::PresetDocument;
use crate::editor::makeplace::{decode_preset_json as decode_mp_or_legacy, encode_makeplace_json};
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
    let mut out = String::from("kind,id,item_id,stain_id,name,stain_name,count\n");
    for row in &list.items {
        let name = csv_escape(&resolve_item_name(row.catalog_id, row.item_id));
        let stain_name = csv_escape(&resolve_stain_name(row.stain));
        let _ = writeln!(
            out,
            "furniture,{},{},{},{name},{stain_name},{}",
            row.catalog_id, row.item_id, row.stain, row.count
        );
    }
    for (&stain, &count) in &list.stains {
        let stain_name = csv_escape(&resolve_stain_name(stain));
        let _ = writeln!(
            out,
            "dye,{stain},0,{stain},{stain_name},{stain_name},{count}"
        );
    }
    out
}

pub fn export_shopping_markdown(
    list: &ShoppingList,
    resolve_item_name: impl Fn(u16, u32) -> String,
    resolve_stain_name: impl Fn(u8) -> String,
) -> String {
    let mut out = format!(
        "# {} — Shopping List ({:?})\n\n",
        list.preset_name, list.scope
    );
    out.push_str("## Furniture\n| Item | Stain | Count |\n|---|---|---:|\n");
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
        out.push_str("\n## Dyes\n| Dye | Count |\n|---|---:|\n");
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
