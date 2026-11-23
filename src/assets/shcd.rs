use anyhow::{Context, Result, bail};

use super::{normalize_path, read_u8, read_u32};

#[derive(Clone, Debug)]
#[expect(
    dead_code,
    reason = "Keep package name and stage metadata with the original shader payload."
)]
pub struct ShcdProgram {
    pub name: String,
    pub stage: u8,
    pub bytecode: Vec<u8>,
}

impl ShcdProgram {
    /// Parses a FFXIV standalone `.shcd` shader file (vertex, pixel, or compute).
    ///
    /// Note: `physis::shcd::SHCD` is bypassed because its `ShaderStage` enum only
    /// accepts `Vertex`/`Pixel` and rejects compute shaders (`Gtao*.shcd`).
    pub fn parse(name: &str, data: &[u8]) -> Result<Self> {
        if data.len() < 32 || &data[0..4] != b"ShCd" {
            bail!("Invalid ShCd magic in {name}");
        }
        let format = &data[8..12];
        if format != b"DX11" {
            bail!(
                "Expected DX11 ShCd in {name}, got {:?}",
                String::from_utf8_lossy(format)
            );
        }
        let file_len = read_u32(data, 12)? as usize;
        if file_len > data.len() {
            bail!(
                "Truncated ShCd {name}: header={file_len}, actual={}",
                data.len()
            );
        }

        let shader_offset = read_u32(data, 16)? as usize;
        let stage = read_u8(data, 24)?;
        let shader_data_length = read_u32(data, 28)? as usize;
        if shader_offset + shader_data_length > data.len() {
            bail!(
                "ShCd shader block out of bounds in {name}: off={shader_offset}, len={shader_data_length}, file={}",
                data.len()
            );
        }

        let start = if data.get(shader_offset..shader_offset + 4) == Some(b"DXBC") {
            shader_offset
        } else if data.get(shader_offset + 8..shader_offset + 12) == Some(b"DXBC") {
            shader_offset + 8
        } else {
            bail!("Missing DXBC magic at offset {shader_offset} in {name}");
        };

        let header = data
            .get(start..start + 28)
            .with_context(|| format!("DXBC header out of bounds in {name}"))?;
        let dxbc_len = u32::from_le_bytes(header[24..28].try_into()?) as usize;
        if start + dxbc_len > data.len() {
            bail!(
                "DXBC length overflow in {name}: start={start}, dxbc_len={dxbc_len}, file={}",
                data.len()
            );
        }

        Ok(Self {
            name: normalize_path(name),
            stage,
            bytecode: data[start..start + dxbc_len].to_vec(),
        })
    }
}
