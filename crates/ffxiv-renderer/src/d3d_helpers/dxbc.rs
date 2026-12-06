// D3D10_SB_OPCODE values from Microsoft's tokenized program format.
const OPCODE_DISCARD: u32 = 13;
const OPCODE_CUSTOMDATA: u32 = 53;
const OPCODE_DCL_OUTPUT_SIV: u32 = 103;

fn dword(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn find_chunk<'a>(bytecode: &'a [u8], tags: &[[u8; 4]]) -> Option<&'a [u8]> {
    if !bytecode.starts_with(b"DXBC") {
        return None;
    }
    let container = bytecode.get(..dword(bytecode, 24)? as usize)?;
    let chunk_count = dword(container, 28)? as usize;
    let table_end = 32usize.checked_add(chunk_count.checked_mul(4)?)?;
    let offsets = container.get(32..table_end)?;
    let mut found = None;
    for &offset in offsets.as_chunks::<4>().0 {
        let offset = u32::from_le_bytes(offset) as usize;
        if offset < table_end {
            return None;
        }
        let (tag, chunk) = container.get(offset..)?.split_first_chunk::<4>()?;
        let (length, contents) = chunk.split_first_chunk::<4>()?;
        let payload = contents.get(..u32::from_le_bytes(*length) as usize)?;
        if found.is_none() && tags.contains(tag) {
            found = Some(payload);
        }
    }
    found
}

fn program_discard_count(chunk: &[u8]) -> Option<u32> {
    let (words, partial_word) = chunk.as_chunks::<4>();
    if !partial_word.is_empty() {
        return None;
    }
    let declared_end = u32::from_le_bytes(*words.get(1)?) as usize;
    let instructions = words.get(2..declared_end)?;
    let mut index = 0usize;
    let mut discards = 0u32;
    while let Some(&word) = instructions.get(index) {
        let token = u32::from_le_bytes(word);
        let opcode = token & 0x7ff;
        let token_length = ((token >> 24) & 0x7f) as usize;
        let (length, minimum) = match opcode {
            OPCODE_CUSTOMDATA => (
                u32::from_le_bytes(*instructions.get(index + 1)?) as usize,
                2,
            ),
            // An output SIV declaration carries an output operand and a name token.
            OPCODE_DCL_OUTPUT_SIV => (token_length, 3),
            _ => (token_length, 1),
        };
        let next = index.checked_add(length)?;
        if length < minimum || next > instructions.len() {
            return None;
        }
        if opcode == OPCODE_DISCARD {
            discards = discards.saturating_add(1);
        }
        index = next;
    }
    Some(discards)
}

pub(crate) fn dxbc_ps_discard_count(bytecode: &[u8]) -> Option<u32> {
    find_chunk(bytecode, &[*b"SHDR", *b"SHEX"]).and_then(program_discard_count)
}

#[cfg(test)]
pub(crate) fn dxbc_ps_uses_discard(bytecode: &[u8]) -> bool {
    dxbc_ps_discard_count(bytecode) != Some(0)
}

pub(crate) fn dxbc_ps_output_count(bytecode: &[u8]) -> u32 {
    find_chunk(bytecode, &[*b"OSGN", *b"OSG5"])
        .and_then(|signature| dword(signature, 0))
        .unwrap_or(0)
}
