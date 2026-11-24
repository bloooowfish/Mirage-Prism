use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::ops::Index;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail};

use super::{normalize_path, read_cstr, read_u16, read_u32, xiv_crc};

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Retail shader selector parity tests reference this value."
    )
)]
pub const PASS_SHADOW: u32 = 0xE412A2D4;
pub const PASS_G_OPAQUE: u32 = 0x03AC862E;
pub const PASS_G_SEMITRANSPARENCY: u32 = 0x6006067F;
pub const PASS_WATER: u32 = 0x8EF40D56;
pub const PASS_LIGHTING_SEMITRANSPARENCY: u32 = 0x1F197698;
pub const PASS_SEMITRANSPARENCY: u32 = 0x2D0C1A37;
pub const PASS_BG_GLASS: u32 = 0xC885BBD3;
#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const PASS_COMPOSITE: u32 = 0x955C0B73;
pub const WATER_KEY_GET_RLR: u32 = 0x11433F2D;
#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const WATER_VAL_RLR_OFF: u32 = 0x6B2E2D05;
pub const WATER_VAL_RLR_ON: u32 = 0x4BA77904;

// Retail `BGInstancingRenderer` (`0x1402895E0`, `0x1402E14DA`) scene key IDs & values
pub const BG_KEY_GET_NORMAL_MAP: u32 = 0xCBDFD5EC;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Retail shader selector parity tests reference this value."
    )
)]
pub const BG_VAL_NORMAL_MAP_OFF: u32 = 0xA66B15A1;
pub const BG_VAL_NORMAL_MAP_ON: u32 = 0xD9994EF1;
pub const BG_VAL_NORMAL_MAP_PARALLAX: u32 = 0xD9FD8A1C;
pub const BG_KEY_APPLY_DETAIL_MAP: u32 = 0x6313FD87;
pub const BG_VAL_DETAIL_MAP_DISABLE: u32 = 0x9615E0AB;
pub const BG_VAL_DETAIL_MAP_ENABLE: u32 = 0x7A3D9EFD;
pub const BG_KEY_APPLY_WAVING_ANIM: u32 = 0x105C6A52;
#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const BG_VAL_WAVING_ANIM_OFF: u32 = 0x7E47A68D;
pub const BG_VAL_WAVING_ANIM_ON: u32 = 0xF801B859;
pub const BG_KEY_APPLY_DITHER_CLIP: u32 = 0x8B036665;
#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const BG_VAL_DITHER_CLIP_OFF: u32 = 0x0802566A;
pub const BG_VAL_DITHER_CLIP_ON: u32 = 0x61B0CF19;
pub const BG_KEY_GET_VELOCITY: u32 = 0x477E3A17;
#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const BG_VAL_VELOCITY_STATIC: u32 = 0x3DD9525E;
pub const BG_VAL_VELOCITY_MOVABLE: u32 = 0xD10C3AAC;

/// Builds retail `BGInstancingRenderer` scene key overrides (`0x1402E14DA..0x1402E167A`) from `.mtrl` `AdditionalData[0]` (`data_flags`).
pub fn build_bg_scene_overrides(
    data_flags: u32,
    enable_parallax: bool,
    enable_dither: bool,
    movable: bool,
) -> Vec<(u32, u32)> {
    let mut out = Vec::with_capacity(6);
    if (data_flags & 0x01) != 0 {
        let normal_val = if (data_flags & 0x02) == 0 && enable_parallax {
            BG_VAL_NORMAL_MAP_PARALLAX
        } else {
            BG_VAL_NORMAL_MAP_ON
        };
        out.push((BG_KEY_GET_NORMAL_MAP, normal_val));
    }
    let detail_val = if (data_flags & 0x20000) == 0 {
        BG_VAL_DETAIL_MAP_ENABLE
    } else {
        BG_VAL_DETAIL_MAP_DISABLE
    };
    out.push((BG_KEY_APPLY_DETAIL_MAP, detail_val));
    if (data_flags & 0x0C) != 0 {
        out.push((BG_KEY_APPLY_WAVING_ANIM, BG_VAL_WAVING_ANIM_ON));
    }
    if (data_flags & 0x80000) != 0 {
        out.push((xiv_crc("ApplyDynamicWave"), xiv_crc("ApplyDynamicWaveOn")));
    }
    if enable_dither {
        out.push((BG_KEY_APPLY_DITHER_CLIP, BG_VAL_DITHER_CLIP_ON));
    }
    if movable {
        out.push((BG_KEY_GET_VELOCITY, BG_VAL_VELOCITY_MOVABLE));
    }
    out
}

