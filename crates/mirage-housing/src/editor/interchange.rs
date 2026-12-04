use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::catalog::HousingCatalog;
use crate::editor::document::PresetDocument;
use crate::editor::makeplace::{decode_preset_json as decode_mp_or_legacy, encode_makeplace_json};
pub use crate::editor::shopping::{
    ShoppingItemKind, ShoppingItemRow, ShoppingList, build_shopping_list, encode_teamcraft_import,
    export_shopping_text_checklist, export_shopping_text_checklist_for_lang, teamcraft_import_url,
};
pub use crate::editor::shopping_html::{
    export_shopping_html_checklist, export_shopping_html_checklist_for_lang,
};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_bytes_decode_handles_utf8_and_utf16_boms() {
        let utf8_bom = b"\xEF\xBB\xBF{\"name\":\"Cafe\"}";
        assert_eq!(
            decode_json_text_bytes(utf8_bom).unwrap(),
            "{\"name\":\"Cafe\"}"
        );

        let utf16le: Vec<u8> = std::iter::once(0xFEFFu16)
            .chain("{\"name\":\"カフェ\"}".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            decode_json_text_bytes(&utf16le).unwrap(),
            "{\"name\":\"カフェ\"}"
        );
    }
}
