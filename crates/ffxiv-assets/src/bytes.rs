use anyhow::{Context, Result};

pub fn read_u8(data: &[u8], off: usize) -> Result<u8> {
    data.get(off).copied().context("unexpected EOF (u8)")
}

pub fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .context("unexpected EOF (u16)")?
        .try_into()?;
    Ok(u16::from_le_bytes(bytes))
}

pub fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (u32)")?
        .try_into()?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_i32(data: &[u8], off: usize) -> Result<i32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (i32)")?
        .try_into()?;
    Ok(i32::from_le_bytes(bytes))
}

pub fn read_f32(data: &[u8], off: usize) -> Result<f32> {
    let bytes: [u8; 4] = data
        .get(off..off + 4)
        .context("unexpected EOF (f32)")?
        .try_into()?;
    Ok(f32::from_le_bytes(bytes))
}

pub fn read_cstr(table: &[u8], off: usize) -> String {
    let Some(slice) = table.get(off..) else {
        return String::new();
    };
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).into_owned()
}

pub fn normalize_path(path: &str) -> String {
    path.trim().trim_start_matches('/').to_string()
}

/// FFXIV JamCRC/XivCrc32 (`!crc32(0xFFFFFFFF, s)`). Matches `physis::shpk::ShaderPackage::crc`.
pub fn xiv_crc(s: &str) -> u32 {
    physis::shpk::ShaderPackage::crc(s)
}

const JAMCRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let polynomial: u32 = 0xEDB8_8320;
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0usize;
        while j < 8 {
            if (c & 1) == 1 {
                c = polynomial ^ (c >> 1);
            } else {
                c >>= 1;
            }
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// Allocation-free lowercase JamCRC matching `physis::sqpack::SqPackIndex::calculate_partial_hash`
/// for ASCII paths (falls back to `to_lowercase()` for non-ASCII).
pub(crate) fn jamcrc_lower(s: &str) -> u32 {
    if s.is_ascii() {
        let mut c: u32 = 0xFFFF_FFFF;
        for &b in s.as_bytes() {
            let lb = b.to_ascii_lowercase();
            c = JAMCRC_TABLE[((c ^ u32::from(lb)) & 0xFF) as usize] ^ (c >> 8);
        }
        c
    } else {
        let lower = s.to_lowercase();
        let mut c: u32 = 0xFFFF_FFFF;
        for &b in lower.as_bytes() {
            c = JAMCRC_TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
        }
        c
    }
}

#[cfg(test)]
mod fast_sqpack_tests {
    use super::*;
    use physis::sqpack::SqPackIndex;

    #[test]
    fn jamcrc_lower_matches_physis() {
        let samples = [
            "exd/root.exl",
            "shader/sm5/compute/CopyEnvLocation.shcd",
            "bgcommon/hou/indoor/general/0001/asset/fun_b0_m0001.sgb",
            "bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb",
            "COMMON/GRAPHICS/COMMON_SHADER_PARAM.SPM",
        ];
        for s in samples {
            assert_eq!(
                jamcrc_lower(s),
                SqPackIndex::calculate_partial_hash(s),
                "hash mismatch for {s}"
            );
        }
    }
}
