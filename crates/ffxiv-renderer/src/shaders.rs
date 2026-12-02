use std::collections::HashMap;
use std::ffi::CString;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_APPEND_ALIGNED_ELEMENT, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    ID3D11Device, ID3D11InputLayout, ID3D11PixelShader, ID3D11VertexShader,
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

use crate::assets::GameAssets;
use crate::assets::mdl::RawVertexElement;
use crate::assets::shpk::ShpkPackage;
use crate::assets::{read_u8, read_u32};

#[derive(Clone, Debug)]
pub struct DxbcInputElement {
    pub semantic_name: String,
    pub semantic_index: u32,
    pub system_value_type: u32,
    pub component_type: u32,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct LayoutKey {
    shpk_name: String,
    vs_index: u32,
    elements: Vec<RawVertexElement>,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ShadowLayoutKey {
    vertex_type: u8,
    stream: u8,
    offset: u8,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ShadowCutoutLayoutKey {
    pos_type: u8,
    pos_stream: u8,
    pos_offset: u8,
    uv_type: u8,
    uv_stream: u8,
    uv_offset: u8,
}

pub struct ShaderCache {
    shpks: HashMap<String, ShpkPackage>,
    vs_cache: HashMap<(String, u32), ID3D11VertexShader>,
    ps_cache: HashMap<(String, u32), ID3D11PixelShader>,
    isgn_cache: HashMap<(String, u32), Vec<DxbcInputElement>>,
    layout_cache: HashMap<LayoutKey, ID3D11InputLayout>,
    shadow_layout_cache: HashMap<ShadowLayoutKey, ID3D11InputLayout>,
    shadow_cutout_layout_cache: HashMap<ShadowCutoutLayoutKey, ID3D11InputLayout>,
    water_caustics_layout_cache: HashMap<ShadowLayoutKey, ID3D11InputLayout>,
    semantic_names: Vec<CString>,
    pub shadow_depth_vs: ID3D11VertexShader,
    shadow_depth_vs_bc: Vec<u8>,
    pub shadow_cutout_vs: ID3D11VertexShader,
    shadow_cutout_vs_bc: Vec<u8>,
    pub shadow_cutout_ps: ID3D11PixelShader,
    pub dir_shadow_csm_vs: ID3D11VertexShader,
    pub dir_shadow_csm_ps: ID3D11PixelShader,
    pub present_vs: ID3D11VertexShader,
    pub present_ps: ID3D11PixelShader,
}

impl ShaderCache {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let (
            shadow_vs_bc,
            shadow_cutout_vs_bc,
            shadow_cutout_ps_bc,
            csm_vs_bc,
            csm_ps_bc,
            pr_vs_bc,
            pr_ps_bc,
        ) = std::thread::scope(|s| -> Result<_> {
            let t0 = s.spawn(|| compile_hlsl(SHADOW_DEPTH_VS_HLSL, "VSMain", "vs_5_0"));
            let t1 = s.spawn(|| compile_hlsl(SHADOW_CUTOUT_HLSL, "VSMain", "vs_5_0"));
            let t2 = s.spawn(|| compile_hlsl(SHADOW_CUTOUT_HLSL, "PSMain", "ps_5_0"));
            let t3 = s.spawn(|| compile_hlsl(DIR_SHADOW_CSM_HLSL, "VSMain", "vs_5_0"));
            let t4 = s.spawn(|| compile_hlsl(DIR_SHADOW_CSM_HLSL, "PSMain", "ps_5_0"));
            let t5 = s.spawn(|| compile_hlsl(PRESENT_HLSL, "VSMain", "vs_5_0"));
            let pr_ps = compile_hlsl(PRESENT_HLSL, "PSMain", "ps_5_0")?;
            let join = |h: std::thread::ScopedJoinHandle<'_, Result<Vec<u8>>>| -> Result<Vec<u8>> {
                h.join()
                    .map_err(|_| anyhow!("HLSL compile worker panicked"))?
            };
            Ok((
                join(t0)?,
                join(t1)?,
                join(t2)?,
                join(t3)?,
                join(t4)?,
                join(t5)?,
                pr_ps,
            ))
        })?;

        let mut shadow_depth_vs = None;
        let mut shadow_cutout_vs = None;
        let mut shadow_cutout_ps = None;
        let mut dir_shadow_csm_vs = None;
        let mut dir_shadow_csm_ps = None;
        let mut present_vs = None;
        let mut present_ps = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device.CreateVertexShader(&shadow_vs_bc, None, Some(&mut shadow_depth_vs))?;
            device.CreateVertexShader(&shadow_cutout_vs_bc, None, Some(&mut shadow_cutout_vs))?;
            device.CreatePixelShader(&shadow_cutout_ps_bc, None, Some(&mut shadow_cutout_ps))?;
            device.CreateVertexShader(&csm_vs_bc, None, Some(&mut dir_shadow_csm_vs))?;
            device.CreatePixelShader(&csm_ps_bc, None, Some(&mut dir_shadow_csm_ps))?;
            device.CreateVertexShader(&pr_vs_bc, None, Some(&mut present_vs))?;
            device.CreatePixelShader(&pr_ps_bc, None, Some(&mut present_ps))?;
        }

        let initial_semantics = [
            "POSITION",
            "BLENDWEIGHT",
            "BLENDINDICES",
            "NORMAL",
            "TEXCOORD",
            "BINORMAL",
            "TANGENT",
            "COLOR",
        ];
        let semantic_names = initial_semantics
            .into_iter()
            .map(|s| CString::new(s).unwrap())
            .collect();

        Ok(Self {
            shpks: HashMap::new(),
            vs_cache: HashMap::new(),
            ps_cache: HashMap::new(),
            isgn_cache: HashMap::new(),
            layout_cache: HashMap::new(),
            shadow_layout_cache: HashMap::new(),
            shadow_cutout_layout_cache: HashMap::new(),
            water_caustics_layout_cache: HashMap::new(),
            semantic_names,
            shadow_depth_vs: shadow_depth_vs.unwrap(),
            shadow_depth_vs_bc: shadow_vs_bc,
            shadow_cutout_vs: shadow_cutout_vs.unwrap(),
            shadow_cutout_vs_bc,
            shadow_cutout_ps: shadow_cutout_ps.unwrap(),
            dir_shadow_csm_vs: dir_shadow_csm_vs.unwrap(),
            dir_shadow_csm_ps: dir_shadow_csm_ps.unwrap(),
            present_vs: present_vs.unwrap(),
            present_ps: present_ps.unwrap(),
        })
    }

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