#[derive(Clone, Debug)]
pub struct StageResource {
    pub id: u32,
    pub name: String,
    pub flags: u16,
    pub slot: u16,
    pub units: u16,
}

#[derive(Clone, Debug)]
pub struct StageProgram {
    pub bytecode: Vec<u8>,
    pub cbs: Vec<StageResource>,
    pub samplers: Vec<StageResource>,
    pub uavs: Vec<StageResource>,
    pub textures: Vec<StageResource>,
}

#[derive(Clone, Debug)]
pub struct MatParamDef {
    pub id: u32,
    pub byte_offset: u16,
    pub byte_size: u16,
}

#[derive(Clone, Debug)]
pub struct KeyDef {
    pub id: u32,
    pub default_value: u32,
}

#[expect(
    dead_code,
    reason = "Documented retail shader selector or stage sentinel retained with its encoding."
)]
pub const INVALID_STAGE_INDEX: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
#[expect(
    dead_code,
    reason = "Keep all shader-stage indices carried by a retail node pass."
)]
pub struct NodePass {
    pub pass_id: u32,
    pub vs_index: u32,
    pub ps_index: u32,
    pub hs_index: u32,
    pub ds_index: u32,
    pub gs_index: u32,
}

#[derive(Clone, Debug)]
pub struct ShpkNode {
    #[expect(
        dead_code,
        reason = "Preserve the original selector next to the alias lookup table."
    )]
    pub selector: u32,
    #[expect(
        dead_code,
        reason = "Preserve decoded scene key values when full node metadata is materialized."
    )]
    pub scene_key_values: Vec<u32>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Shader parity tests inspect decoded node pass tables directly."
        )
    )]
    pub passes: Vec<NodePass>,
}

#[derive(Clone, Copy, Default)]
struct U32BuildHasher;

#[derive(Default)]
struct U32Hasher(u64);

impl BuildHasher for U32BuildHasher {
    type Hasher = U32Hasher;

    fn build_hasher(&self) -> Self::Hasher {
        U32Hasher(0)
    }
}

