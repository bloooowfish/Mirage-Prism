use std::ffi::CString;

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    ID3D11Device, ID3D11InputLayout,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UINT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16_FLOAT,
    DXGI_FORMAT_R16G16_SINT, DXGI_FORMAT_R16G16_SNORM, DXGI_FORMAT_R16G16_UINT,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_SINT, DXGI_FORMAT_R16G16B16A16_SNORM,
    DXGI_FORMAT_R16G16B16A16_UINT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32A32_SINT,
    DXGI_FORMAT_R32G32B32A32_UINT,
};
use windows::core::PCSTR;

use crate::assets::mdl::RawVertexElement;

use super::ShaderCache;
use super::dxbc_isgn::parse_dxbc_isgn;

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) struct LayoutKey {
    shpk_name: String,
    vs_index: u32,
    elements: Vec<RawVertexElement>,
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) struct ShadowLayoutKey {
    vertex_type: u8,
    stream: u8,
    offset: u8,
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) struct ShadowCutoutLayoutKey {
    pos_type: u8,
    pos_stream: u8,
    pos_offset: u8,
    uv_type: u8,
    uv_stream: u8,
    uv_offset: u8,
}

impl ShaderCache {
    pub fn get_or_create_shadow_input_layout(
        &mut self,
        device: &ID3D11Device,
        mesh_elements: &[RawVertexElement],
    ) -> Result<ID3D11InputLayout> {
        let pos_el = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 0 && el.usage_index == 0)
            .ok_or_else(|| anyhow!("Mesh missing POSITION element for shadow pass"))?;
        let key = ShadowLayoutKey {
            vertex_type: pos_el.vertex_type,
            stream: pos_el.stream,
            offset: pos_el.offset,
        };
        if let Some(layout) = self.shadow_layout_cache.get(&key) {
            return Ok(layout.clone());
        }
        let desc = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: self.intern_semantic("POSITION"),
            SemanticIndex: 0,
            Format: vertex_type_to_dxgi(pos_el.vertex_type)?,
            InputSlot: u32::from(pos_el.stream),
            AlignedByteOffset: u32::from(pos_el.offset),
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let mut layout = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device.CreateInputLayout(&[desc], &self.shadow_depth_vs_bc, Some(&mut layout))?;
        }
        let layout = layout.ok_or_else(|| anyhow!("CreateInputLayout (shadow) returned null"))?;
        self.shadow_layout_cache.insert(key, layout.clone());
        Ok(layout)
    }

    pub fn get_or_create_shadow_cutout_input_layout(
        &mut self,
        device: &ID3D11Device,
        mesh_elements: &[RawVertexElement],
    ) -> Result<Option<ID3D11InputLayout>> {
        let Some(pos_el) = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 0 && el.usage_index == 0)
        else {
            return Ok(None);
        };
        let Some(uv_el) = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 4 && el.usage_index == 0)
        else {
            return Ok(None);
        };
        let key = ShadowCutoutLayoutKey {
            pos_type: pos_el.vertex_type,
            pos_stream: pos_el.stream,
            pos_offset: pos_el.offset,
            uv_type: uv_el.vertex_type,
            uv_stream: uv_el.stream,
            uv_offset: uv_el.offset,
        };
        if let Some(layout) = self.shadow_cutout_layout_cache.get(&key) {
            return Ok(Some(layout.clone()));
        }
        let descs = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: self.intern_semantic("POSITION"),
                SemanticIndex: 0,
                Format: vertex_type_to_dxgi(pos_el.vertex_type)?,
                InputSlot: u32::from(pos_el.stream),
                AlignedByteOffset: u32::from(pos_el.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: self.intern_semantic("TEXCOORD"),
                SemanticIndex: 0,
                Format: vertex_type_to_dxgi(uv_el.vertex_type)?,
                InputSlot: u32::from(uv_el.stream),
                AlignedByteOffset: u32::from(uv_el.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device.CreateInputLayout(&descs, &self.shadow_cutout_vs_bc, Some(&mut layout))?;
        }
        let layout =
            layout.ok_or_else(|| anyhow!("CreateInputLayout (shadow cutout) returned null"))?;
        self.shadow_cutout_layout_cache.insert(key, layout.clone());
        Ok(Some(layout))
    }

    pub fn get_or_create_water_refl_input_layout(
        &mut self,
        device: &ID3D11Device,
        water_refl_vs_bytecode: &[u8],
        mesh_elements: &[RawVertexElement],
    ) -> Result<Option<ID3D11InputLayout>> {
        let Some(pos_el) = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 0 && el.usage_index == 0)
        else {
            return Ok(None);
        };
        let norm_el = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 3 && el.usage_index == 0);
        let mut descs = vec![D3D11_INPUT_ELEMENT_DESC {
            SemanticName: self.intern_semantic("POSITION"),
            SemanticIndex: 0,
            Format: vertex_type_to_dxgi(pos_el.vertex_type)?,
            InputSlot: u32::from(pos_el.stream),
            AlignedByteOffset: u32::from(pos_el.offset),
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        }];
        if let Some(nel) = norm_el {
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: self.intern_semantic("NORMAL"),
                SemanticIndex: 0,
                Format: vertex_type_to_dxgi(nel.vertex_type)?,
                InputSlot: u32::from(nel.stream),
                AlignedByteOffset: u32::from(nel.offset),
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        } else {
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: self.intern_semantic("NORMAL"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 4,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }
        let mut layout = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device.CreateInputLayout(&descs, water_refl_vs_bytecode, Some(&mut layout))?;
        }
        Ok(layout)
    }

    pub fn get_or_create_water_caustics_input_layout(
        &mut self,
        device: &ID3D11Device,
        caustics_vs_bytecode: &[u8],
        mesh_elements: &[RawVertexElement],
    ) -> Result<Option<ID3D11InputLayout>> {
        let Some(pos_el) = mesh_elements
            .iter()
            .find(|el| el.vertex_usage == 0 && el.usage_index == 0)
        else {
            return Ok(None);
        };
        let key = ShadowLayoutKey {
            vertex_type: pos_el.vertex_type,
            stream: pos_el.stream,
            offset: pos_el.offset,
        };
        if let Some(layout) = self.water_caustics_layout_cache.get(&key) {
            return Ok(Some(layout.clone()));
        }
        let desc = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: self.intern_semantic("POSITION"),
            SemanticIndex: 0,
            Format: vertex_type_to_dxgi(pos_el.vertex_type)?,
            InputSlot: u32::from(pos_el.stream),
            AlignedByteOffset: u32::from(pos_el.offset),
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let mut layout = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device.CreateInputLayout(&[desc], caustics_vs_bytecode, Some(&mut layout))?;
        }
        let Some(layout) = layout else {
            return Ok(None);
        };
        self.water_caustics_layout_cache.insert(key, layout.clone());
        Ok(Some(layout))
    }

    pub fn get_or_create_input_layout(
        &mut self,
        device: &ID3D11Device,
        shpk_path: &str,
        vs_index: u32,
        mesh_elements: &[RawVertexElement],
    ) -> Result<ID3D11InputLayout> {
        let key = LayoutKey {
            shpk_name: shpk_path.to_string(),
            vs_index,
            elements: mesh_elements.to_vec(),
        };
        if let Some(layout) = self.layout_cache.get(&key) {
            return Ok(layout.clone());
        }

        let pkg = self
            .get_shpk(shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let vs_bytecode = pkg
            .vertex_shaders
            .bytecode(vs_index as usize)
            .ok_or_else(|| anyhow!("VS index {vs_index} out of bounds in {shpk_path}"))?
            .to_vec();

        let isgn_key = (shpk_path.to_string(), vs_index);
        if !self.isgn_cache.contains_key(&isgn_key) {
            let parsed = parse_dxbc_isgn(&vs_bytecode)?;
            self.isgn_cache.insert(isgn_key.clone(), parsed);
        }
        let isgn = self.isgn_cache.get(&isgn_key).unwrap().clone();

        let mut descs = Vec::with_capacity(isgn.len());
        for sig in &isgn {
            if sig.system_value_type != 0 || sig.semantic_name.starts_with("SV_") {
                continue;
            }
            let sem_ptr = self.intern_semantic(&sig.semantic_name);
            let matched = mesh_elements.iter().find(|el| {
                vertex_usage_to_semantic(el.vertex_usage) == sig.semantic_name
                    && u32::from(el.usage_index) == sig.semantic_index
            });
            if let Some(el) = matched {
                let format = if el.vertex_type == 8 && matches!(sig.component_type, 1 | 2) {
                    DXGI_FORMAT_R8G8B8A8_UINT
                } else if el.vertex_type == 5 && sig.component_type == 3 {
                    DXGI_FORMAT_R8G8B8A8_UNORM
                } else {
                    vertex_type_to_dxgi(el.vertex_type)?
                };
                descs.push(D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: sem_ptr,
                    SemanticIndex: sig.semantic_index,
                    Format: format,
                    InputSlot: u32::from(el.stream),
                    AlignedByteOffset: u32::from(el.offset),
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                });
            } else {
                // Missing attribute from mesh decl -> bind dummy VB slot 3 (white for COLOR) or slot 4 (0,0,0,1)
                let slot = if sig.semantic_name == "COLOR" { 3 } else { 4 };
                let fmt = match sig.component_type {
                    1 => DXGI_FORMAT_R32G32B32A32_UINT,
                    2 => DXGI_FORMAT_R32G32B32A32_SINT,
                    _ => DXGI_FORMAT_R32G32B32A32_FLOAT,
                };
                descs.push(D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: sem_ptr,
                    SemanticIndex: sig.semantic_index,
                    Format: fmt,
                    InputSlot: slot,
                    AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                    InstanceDataStepRate: 0,
                });
            }
        }

        if descs.is_empty() {
            descs.push(D3D11_INPUT_ELEMENT_DESC {
                SemanticName: self.intern_semantic("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: D3D11_APPEND_ALIGNED_ELEMENT,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            });
        }

        let mut layout = None;
        // SAFETY: The semantic names, element descriptors and shader signature remain live throughout layout creation.
        unsafe {
            device
                .CreateInputLayout(&descs, &vs_bytecode, Some(&mut layout))
                .with_context(|| {
                    format!("CreateInputLayout failed for {shpk_path} vs={vs_index}")
                })?;
        }
        let layout = layout.ok_or_else(|| anyhow!("CreateInputLayout returned null"))?;
        self.layout_cache.insert(key, layout.clone());
        Ok(layout)
    }

    fn intern_semantic(&mut self, name: &str) -> PCSTR {
        if let Some(pos) = self
            .semantic_names
            .iter()
            .position(|c| c.to_string_lossy() == name)
        {
            return PCSTR(self.semantic_names[pos].as_ptr().cast());
        }
        let cs = CString::new(name).unwrap_or_else(|_| CString::new("TEXCOORD").unwrap());
        let ptr = PCSTR(cs.as_ptr().cast());
        self.semantic_names.push(cs);
        ptr
    }
}

pub fn vertex_usage_to_semantic(usage: u8) -> &'static str {
    // Verified against retail 7.58 ffxiv_dx11.exe (0x14021c648) & 330 real MDLs:
    // usage 5 = TANGENT (hair/cloth anisotropy flow), usage 6 = BINORMAL (primary TBN + .w sign).
    match usage {
        0 => "POSITION",
        1 => "BLENDWEIGHT",
        2 => "BLENDINDICES",
        3 => "NORMAL",
        4 => "TEXCOORD",
        5 => "TANGENT",
        6 => "BINORMAL",
        7 => "COLOR",
        _ => "TEXCOORD",
    }
}

pub fn vertex_type_to_dxgi(vtype: u8) -> Result<DXGI_FORMAT> {
    Ok(match vtype {
        0 => DXGI_FORMAT_R32_FLOAT,
        1 => DXGI_FORMAT_R32G32_FLOAT,
        2 => DXGI_FORMAT_R32G32B32_FLOAT,
        3 => DXGI_FORMAT_R32G32B32A32_FLOAT,
        5 => DXGI_FORMAT_R8G8B8A8_UINT,
        6 => DXGI_FORMAT_R16G16_SINT,
        7 => DXGI_FORMAT_R16G16B16A16_SINT,
        8 => DXGI_FORMAT_R8G8B8A8_UNORM,
        9 => DXGI_FORMAT_R16G16_SNORM,
        10 => DXGI_FORMAT_R16G16B16A16_SNORM,
        13 => DXGI_FORMAT_R16G16_FLOAT,
        14 => DXGI_FORMAT_R16G16B16A16_FLOAT,
        16 => DXGI_FORMAT_R16G16_UINT,
        17 => DXGI_FORMAT_R16G16B16A16_UINT,
        _ => bail!("Unsupported MDL vertex_type {vtype}"),
    })
}
