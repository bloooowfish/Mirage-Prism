use anyhow::{Result, bail};

use super::{normalize_path, read_cstr, read_u8, read_u16, read_u32};

#[derive(Clone, Debug)]
pub struct MtrlSampler {
    pub id: u32,
    pub flags: u32,
    pub texture_index: u8,
}

#[derive(Clone, Debug)]
pub struct MtrlFile {
    pub shpk_name: String,
    pub texture_paths: Vec<String>,
    pub texture_flags: Vec<u16>,
    pub shader_keys: Vec<(u32, u32)>,
    pub constants: Vec<(u32, usize, usize)>,
    pub samplers: Vec<MtrlSampler>,
    pub shader_values: Vec<u8>,
    pub material_flags: u32,
    pub has_additional_data: bool,
    pub data_flags: u32,
    pub data_set: Vec<u8>,
}

impl MtrlFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 16 {
            bail!("MTRL too small");
        }
        let data_set_size = read_u16(data, 6)? as usize;
        let tex_count = read_u8(data, 12)? as usize;
        let uv_count = read_u8(data, 13)? as usize;
        let color_count = read_u8(data, 14)? as usize;
        let additional_size = read_u8(data, 15)? as usize;
        let string_table_size = read_u16(data, 8)? as usize;
        let shpk_name_off = read_u16(data, 10)? as usize;

        let mut pos = 16usize;
        let mut tex_offsets = Vec::with_capacity(tex_count);
        let mut texture_flags = Vec::with_capacity(tex_count);
        for _ in 0..tex_count {
            // u16 offset + u16 flags (bit 15 = IsDX11 `--` prefix)
            tex_offsets.push(read_u16(data, pos)? as usize);
            texture_flags.push(read_u16(data, pos + 2)?);
            pos += 4;
        }
        // Skip UV sets and Color sets (4 bytes each)
        pos += (uv_count + color_count) * 4;

        let strings = data
            .get(pos..pos + string_table_size)
            .ok_or_else(|| anyhow::anyhow!("MTRL strings EOF"))?;
        pos += string_table_size;

        let mut texture_paths = Vec::with_capacity(tex_count);
        for off in tex_offsets {
            texture_paths.push(normalize_path(&read_cstr(strings, off)));
        }
        let shpk_name = read_cstr(strings, shpk_name_off);

        let additional = data
            .get(pos..pos + additional_size)
            .ok_or_else(|| anyhow::anyhow!("MTRL additional data EOF"))?;
        let has_additional_data = additional_size >= 4;
        let data_flags = if has_additional_data {
            read_u32(additional, 0)?
        } else {
            0
        };
        pos += additional_size;
        let data_set = data
            .get(pos..pos + data_set_size)
            .ok_or_else(|| anyhow::anyhow!("MTRL data_set EOF"))?
            .to_vec();
        pos += data_set_size;
        if pos + 12 > data.len() {
            bail!("MTRL data_set_size / header EOF");
        }

        let shader_value_list_size = read_u16(data, pos)? as usize;
        let shader_key_count = read_u16(data, pos + 2)? as usize;
        let constant_count = read_u16(data, pos + 4)? as usize;
        let sampler_count = read_u16(data, pos + 6)? as usize;
        let material_flags = read_u32(data, pos + 8)?;
        pos += 12;

        let mut shader_keys = Vec::with_capacity(shader_key_count);
        for _ in 0..shader_key_count {
            shader_keys.push((read_u32(data, pos)?, read_u32(data, pos + 4)?));
            pos += 8;
        }

        let mut constants = Vec::with_capacity(constant_count);
        for _ in 0..constant_count {
            constants.push((
                read_u32(data, pos)?,
                read_u16(data, pos + 4)? as usize,
                read_u16(data, pos + 6)? as usize,
            ));
            pos += 8;
        }

        let mut samplers = Vec::with_capacity(sampler_count);
        for _ in 0..sampler_count {
            samplers.push(MtrlSampler {
                id: read_u32(data, pos)?,
                flags: read_u32(data, pos + 4)?,
                texture_index: read_u8(data, pos + 8)?,
            });
            pos += 12;
        }

        let shader_values = data
            .get(pos..pos + shader_value_list_size)
            .unwrap_or(&[])
            .to_vec();

        Ok(Self {
            shpk_name,
            texture_paths,
            texture_flags,
            shader_keys,
            constants,
            samplers,
            shader_values,
            material_flags,
            has_additional_data,
            data_flags,
            data_set,
        })
    }
}
