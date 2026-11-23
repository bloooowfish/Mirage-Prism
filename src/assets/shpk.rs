use std::collections::HashMap;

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
#[expect(
    dead_code,
    reason = "Resource flags and sizes preserve the original stage binding record."
)]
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
    #[expect(
        dead_code,
        reason = "Keep UAV bindings for stages inspected outside raster draw submission."
    )]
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
    pub scene_key_values: Vec<u32>,
    pub passes: Vec<NodePass>,
}

#[expect(
    dead_code,
    reason = "Keep the full ShPk header, optional shader stages and parity metadata."
)]
pub struct ShpkPackage {
    pub name: String,
    pub vertex_shaders: Vec<StageProgram>,
    pub pixel_shaders: Vec<StageProgram>,
    pub hull_shaders: Vec<StageProgram>,
    pub domain_shaders: Vec<StageProgram>,
    pub geometry_shaders: Vec<StageProgram>,
    pub material_params_size: usize,
    pub material_params: Vec<MatParamDef>,
    pub mat_param_defaults: Vec<u8>,
    pub system_keys: Vec<KeyDef>,
    pub scene_keys: Vec<KeyDef>,
    pub material_keys: Vec<KeyDef>,
    pub subview_defaults: [u32; 2],
    pub nodes: Vec<ShpkNode>,
    pub alias_count: usize,
    selector_to_node: HashMap<u32, usize>,
}