    pub fn load_shpk(&mut self, assets: &mut GameAssets, shpk_name: &str) -> Result<&ShpkPackage> {
        let full_path = if shpk_name.starts_with("shader/") {
            shpk_name.to_string()
        } else {
            format!("shader/sm5/shpk/{shpk_name}")
        };
        if !self.shpks.contains_key(&full_path) {
            let bytes = assets
                .read_shared(&full_path)
                .with_context(|| format!("Reading ShPk {full_path}"))?;
            let pkg = ShpkPackage::parse_shared(&full_path, bytes)?;
            self.shpks.insert(full_path.clone(), pkg);
        }
        Ok(self.shpks.get(&full_path).unwrap())
    }

    pub fn has_shpk(&self, shpk_path: &str) -> bool {
        self.get_shpk(shpk_path).is_some()
    }

    pub fn insert_shpk(&mut self, shpk_path: String, pkg: ShpkPackage) {
        let full_path = if shpk_path.starts_with("shader/") {
            shpk_path
        } else {
            format!("shader/sm5/shpk/{shpk_path}")
        };
        self.shpks.entry(full_path).or_insert(pkg);
    }

    pub fn has_vs(&self, shpk_path: &str, vs_index: u32) -> bool {
        self.vs_cache
            .contains_key(&(shpk_path.to_string(), vs_index))
    }