impl Hasher for U32Hasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(0x517C_C1B7_2722_0A95) ^ u64::from(b);
        }
    }

    fn write_u32(&mut self, i: u32) {
        self.0 = u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

#[derive(Clone, Copy, Debug)]
struct StageDesc {
    res_offset: u32,
    c_cb: u16,
    c_sam: u16,
    c_uav: u16,
    c_tex: u16,
    bc_start: u32,
    bc_len: u32,
}

/// Zero-copy lazy shader stage table backed by the shared ShPk buffer.
/// Stage resource descriptors and owned bytecode clones are materialized on demand per stage.
pub struct StageTable {
    raw: Arc<[u8]>,
    strings_offset: usize,
    descs: Vec<StageDesc>,
    cache: Box<[OnceLock<StageProgram>]>,
}

impl StageTable {
    fn new(raw: Arc<[u8]>, strings_offset: usize, descs: Vec<StageDesc>) -> Self {
        let mut cache = Vec::with_capacity(descs.len());
        cache.resize_with(descs.len(), OnceLock::new);
        Self {
            raw,
            strings_offset,
            descs,
            cache: cache.into_boxed_slice(),
        }
    }

    pub fn len(&self) -> usize {
        self.descs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.descs.is_empty()
    }

    /// Zero-copy DXBC bytecode slice for stage `idx` without parsing stage resource tables.
    pub fn bytecode(&self, idx: usize) -> Option<&[u8]> {
        let d = self.descs.get(idx)?;
        let start = d.bc_start as usize;
        let end = start.checked_add(d.bc_len as usize)?;
        self.raw.get(start..end)
    }

    pub fn get(&self, idx: usize) -> Option<&StageProgram> {
        let desc = *self.descs.get(idx)?;
        Some(self.cache[idx].get_or_init(|| self.decode_stage(desc)))
    }

    pub fn iter(&self) -> StageTableIter<'_> {
        StageTableIter {
            table: self,
            idx: 0,
        }
    }

    fn decode_stage(&self, desc: StageDesc) -> StageProgram {
        let data = &self.raw;
        let strings_slice = data.get(self.strings_offset..).unwrap_or(&[]);
        let mut pos = desc.res_offset as usize;
        let mut read_res = |cnt: u16| -> Vec<StageResource> {
            let mut list = Vec::with_capacity(usize::from(cnt));
            for _ in 0..cnt {
                let id = read_u32(data, pos).unwrap_or(0);
                let noff = read_u32(data, pos + 4).unwrap_or(0) as usize;
                let nlen = usize::from(read_u16(data, pos + 8).unwrap_or(0));
                let flags = read_u16(data, pos + 10).unwrap_or(0);
                let slot = read_u16(data, pos + 12).unwrap_or(0);
                let units = read_u16(data, pos + 14).unwrap_or(0);
                pos += 16;
                let raw_name = strings_slice
                    .get(noff..noff + nlen)
                    .map(|s| {
                        let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
                        String::from_utf8_lossy(&s[..end]).into_owned()
                    })
                    .unwrap_or_else(|| read_cstr(strings_slice, noff));
                list.push(StageResource {
                    id,
                    name: raw_name,
                    flags,
                    slot,
                    units,
                });
            }
            list
        };

        let cbs = read_res(desc.c_cb);
        let samplers = read_res(desc.c_sam);
        let uavs = read_res(desc.c_uav);
        let textures = read_res(desc.c_tex);
        let start = desc.bc_start as usize;
        let end = start + desc.bc_len as usize;
        StageProgram {
            bytecode: data[start..end].to_vec(),
            cbs,
            samplers,
            uavs,
            textures,
        }
    }
}

impl Index<usize> for StageTable {
    type Output = StageProgram;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("ShPk stage index out of bounds")
    }
}

pub struct StageTableIter<'a> {
    table: &'a StageTable,
    idx: usize,
}

impl<'a> Iterator for StageTableIter<'a> {
    type Item = &'a StageProgram;

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.table.get(self.idx)?;
        self.idx += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.table.len().saturating_sub(self.idx);
        (rem, Some(rem))
    }
}

impl ExactSizeIterator for StageTableIter<'_> {}

impl<'a> IntoIterator for &'a StageTable {
    type Item = &'a StageProgram;
    type IntoIter = StageTableIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Copy, Debug)]
struct NodeDesc {
    selector: u32,
    scene_offset: u32,
    passes_offset: u32,
    pass_count: u16,
}

/// Zero-copy lazy ShPk node table backed by the shared ShPk buffer.
pub struct NodeTable {
    raw: Arc<[u8]>,
    nscn: usize,
    descs: Vec<NodeDesc>,
    cache: Box<[OnceLock<ShpkNode>]>,
}

impl NodeTable {
    fn new(raw: Arc<[u8]>, nscn: usize, descs: Vec<NodeDesc>) -> Self {
        let mut cache = Vec::with_capacity(descs.len());
        cache.resize_with(descs.len(), OnceLock::new);
        Self {
            raw,
            nscn,
            descs,
            cache: cache.into_boxed_slice(),
        }
    }

