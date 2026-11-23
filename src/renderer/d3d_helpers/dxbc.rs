pub(crate) fn dxbc_ps_uses_discard(bytecode: &[u8]) -> bool {
    if bytecode.len() < 36 || &bytecode[0..4] != b"DXBC" {
        return true;
    }
    let chunk_count = u32::from_le_bytes(bytecode[28..32].try_into().unwrap_or([0; 4])) as usize;
    for i in 0..chunk_count {
        let off_pos = 32 + i * 4;
        let Some(off_bytes) = bytecode.get(off_pos..off_pos + 4) else {
            return true;
        };
        let chunk_off = u32::from_le_bytes(off_bytes.try_into().unwrap()) as usize;
        let Some(tag) = bytecode.get(chunk_off..chunk_off + 4) else {
            continue;
        };
        if tag != b"SHEX" && tag != b"SHDR" {
            continue;
        }
        let Some(sz_bytes) = bytecode.get(chunk_off + 4..chunk_off + 8) else {
            return true;
        };
        let chunk_size = u32::from_le_bytes(sz_bytes.try_into().unwrap()) as usize;
        let code_start = chunk_off + 8;
        let Some(code_end) = code_start.checked_add(chunk_size) else {
            return true;
        };
        if code_end > bytecode.len() || chunk_size < 8 {
            return true;
        }
        let total_dwords =
            u32::from_le_bytes(bytecode[code_start + 4..code_start + 8].try_into().unwrap())
                as usize;
        let max_dwords = total_dwords.min(chunk_size / 4);
        let mut idx = 2usize;
        while idx < max_dwords {
            let tok_off = code_start + idx * 4;
            let tok = u32::from_le_bytes(bytecode[tok_off..tok_off + 4].try_into().unwrap());
            let opcode = tok & 0x7FF;
            // D3D10_SB_OPCODE_DISCARD = 13, D3D10_SB_OPCODE_CUSTOMDATA = 103
            if opcode == 13 {
                return true;
            }
            if opcode == 103 {
                let custom_len = bytecode
                    .get(tok_off + 4..tok_off + 8)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
                    .unwrap_or(2);
                idx += custom_len.max(2);
            } else {
                let inst_len = ((tok >> 24) & 0x7F) as usize;
                idx += inst_len.max(1);
            }
        }
        return false;
    }
    true
}

pub(crate) fn dxbc_ps_output_count(bytecode: &[u8]) -> u32 {
    if bytecode.len() < 36 || &bytecode[0..4] != b"DXBC" {
        return 0;
    }
    let chunk_count = u32::from_le_bytes(bytecode[28..32].try_into().unwrap_or([0; 4])) as usize;
    for i in 0..chunk_count {
        let off_pos = 32 + i * 4;
        let Some(off_bytes) = bytecode.get(off_pos..off_pos + 4) else {
            break;
        };
        let chunk_off = u32::from_le_bytes(off_bytes.try_into().unwrap()) as usize;
        let Some(tag) = bytecode.get(chunk_off..chunk_off + 4) else {
            continue;
        };
        if tag == b"OSGN" || tag == b"OSG5" {
            let Some(cnt_bytes) = bytecode.get(chunk_off + 8..chunk_off + 12) else {
                return 0;
            };
            return u32::from_le_bytes(cnt_bytes.try_into().unwrap());
        }
    }
    0
}