    pub fn has_ps(&self, shpk_path: &str, ps_index: u32) -> bool {
        self.ps_cache
            .contains_key(&(shpk_path.to_string(), ps_index))
    }

    pub fn insert_vs(&mut self, shpk_path: String, vs_index: u32, vs: ID3D11VertexShader) {
        self.vs_cache.entry((shpk_path, vs_index)).or_insert(vs);
    }

    pub fn insert_ps(&mut self, shpk_path: String, ps_index: u32, ps: ID3D11PixelShader) {
        self.ps_cache.entry((shpk_path, ps_index)).or_insert(ps);
    }

    pub fn get_shpk(&self, shpk_path: &str) -> Option<&ShpkPackage> {
        let full_path = if shpk_path.starts_with("shader/") {
            shpk_path.to_string()
        } else {
            format!("shader/sm5/shpk/{shpk_path}")
        };
        self.shpks.get(&full_path)
    }

    pub fn shpk_count(&self) -> usize {
        self.shpks.len()
    }

    pub fn shader_stage_counts(&self) -> (usize, usize) {
        (self.vs_cache.len(), self.ps_cache.len())
    }

    pub fn get_or_create_vs(
        &mut self,
        device: &ID3D11Device,
        shpk_path: &str,
        vs_index: u32,
    ) -> Result<ID3D11VertexShader> {
        let key = (shpk_path.to_string(), vs_index);
        if let Some(vs) = self.vs_cache.get(&key) {
            return Ok(vs.clone());
        }
        let pkg = self
            .get_shpk(shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bytecode = pkg
            .vertex_shaders
            .bytecode(vs_index as usize)
            .ok_or_else(|| anyhow!("VS index {vs_index} out of bounds in {shpk_path}"))?;
        let mut vs = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device.CreateVertexShader(bytecode, None, Some(&mut vs))?;
        }
        let vs = vs.ok_or_else(|| anyhow!("CreateVertexShader returned null"))?;
        self.vs_cache.insert(key, vs.clone());
        Ok(vs)
    }