    pub fn len(&self) -> usize {
        self.descs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.descs.is_empty()
    }

    pub fn get(&self, idx: usize) -> Option<&ShpkNode> {
        let desc = *self.descs.get(idx)?;
        Some(self.cache[idx].get_or_init(|| self.decode_node(desc)))
    }

    fn read_pass_at(&self, off: usize) -> NodePass {
        let d = &self.raw;
        NodePass {
            pass_id: read_u32(d, off).unwrap_or(0),
            vs_index: read_u32(d, off + 4).unwrap_or(0),
            ps_index: read_u32(d, off + 8).unwrap_or(0),
            hs_index: read_u32(d, off + 12).unwrap_or(0),
            ds_index: read_u32(d, off + 16).unwrap_or(0),
            gs_index: read_u32(d, off + 20).unwrap_or(0),
        }
    }

    fn find_pass(&self, idx: usize, pass_id: u32) -> Option<NodePass> {
        let desc = *self.descs.get(idx)?;
        let base = desc.passes_offset as usize;
        for i in 0..usize::from(desc.pass_count) {
            let off = base + i * 24;
            if read_u32(&self.raw, off).ok() == Some(pass_id) {
                return Some(self.read_pass_at(off));
            }
        }
        None
    }

    fn pick_main_pass(&self, idx: usize) -> Option<NodePass> {
        let desc = *self.descs.get(idx)?;
        let count = usize::from(desc.pass_count);
        if count == 0 {
            return None;
        }
        let base = desc.passes_offset as usize;
        let mut water = None;
        let mut semi = None;
        let mut glass = None;
        for i in 0..count {
            let off = base + i * 24;
            let pid = read_u32(&self.raw, off).unwrap_or(0);
            if pid == PASS_G_OPAQUE {
                return Some(self.read_pass_at(off));
            } else if pid == PASS_WATER && water.is_none() {
                water = Some(off);
            } else if pid == PASS_SEMITRANSPARENCY && semi.is_none() {
                semi = Some(off);
            } else if pid == PASS_BG_GLASS && glass.is_none() {
                glass = Some(off);
            }
        }
        let chosen = water.or(semi).or(glass).unwrap_or(base);
        Some(self.read_pass_at(chosen))
    }

    fn scene_key_at(&self, desc: NodeDesc, key_idx: usize) -> u32 {
        read_u32(&self.raw, desc.scene_offset as usize + key_idx * 4).unwrap_or(0)
    }

    fn decode_node(&self, desc: NodeDesc) -> ShpkNode {
        let mut scene_key_values = Vec::with_capacity(self.nscn);
        let scn_base = desc.scene_offset as usize;
        for i in 0..self.nscn {
            scene_key_values.push(read_u32(&self.raw, scn_base + i * 4).unwrap_or(0));
        }
        let mut passes = Vec::with_capacity(usize::from(desc.pass_count));
        let pass_base = desc.passes_offset as usize;
        for i in 0..usize::from(desc.pass_count) {
            passes.push(self.read_pass_at(pass_base + i * 24));
        }
        ShpkNode {
            selector: desc.selector,
            scene_key_values,
            passes,
        }
    }
}

impl Index<usize> for NodeTable {
    type Output = ShpkNode;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("ShPk node index out of bounds")
    }
}

#[expect(
    dead_code,
    reason = "Keep the full ShPk header, optional shader stages and parity metadata."
)]
pub struct ShpkPackage {
    pub name: String,
    pub vertex_shaders: StageTable,
    pub pixel_shaders: StageTable,
    pub hull_shaders: StageTable,
    pub domain_shaders: StageTable,
    pub geometry_shaders: StageTable,
    pub material_params_size: usize,
    pub material_params: Vec<MatParamDef>,
    pub mat_param_defaults: Vec<u8>,
    pub system_keys: Vec<KeyDef>,
    pub scene_keys: Vec<KeyDef>,
    pub material_keys: Vec<KeyDef>,
    pub subview_defaults: [u32; 2],
    pub nodes: NodeTable,
    pub alias_count: usize,
    selector_to_node: HashMap<u32, u32, U32BuildHasher>,
}