impl ShpkPackage {
    #[expect(
        clippy::too_many_lines,
        reason = "remediation: shader package offsets and dependent tables are decoded in on-disk order"
    )]
    pub fn parse(name: &str, data: &[u8]) -> Result<Self> {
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
        let strings_slice = data
            .get(strings_offset..)
            .context("bad ShPk strings_offset")?;

        let read_stage_list = |pos: &mut usize,
                               count: usize,
                               fixed_prefix: Option<usize>|
         -> Result<Vec<StageProgram>> {
            let mut out = Vec::with_capacity(count);
            for idx in 0..count {
                let offset = read_u32(data, *pos)? as usize;
                let size = read_u32(data, *pos + 4)? as usize;
                let c_cb = read_u16(data, *pos + 8)? as usize;
                let c_sam = read_u16(data, *pos + 10)? as usize;
                let c_uav = read_u16(data, *pos + 12)? as usize;
                let c_tex = read_u16(data, *pos + 14)? as usize;
                *pos += 20;

                let mut read_res = |cnt: usize| -> Result<Vec<StageResource>> {
                    let mut list = Vec::with_capacity(cnt);
                    for _ in 0..cnt {
                        let id = read_u32(data, *pos)?;
                        let noff = read_u32(data, *pos + 4)? as usize;
                        let nlen = read_u16(data, *pos + 8)? as usize;
                        let flags = read_u16(data, *pos + 10)?;
                        let slot = read_u16(data, *pos + 12)?;
                        let units = read_u16(data, *pos + 14)?;
                        *pos += 16;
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
                    Ok(list)
                };

                let cbs = read_res(c_cb)?;
                let samplers = read_res(c_sam)?;
                let uavs = read_res(c_uav)?;
                let textures = read_res(c_tex)?;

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
                out.push(StageProgram {
                    bytecode: data[start..start + dxbc_len].to_vec(),
                    cbs,
                    samplers,
                    uavs,
                    textures,
                });
            }
            Ok(out)
        };

        let vertex_shaders = read_stage_list(&mut pos, nvs, Some(8))?;
        let pixel_shaders = read_stage_list(&mut pos, nps, Some(0))?;
        let hull_shaders = read_stage_list(&mut pos, nhull, None)?;
        let domain_shaders = read_stage_list(&mut pos, ndomain, None)?;
        let geometry_shaders = read_stage_list(&mut pos, ngeo, None)?;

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

        let read_keys = |pos: &mut usize, count: usize| -> Result<Vec<KeyDef>> {
            let mut ks = Vec::with_capacity(count);
            for _ in 0..count {
                ks.push(KeyDef {
                    id: read_u32(data, *pos)?,
                    default_value: read_u32(data, *pos + 4)?,
                });
                *pos += 8;
            }
            Ok(ks)
        };

        let system_keys = read_keys(&mut pos, nsys)?;
        let scene_keys = read_keys(&mut pos, nscn)?;
        let material_keys = read_keys(&mut pos, nmat)?;
        let subview_defaults = [read_u32(data, pos)?, read_u32(data, pos + 4)?];
        pos += 8;

        let mut nodes = Vec::with_capacity(node_count);
        let mut selector_to_node = HashMap::with_capacity(node_count + alias_count);

        for ni in 0..node_count {
            let selector = read_u32(data, pos)?;
            let pass_count = read_u32(data, pos + 4)? as usize;
            // +8..+24: pass_indices[16], +24..+32: unk[8] (v>=0x0D01)
            pos += 32 + nsys * 4;
            let mut scene_key_values = Vec::with_capacity(nscn);
            for _ in 0..nscn {
                scene_key_values.push(read_u32(data, pos)?);
                pos += 4;
            }
            pos += (nmat + 2) * 4;

            let mut passes = Vec::with_capacity(pass_count);
            for _ in 0..pass_count {
                passes.push(NodePass {
                    pass_id: read_u32(data, pos)?,
                    vs_index: read_u32(data, pos + 4)?,
                    ps_index: read_u32(data, pos + 8)?,
                    hs_index: read_u32(data, pos + 12)?,
                    ds_index: read_u32(data, pos + 16)?,
                    gs_index: read_u32(data, pos + 20)?,
                });
                pos += 24;
            }
            selector_to_node.insert(selector, ni);
            nodes.push(ShpkNode {
                selector,
                scene_key_values,
                passes,
            });
        }

        for _ in 0..alias_count {
            let selector = read_u32(data, pos)?;
            let node_idx = read_u32(data, pos + 4)? as usize;
            pos += 8;
            if node_idx < nodes.len() {
                selector_to_node.entry(selector).or_insert(node_idx);
            }
        }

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

    pub fn select_node(
        &self,
        mtrl_keys: &[(u32, u32)],
        subview_keys: [u32; 2],
    ) -> Option<&ShpkNode> {
        self.select_node_with_scene_keys(&[], mtrl_keys, subview_keys)
    }

    pub fn select_node_with_scene_keys(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
        subview_keys: [u32; 2],
    ) -> Option<&ShpkNode> {
        let sys_vals: Vec<u32> = self.system_keys.iter().map(|k| k.default_value).collect();
        let scn_vals: Vec<u32> = self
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
        let mat_vals: Vec<u32> = self
            .material_keys
            .iter()
            .map(|k| {
                mtrl_keys
                    .iter()
                    .find(|&&(cat, _)| cat == k.id)
                    .map(|&(_, val)| val)
                    .unwrap_or(k.default_value)
            })
            .collect();

        let selector = Self::poly_hash(&[
            Self::poly_hash(&sys_vals),
            Self::poly_hash(&scn_vals),
            Self::poly_hash(&mat_vals),
            Self::poly_hash(&subview_keys),
        ]);
        let &idx = self.selector_to_node.get(&selector)?;
        self.nodes.get(idx)
    }

    pub fn select_pass_by_id(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
        pass_id: u32,
    ) -> Option<NodePass> {
        let subview_main = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];
        let node = self
            .select_node_with_scene_keys(scene_overrides, mtrl_keys, subview_main)
            .or_else(|| {
                self.select_node_with_scene_keys(scene_overrides, mtrl_keys, self.subview_defaults)
            })
            .or_else(|| self.nodes.first())?;
        node.passes.iter().copied().find(|p| p.pass_id == pass_id)
    }

    pub fn select_pass_weighted(
        &self,
        scene_overrides: &[(u32, u32)],
        hard_keys: &[u32],
        pass_id: u32,
    ) -> Option<NodePass> {
        if let Some(node) =
            self.select_node_with_scene_keys(scene_overrides, &[], self.subview_defaults)
            && let Some(pass) = node.passes.iter().copied().find(|p| p.pass_id == pass_id)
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
        for node in &self.nodes {
            if node.scene_key_values.len() != target_vals.len() {
                continue;
            }
            let Some(pass) = node.passes.iter().copied().find(|p| p.pass_id == pass_id) else {
                continue;
            };
            let mut cost = 0u32;
            for (i, (&actual, &want)) in node
                .scene_key_values
                .iter()
                .zip(target_vals.iter())
                .enumerate()
            {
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
        let node = self
            .select_node(mtrl_keys, subview_main)
            .or_else(|| self.select_node(mtrl_keys, self.subview_defaults))
            .or_else(|| self.nodes.first())?;
        Self::pick_main_pass_from_node(node)
    }

    pub fn select_main_pass_with_scene_keys(
        &self,
        scene_overrides: &[(u32, u32)],
        mtrl_keys: &[(u32, u32)],
    ) -> Option<NodePass> {
        let subview_main = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];
        if let Some(node) = self
            .select_node_with_scene_keys(scene_overrides, mtrl_keys, subview_main)
            .or_else(|| {
                self.select_node_with_scene_keys(scene_overrides, mtrl_keys, self.subview_defaults)
            })
            && let Some(pass) = Self::pick_main_pass_from_node(node)
        {
            return Some(pass);
        }
        self.select_main_pass(mtrl_keys)
    }

    fn pick_main_pass_from_node(node: &ShpkNode) -> Option<NodePass> {
        node.passes
            .iter()
            .copied()
            .find(|p| p.pass_id == PASS_G_OPAQUE)
            .or_else(|| {
                node.passes
                    .iter()
                    .copied()
                    .find(|p| p.pass_id == PASS_WATER)
            })
            .or_else(|| {
                node.passes
                    .iter()
                    .copied()
                    .find(|p| p.pass_id == PASS_SEMITRANSPARENCY)
            })
            .or_else(|| {
                node.passes
                    .iter()
                    .copied()
                    .find(|p| p.pass_id == PASS_BG_GLASS)
            })
            .or_else(|| node.passes.first().copied())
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