    pub fn get_or_create_ps(
        &mut self,
        device: &ID3D11Device,
        shpk_path: &str,
        ps_index: u32,
    ) -> Result<ID3D11PixelShader> {
        let key = (shpk_path.to_string(), ps_index);
        if let Some(ps) = self.ps_cache.get(&key) {
            return Ok(ps.clone());
        }
        let pkg = self
            .get_shpk(shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bytecode = pkg
            .pixel_shaders
            .bytecode(ps_index as usize)
            .ok_or_else(|| anyhow!("PS index {ps_index} out of bounds in {shpk_path}"))?;
        let mut ps = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device.CreatePixelShader(bytecode, None, Some(&mut ps))?;
        }
        let ps = ps.ok_or_else(|| anyhow!("CreatePixelShader returned null"))?;
        self.ps_cache.insert(key, ps.clone());
        Ok(ps)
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

const HLSL_CACHE_VERSION: &[u8] = b"mirage-prism-hlsl-dxbc-v1-opt3\0";

static HLSL_MEM_CACHE: OnceLock<Mutex<HashMap<[u8; 32], Vec<u8>>>> = OnceLock::new();
static HLSL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn hlsl_cache_key(source: &str, entry: &str, target: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(HLSL_CACHE_VERSION);
    hasher.update(target.as_bytes());
    hasher.update([0u8]);
    hasher.update(entry.as_bytes());
    hasher.update([0u8]);
    hasher.update(source.as_bytes());
    hasher.finalize().into()
}

fn hlsl_cache_file(key: &[u8; 32]) -> PathBuf {
    let mut hex = String::with_capacity(64);
    for b in key {
        let _ = write!(hex, "{b:02x}");
    }
    std::env::temp_dir()
        .join("mirage-prism-shader-cache")
        .join(format!("{hex}.dxbc"))
}

fn is_valid_dxbc_blob(bytes: &[u8]) -> bool {
    if bytes.len() < 32 || &bytes[0..4] != b"DXBC" {
        return false;
    }
    let Ok(len_bytes) = <[u8; 4]>::try_from(&bytes[24..28]) else {
        return false;
    };
    u32::from_le_bytes(len_bytes) as usize == bytes.len()
}

fn try_read_cached_dxbc(key: &[u8; 32]) -> Option<Vec<u8>> {
    let mem = HLSL_MEM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = mem.lock()
        && let Some(hit) = guard.get(key)
    {
        return Some(hit.clone());
    }
    let path = hlsl_cache_file(key);
    let bytes = fs::read(&path).ok()?;
    if !is_valid_dxbc_blob(&bytes) {
        return None;
    }
    if let Ok(mut guard) = mem.lock() {
        guard.insert(*key, bytes.clone());
    }
    Some(bytes)
}

fn store_cached_dxbc(key: [u8; 32], bytes: &[u8]) {
    let mem = HLSL_MEM_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = mem.lock() {
        guard.insert(key, bytes.to_vec());
    }
    let path = hlsl_cache_file(&key);
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let seq = HLSL_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!("tmp-{}-{seq}.dxbc", std::process::id()));
    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

pub fn compile_hlsl(source: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let cache_key = hlsl_cache_key(source, entry, target);
    if let Some(cached) = try_read_cached_dxbc(&cache_key) {
        return Ok(cached);
    }
    let entry_c = CString::new(entry)?;
    let target_c = CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: The source byte range, NUL-terminated entry/target strings and output slots live for D3DCompile.
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr().cast()),
            PCSTR(target_c.as_ptr().cast()),
            1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(err) = hr {
        tracing::error!(target: "mirage_prism::renderer::d3d11",
            operation = "shader_compile", hresult = err.code().0, "HLSL compilation failed");
        let msg = errors
            .as_ref()
            // SAFETY: The borrowed error blob owns its reported byte range while the diagnostic string is copied.
            .map(|b| unsafe {
                let slice = std::slice::from_raw_parts(
                    b.GetBufferPointer().cast::<u8>(),
                    b.GetBufferSize(),
                );
                String::from_utf8_lossy(slice).into_owned()
            })
            .unwrap_or_default();
        return Err(crate::diag::CoreError::new(
            "shader_compile_error",
            format!("D3DCompile {entry} ({target}) failed: {err:?}\n{msg}"),
        )
        .with_hresult(err.code().0)
        .into());
    }
    let blob = code.ok_or_else(|| {
        crate::diag::CoreError::new("missing_shader_blob", "D3DCompile returned null blob")
    })?;
    // SAFETY: The owned shader blob keeps GetBufferPointer valid for GetBufferSize bytes until the copy completes.
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
            .to_vec()
    };
    if is_valid_dxbc_blob(&bytes) {
        store_cached_dxbc(cache_key, &bytes);
    }
    Ok(bytes)
}

const SHADOW_DEPTH_VS_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowInstances : register(b1) {
    float4 g_InstRows[33 * 6];
};

float4 VSMain(float4 pos : POSITION, uint instId : SV_InstanceID) : SV_Position {
    uint baseIdx = instId * 6;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0], p),
        dot(g_InstRows[baseIdx + 1], p),
        dot(g_InstRows[baseIdx + 2], p)
    );
    return mul(m_ShadowProj, float4(viewPos, 1.0));
}
"#;

const SHADOW_CUTOUT_HLSL: &str = r#"
cbuffer ShadowCamera : register(b0) {
    row_major float4x4 m_ShadowProj;
};

cbuffer ShadowInstances : register(b1) {
    float4 g_InstRows[33 * 6];
};

struct ShadowCutoutOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

ShadowCutoutOut VSMain(float4 pos : POSITION, float4 uv : TEXCOORD0, uint instId : SV_InstanceID) {
    ShadowCutoutOut o;
    uint baseIdx = instId * 6;
    float4 p = float4(pos.xyz, 1.0);
    float3 viewPos = float3(
        dot(g_InstRows[baseIdx + 0], p),
        dot(g_InstRows[baseIdx + 1], p),
        dot(g_InstRows[baseIdx + 2], p)
    );
    o.pos = mul(m_ShadowProj, float4(viewPos, 1.0));
    o.uv = uv.xy;
    return o;
}