fn scan_stage_table(
    name: &str,
    raw: &Arc<[u8]>,
    pos: &mut usize,
    count: usize,
    shader_data_offset: usize,
    strings_offset: usize,
    fixed_prefix: Option<usize>,
) -> Result<StageTable> {
    let data = raw.as_ref();
    let mut descs = Vec::with_capacity(count);
    for idx in 0..count {
        let offset = read_u32(data, *pos)? as usize;
        let size = read_u32(data, *pos + 4)? as usize;
        let c_cb = read_u16(data, *pos + 8)?;
        let c_sam = read_u16(data, *pos + 10)?;
        let c_uav = read_u16(data, *pos + 12)?;
        let c_tex = read_u16(data, *pos + 14)?;
        *pos += 20;

        let res_offset = u32::try_from(*pos).context("ShPk resource offset overflow")?;
        let total_res =
            usize::from(c_cb) + usize::from(c_sam) + usize::from(c_uav) + usize::from(c_tex);
        let res_bytes = total_res
            .checked_mul(16)
            .context("ShPk resource table overflow")?;
        let next_pos = pos
            .checked_add(res_bytes)
            .context("ShPk resource offset overflow")?;
        if next_pos > data.len() {
            bail!("ShPk stage {idx} resource table EOF in {name}");
        }
        *pos = next_pos;

        let raw_start = shader_data_offset + offset;
        let end_limit = raw_start + size;
        let prefix = match fixed_prefix {
            Some(p) => p,
            None => {
                if data.get(raw_start..raw_start + 4) == Some(b"DXBC") {
                    0
                } else {
                    8
                }
            }
        };
        let start = raw_start + prefix;
        let header_slice = data
            .get(start..start + 28)
            .with_context(|| format!("Stage {idx} out of bounds in {name}"))?;
        if &header_slice[0..4] != b"DXBC" {
            bail!("Missing DXBC magic in {name} stage {idx}");
        }
        let dxbc_len = u32::from_le_bytes(header_slice[24..28].try_into()?) as usize;
        if start + dxbc_len > end_limit || start + dxbc_len > data.len() {
            bail!("DXBC size overflow in {name} stage {idx}");
        }
        descs.push(StageDesc {
            res_offset,
            c_cb,
            c_sam,
            c_uav,
            c_tex,
            bc_start: u32::try_from(start).context("DXBC offset overflow")?,
            bc_len: u32::try_from(dxbc_len).context("DXBC len overflow")?,
        });
    }
    Ok(StageTable::new(Arc::clone(raw), strings_offset, descs))
}

fn read_shpk_keys(data: &[u8], pos: &mut usize, count: usize) -> Result<Vec<KeyDef>> {
    let mut ks = Vec::with_capacity(count);
    for _ in 0..count {
        ks.push(KeyDef {
            id: read_u32(data, *pos)?,
            default_value: read_u32(data, *pos + 4)?,
        });
        *pos += 8;
    }
    Ok(ks)
}

