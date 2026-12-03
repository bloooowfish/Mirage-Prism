use anyhow::{Context, Result};

use crate::assets::{read_u8, read_u32};

#[derive(Clone, Debug)]
pub struct DxbcInputElement {
    pub semantic_name: String,
    pub semantic_index: u32,
    pub system_value_type: u32,
    pub component_type: u32,
}

pub fn parse_dxbc_isgn(dxbc: &[u8]) -> Result<Vec<DxbcInputElement>> {
    if dxbc.len() < 32 || &dxbc[0..4] != b"DXBC" {
        return Err(
            crate::diag::CoreError::new("invalid_dxbc_header", "Invalid DXBC bytecode").into(),
        );
    }
    let chunk_count = read_u32(dxbc, 28)? as usize;
    for i in 0..chunk_count {
        let off = read_u32(dxbc, 32 + i * 4)? as usize;
        if off + 8 > dxbc.len() {
            continue;
        }
        let fourcc = &dxbc[off..off + 4];
        let size = read_u32(dxbc, off + 4)? as usize;
        if fourcc == b"ISGN" {
            let payload = dxbc
                .get(off + 8..off + 8 + size)
                .context("ISGN chunk out of bounds")?;
            let count = read_u32(payload, 0)? as usize;
            let mut elems = Vec::with_capacity(count);
            for ei in 0..count {
                let rec = 8 + ei * 24;
                let name_off = read_u32(payload, rec)? as usize;
                let semantic_index = read_u32(payload, rec + 4)?;
                let system_value_type = read_u32(payload, rec + 8)?;
                let component_type = read_u32(payload, rec + 12)?;
                let mut name_end = name_off;
                while name_end < payload.len() && read_u8(payload, name_end)? != 0 {
                    name_end += 1;
                }
                let semantic_name =
                    String::from_utf8_lossy(payload.get(name_off..name_end).unwrap_or(b""))
                        .into_owned();
                elems.push(DxbcInputElement {
                    semantic_name,
                    semantic_index,
                    system_value_type,
                    component_type,
                });
            }
            return Ok(elems);
        }
    }
    Ok(Vec::new())
}

pub(super) fn is_valid_dxbc_blob(bytes: &[u8]) -> bool {
    if bytes.len() < 32 || &bytes[0..4] != b"DXBC" {
        return false;
    }
    let Ok(len_bytes) = <[u8; 4]>::try_from(&bytes[24..28]) else {
        return false;
    };
    u32::from_le_bytes(len_bytes) as usize == bytes.len()
}