Texture2D<float4> tColor0 : register(t0);
SamplerState sColor0 : register(s0);

void PSMain(ShadowCutoutOut i) {
    if (tColor0.Sample(sColor0, i.uv).a < 0.5) {
        discard;
    }
}
"#;

const DIR_SHADOW_CSM_HLSL: &str = r#"
cbuffer CommonParam : register(b0) {
    float4 m_RenderTargetSize;
    float4 m_ScreenPosToNdc;
};

cbuffer CameraParam : register(b1) {
    float4 m_CameraPad[14];
    row_major float4x4 m_InvProj;
};

cbuffer CsmResolveParam : register(b2) {
    row_major float4x4 m_ShadowFromView[3];
    float4 m_FadeParam;
    float4 m_TexelSize;
};

Texture2D<float>      tDepth       : register(t0);
Texture2DArray<float> tShadowArray : register(t1);
SamplerComparisonState sShadowCmp  : register(s0);

float4 VSMain(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    return float4(p, 0.5, 1.0);
}

float cascade_edge(float3 uvw) {
    return max(max(abs(uvw.x - 0.5), abs(uvw.y - 0.5)), abs(uvw.z - 0.5));
}

float sample_cascade(uint idx, float3 uvw) {
    float z = saturate(uvw.z);
    if (m_TexelSize.z < 0.5) {
        return tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy, (float)idx), z);
    }
    if (m_TexelSize.z < 1.5) {
        float2 h = m_TexelSize.xy * 0.5;
        float s = 0.0;
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2(-h.x, -h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2( h.x, -h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2(-h.x,  h.y), (float)idx), z);
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + float2( h.x,  h.y), (float)idx), z);
        return s * 0.25;
    }
    static const float2 POISSON9[9] = {
        float2( 0.000,  0.000),
        float2(-0.613,  0.341),
        float2( 0.654,  0.295),
        float2(-0.184, -0.731),
        float2( 0.422, -0.588),
        float2(-0.871, -0.228),
        float2( 0.205,  0.869),
        float2(-0.347,  0.805),
        float2( 0.855, -0.264)
    };
    float2 r = m_TexelSize.xy * 1.25;
    float s = 0.0;
    [unroll]
    for (uint k = 0; k < 9; ++k) {
        s += tShadowArray.SampleCmpLevelZero(sShadowCmp, float3(uvw.xy + POISSON9[k] * r, (float)idx), z);
    }
    return s * (1.0 / 9.0);
}

float4 PSMain(float4 pos : SV_Position) : SV_Target {
    float d = tDepth.Load(int3((int2)pos.xy, 0));
    if (d <= 0.000001) {
        return float4(1.0, 1.0, 1.0, 1.0);
    }
    float2 ndc = pos.xy * m_ScreenPosToNdc.xy + m_ScreenPosToNdc.zw;
    float4 vh = mul(m_InvProj, float4(ndc, d, 1.0));
    float3 view_pos = vh.xyz / vh.w;
    float4 vp4 = float4(view_pos, 1.0);

    float limit = 0.495;
    float band = max(m_FadeParam.w, 0.0001);
    uint count = (uint)m_FadeParam.z;

    float shadow = 1.0;
    float3 uvw0 = mul(m_ShadowFromView[0], vp4).xyz;
    float e0 = cascade_edge(uvw0);
    if (e0 < limit) {
        shadow = sample_cascade(0, uvw0);
        if (count > 1 && e0 > limit - band) {
            float3 uvw1 = mul(m_ShadowFromView[1], vp4).xyz;
            if (cascade_edge(uvw1) < limit) {
                shadow = lerp(shadow, sample_cascade(1, uvw1), saturate((e0 - (limit - band)) / band));
            }
        }
    } else if (count > 1) {
        float3 uvw1 = mul(m_ShadowFromView[1], vp4).xyz;
        float e1 = cascade_edge(uvw1);
        if (e1 < limit) {
            shadow = sample_cascade(1, uvw1);
            if (count > 2 && e1 > limit - band) {
                float3 uvw2 = mul(m_ShadowFromView[2], vp4).xyz;
                if (cascade_edge(uvw2) < limit) {
                    shadow = lerp(shadow, sample_cascade(2, uvw2), saturate((e1 - (limit - band)) / band));
                }
            }
        } else if (count > 2) {
            float3 uvw2 = mul(m_ShadowFromView[2], vp4).xyz;
            if (cascade_edge(uvw2) < limit) {
                shadow = sample_cascade(2, uvw2);
            }
        }
    }

    if (m_FadeParam.y > 0.0) {
        float fade = saturate((-view_pos.z - m_FadeParam.x) * m_FadeParam.y);
        shadow = lerp(shadow, 1.0, fade * fade);
    }
    return float4(shadow, shadow, shadow, shadow);
}
"#;