fn scan_nodes_and_aliases(
    raw: &Arc<[u8]>,
    pos: &mut usize,
    counts: (usize, usize, usize, usize, usize),
) -> Result<(NodeTable, HashMap<u32, u32, U32BuildHasher>)> {
    let (nsys, nscn, nmat, node_count, alias_count) = counts;
    let data = raw.as_ref();
    let mut descs = Vec::with_capacity(node_count);
    let mut selector_to_node =
        HashMap::with_capacity_and_hasher(node_count + alias_count, U32BuildHasher);

    for ni in 0..node_count {
        let selector = read_u32(data, *pos)?;
        let pass_count = read_u32(data, *pos + 4)? as usize;
        // +8..+24: pass_indices[16], +24..+32: unk[8] (v>=0x0D01)
        let scene_offset = *pos + 32 + nsys * 4;
        let passes_offset = scene_offset + (nscn + nmat + 2) * 4;
        let next_pos = passes_offset
            .checked_add(pass_count.checked_mul(24).context("ShPk passes overflow")?)
            .context("ShPk node offset overflow")?;
        if next_pos > data.len() {
            bail!("ShPk node {ni} EOF");
        }
        *pos = next_pos;
        selector_to_node.insert(selector, ni as u32);
        descs.push(NodeDesc {
            selector,
            scene_offset: u32::try_from(scene_offset).context("ShPk scene offset overflow")?,
            passes_offset: u32::try_from(passes_offset).context("ShPk passes offset overflow")?,
            pass_count: u16::try_from(pass_count).context("ShPk pass count overflow")?,
        });
    }

    for _ in 0..alias_count {
        let selector = read_u32(data, *pos)?;
        let node_idx = read_u32(data, *pos + 4)?;
        *pos += 8;
        if (node_idx as usize) < descs.len() {
            selector_to_node.entry(selector).or_insert(node_idx);
        }
    }

    Ok((
        NodeTable::new(Arc::clone(raw), nscn, descs),
        selector_to_node,
    ))
}

impl ShpkPackage {
    pub fn parse(name: &str, data: &[u8]) -> Result<Self> {
        Self::parse_shared(name, Arc::from(data))
    }

    pub fn parse_shared(name: &str, raw: Arc<[u8]>) -> Result<Self> {
        let data = raw.as_ref();
        if data.len() < 88 || &data[0..4] != b"ShPk" {
            bail!("Invalid ShPk magic in {name}");
        }
        let version = read_u32(data, 4)?;
        if version != 0x0E01 {
            bail!("Unsupported ShPk version 0x{version:X} in {name}");
        }
        if &data[8..12] != b"DX11" {
            bail!("Expected DX11 ShPk in {name}");
        }
        let file_len = read_u32(data, 12)? as usize;
        if file_len != data.len() {
            bail!(
                "ShPk length mismatch in {name}: header={file_len}, actual={}",
                data.len()
            );
        }
        let shader_data_offset = read_u32(data, 16)? as usize;
        let strings_offset = read_u32(data, 20)? as usize;
        if strings_offset > data.len() {
            bail!("bad ShPk strings_offset in {name}");
        }
        let nvs = read_u32(data, 24)? as usize;
        let nps = read_u32(data, 28)? as usize;
        let material_params_size = read_u32(data, 32)? as usize;
        let mat_param_count = read_u16(data, 36)? as usize;
        let has_defaults = read_u16(data, 38)? != 0;
        let ncb = read_u32(data, 40)? as usize;
        let nsam = read_u16(data, 44)? as usize;
        let ntex = read_u16(data, 46)? as usize;
        let nuav = read_u32(data, 48)? as usize;
        let nsys = read_u32(data, 52)? as usize;
        let nscn = read_u32(data, 56)? as usize;
        let nmat = read_u32(data, 60)? as usize;
        let node_count = read_u32(data, 64)? as usize;
        let alias_count = read_u32(data, 68)? as usize;
        let nhull = read_u32(data, 72)? as usize;
        let ndomain = read_u32(data, 76)? as usize;
        let ngeo = read_u32(data, 80)? as usize;

        let mut pos = 88usize;
        let vertex_shaders = scan_stage_table(
            name,
            &raw,
            &mut pos,
            nvs,
            shader_data_offset,
            strings_offset,
            Some(8),
        )?;
        let pixel_shaders = scan_stage_table(
            name,
            &raw,
            &mut pos,
            nps,
            shader_data_offset,
            strings_offset,
            Some(0),
        )?;
        let hull_shaders = scan_stage_table(
            name,
            &raw,
            &mut pos,
            nhull,
            shader_data_offset,
            strings_offset,
            None,
        )?;
        let domain_shaders = scan_stage_table(
            name,
            &raw,
            &mut pos,
            ndomain,
            shader_data_offset,
            strings_offset,
            None,
        )?;
        let geometry_shaders = scan_stage_table(
            name,
            &raw,
            &mut pos,
            ngeo,
            shader_data_offset,
            strings_offset,
            None,
        )?;

        let mut material_params = Vec::with_capacity(mat_param_count);
        for _ in 0..mat_param_count {
            material_params.push(MatParamDef {
                id: read_u32(data, pos)?,
                byte_offset: read_u16(data, pos + 4)?,
                byte_size: read_u16(data, pos + 6)?,
            });
            pos += 8;
        }

        let mat_param_defaults = if has_defaults {
            let slice = data
                .get(pos..pos + material_params_size)
                .context("ShPk mat_param_defaults EOF")?;
            pos += material_params_size;
            slice.to_vec()
        } else {
            vec![0u8; material_params_size]
        };

        // Skip global resource descriptor tables (16 bytes each)
        pos += (ncb + nsam + ntex + nuav) * 16;

        let system_keys = read_shpk_keys(data, &mut pos, nsys)?;
        let scene_keys = read_shpk_keys(data, &mut pos, nscn)?;
        let material_keys = read_shpk_keys(data, &mut pos, nmat)?;
        let subview_defaults = [read_u32(data, pos)?, read_u32(data, pos + 4)?];
        pos += 8;

        let (nodes, selector_to_node) =
            scan_nodes_and_aliases(&raw, &mut pos, (nsys, nscn, nmat, node_count, alias_count))?;

        Ok(Self {
            name: normalize_path(name),
            vertex_shaders,
            pixel_shaders,
            hull_shaders,
            domain_shaders,
            geometry_shaders,
            material_params_size,
            material_params,
            mat_param_defaults,
            system_keys,
            scene_keys,
            material_keys,
            subview_defaults,
            nodes,
            alias_count,
            selector_to_node,
        })
    }