const PRESENT_HLSL: &str = r#"
cbuffer PresentParam : register(b0) {
    uint g_Mode;
    float g_Exposure;
    float g_Width;
    float g_Height;
};

Texture2D<float4> tHdr        : register(t0);
Texture2D<float4> tGBuf0      : register(t1);
Texture2D<float4> tGBuf1      : register(t2);
Texture2D<float4> tGBuf2      : register(t3);
Texture2D<float4> tLightDif   : register(t4);
Texture2D<float>  tDepth      : register(t5);
Texture2D<float>  tOcclusion  : register(t6);
Texture2D<float>  tShadowMask : register(t7);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id == 1) ? 3.0 : -1.0, (id == 2) ? 3.0 : -1.0);
    o.pos = float4(p, 0.5, 1.0);
    o.uv = float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}

float3 ACESFilm(float3 x) {
    float a = 2.51;
    float b = 0.03;
    float c = 2.43;
    float d = 0.59;
    float e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

float4 PSMain(VSOut input) : SV_Target {
    int3 coord = int3((int2)input.pos.xy, 0);
    float d = tDepth.Load(coord);

    if (d <= 0.000001) {
        if (g_Mode == 6) {
            return float4(0.0, 0.0, 0.0, 1.0);
        }
        if (g_Mode == 8 || g_Mode == 9) {
            return float4(1.0, 1.0, 1.0, 1.0);
        }
        float3 bg = lerp(float3(0.08, 0.09, 0.12), float3(0.16, 0.19, 0.25), saturate(input.uv.y));
        return float4(bg, 1.0);
    }

    if (g_Mode == 2) {
        return float4(tGBuf2.Load(coord).rgb, 1.0);
    } else if (g_Mode == 3) {
        return float4(tGBuf0.Load(coord).rgb, 1.0);
    } else if (g_Mode == 4) {
        return float4(tGBuf1.Load(coord).rgb, 1.0);
    } else if (g_Mode == 5) {
        float3 ld = ACESFilm(max(tLightDif.Load(coord).rgb, 0.0));
        return float4(pow(ld, 1.0 / 2.2), 1.0);
    } else if (g_Mode == 6) {
        float vis = pow(saturate(d), 0.25);
        return float4(vis, vis, vis, 1.0);
    } else if (g_Mode == 8) {
        float ao = saturate(tOcclusion.Load(coord));
        return float4(ao, ao, ao, 1.0);
    } else if (g_Mode == 9) {
        float sh = saturate(tShadowMask.Load(coord));
        return float4(sh, sh, sh, 1.0);
    }

    // bg_composite writes sqrt(linear) into hdr_composite
    float3 compSqrt = max(tHdr.Load(coord).rgb, 0.0);
    float3 hdrLinear = (compSqrt * compSqrt) * g_Exposure;
    float3 mapped = ACESFilm(hdrLinear);
    return float4(pow(mapped, 1.0 / 2.2), 1.0);
}
"#;