    pub fn poly_hash(keys: &[u32]) -> u32 {
        let mut selector: u32 = 0;
        let mut mult: u32 = 1;
        for &k in keys {
            selector = selector.wrapping_add(k.wrapping_mul(mult));
            mult = mult.wrapping_mul(31);
        }
        selector
    }

    fn poly_hash_iter(iter: impl Iterator<Item = u32>) -> u32 {
        let mut selector: u32 = 0;
        let mut mult: u32 = 1;
        for k in iter {
            selector = selector.wrapping_add(k.wrapping_mul(mult));
            mult = mult.wrapping_mul(31);
        }
        selector
    }

    fn select_node_index_with_scene_keys(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
        subview_keys: [u32; 2],
    ) -> Option<usize> {
        let sys_h = Self::poly_hash_iter(self.system_keys.iter().map(|k| k.default_value));
        let scn_h = Self::poly_hash_iter(self.scene_keys.iter().map(|k| {
            scene_overrides
                .iter()
                .find(|&&(cat, _)| cat == k.id)
                .map(|&(_, val)| val)
                .unwrap_or(k.default_value)
        }));
        let mat_h = Self::poly_hash_iter(self.material_keys.iter().map(|k| {
            mtrl_keys
                .iter()
                .find(|&&(cat, _)| cat == k.id)
                .map(|&(_, val)| val)
                .unwrap_or(k.default_value)
        }));
        let selector = Self::poly_hash(&[sys_h, scn_h, mat_h, Self::poly_hash(&subview_keys)]);
        self.selector_to_node
            .get(&selector)
            .map(|&idx| idx as usize)
    }

    pub fn select_node_with_scene_keys(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
        subview_keys: [u32; 2],
    ) -> Option<&ShpkNode> {
        let idx =
            self.select_node_index_with_scene_keys(scene_overrides, mtrl_keys, subview_keys)?;
        self.nodes.get(idx)
    }

    pub fn select_pass_by_id(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
        pass_id: u32,
    ) -> Option<NodePass> {
        let subview_main = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];
        let idx = self
            .select_node_index_with_scene_keys(scene_overrides, mtrl_keys, subview_main)
            .or_else(|| {
                self.select_node_index_with_scene_keys(
                    scene_overrides,
                    mtrl_keys,
                    self.subview_defaults,
                )
            })
            .or_else(|| (!self.nodes.is_empty()).then_some(0))?;
        self.nodes.find_pass(idx, pass_id)
    }

    pub fn select_pass_weighted(
        &self,
        scene_overrides: &[(u32, u32)],
        hard_keys: &[u32],
        pass_id: u32,
    ) -> Option<NodePass> {
        if let Some(idx) =
            self.select_node_index_with_scene_keys(scene_overrides, &[], self.subview_defaults)
            && let Some(pass) = self.nodes.find_pass(idx, pass_id)
        {
            return Some(pass);
        }

        let target_vals: Vec<u32> = self
            .scene_keys
            .iter()
            .map(|k| {
                scene_overrides
                    .iter()
                    .find(|&&(cat, _)| cat == k.id)
                    .map(|&(_, val)| val)
                    .unwrap_or(k.default_value)
            })
            .collect();

        let mut best: Option<(u32, NodePass)> = None;
        for (ni, &desc) in self.nodes.descs.iter().enumerate() {
            let Some(pass) = self.nodes.find_pass(ni, pass_id) else {
                continue;
            };
            let mut cost = 0u32;
            for (i, &want) in target_vals.iter().enumerate() {
                let actual = self.nodes.scene_key_at(desc, i);
                if actual != want {
                    let kid = self.scene_keys[i].id;
                    cost = cost.saturating_add(if hard_keys.contains(&kid) { 1000 } else { 1 });
                }
            }
            if best.is_none_or(|(best_cost, _)| cost < best_cost) {
                best = Some((cost, pass));
                if cost == 0 {
                    break;
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn select_main_pass(&self, mtrl_keys: &[(u32, u32)]) -> Option<NodePass> {
        let subview_main = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];
        let idx = self
            .select_node_index_with_scene_keys(&[], mtrl_keys, subview_main)
            .or_else(|| {
                self.select_node_index_with_scene_keys(&[], mtrl_keys, self.subview_defaults)
            })
            .or_else(|| (!self.nodes.is_empty()).then_some(0))?;
        self.nodes.pick_main_pass(idx)
    }

    pub fn select_main_pass_with_scene_keys(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
    ) -> Option<NodePass> {
        let subview_main = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];
        if let Some(idx) = self
            .select_node_index_with_scene_keys(scene_overrides, mtrl_keys, subview_main)
            .or_else(|| {
                self.select_node_index_with_scene_keys(
                    scene_overrides,
                    mtrl_keys,
                    self.subview_defaults,
                )
            })
            && let Some(pass) = self.nodes.pick_main_pass(idx)
        {
            return Some(pass);
        }
        self.select_main_pass(mtrl_keys)
    }

    pub fn build_material_cb(&self, constants: &[(u32, usize, usize)], values: &[u8]) -> Vec<u8> {
        let mut out = self.mat_param_defaults.clone();
        for &(id, val_off, val_sz) in constants {
            if let Some(def) = self.material_params.iter().find(|p| p.id == id) {
                let dst_off = def.byte_offset as usize;
                let dst_sz = def.byte_size as usize;
                if val_sz == dst_sz
                    && let Some(src) = values.get(val_off..val_off + val_sz)
                    && let Some(dst) = out.get_mut(dst_off..dst_off + dst_sz)
                {
                    dst.copy_from_slice(src);
                }
            }
        }
        out
    }
}
