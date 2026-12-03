mod builtin_hlsl;
mod disk_cache;
mod dxbc_isgn;
mod input_layouts;

pub use builtin_hlsl::compile_hlsl;
pub use disk_cache::{
    ShaderCacheClearReport, clear_shader_cache, set_shader_cache_dir, shader_cache_dir,
};
pub use dxbc_isgn::{DxbcInputElement, parse_dxbc_isgn};
pub use input_layouts::{vertex_type_to_dxgi, vertex_usage_to_semantic};

use std::collections::HashMap;
use std::ffi::CString;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11InputLayout, ID3D11PixelShader, ID3D11VertexShader,
};

use crate::assets::GameAssets;
use crate::assets::shpk::ShpkPackage;

use builtin_hlsl::{DIR_SHADOW_CSM_HLSL, PRESENT_HLSL, SHADOW_CUTOUT_HLSL, SHADOW_DEPTH_VS_HLSL};
use input_layouts::{LayoutKey, ShadowCutoutLayoutKey, ShadowLayoutKey};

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
        let jobs: [(&'static str, &'static str, &'static str); 7] = [
            (SHADOW_DEPTH_VS_HLSL, "VSMain", "vs_5_0"),
            (SHADOW_CUTOUT_HLSL, "VSMain", "vs_5_0"),
            (SHADOW_CUTOUT_HLSL, "PSMain", "ps_5_0"),
            (DIR_SHADOW_CSM_HLSL, "VSMain", "vs_5_0"),
            (DIR_SHADOW_CSM_HLSL, "PSMain", "ps_5_0"),
            (PRESENT_HLSL, "VSMain", "vs_5_0"),
            (PRESENT_HLSL, "PSMain", "ps_5_0"),
        ];
        let tasks: Vec<_> = jobs
            .into_iter()
            .map(|(src, entry, target)| {
                move |_: &mut crate::assets::SqPackReaderPool| compile_hlsl(src, entry, target)
            })
            .collect();
        let mut compiled = crate::assets::global_worker_pool()
            .run_all(tasks)
            .into_iter();
        let shadow_vs_bc = compiled.next().expect("slot 0")?;
        let shadow_cutout_vs_bc = compiled.next().expect("slot 1")?;
        let shadow_cutout_ps_bc = compiled.next().expect("slot 2")?;
        let csm_vs_bc = compiled.next().expect("slot 3")?;
        let csm_ps_bc = compiled.next().expect("slot 4")?;
        let pr_vs_bc = compiled.next().expect("slot 5")?;
        let pr_ps_bc = compiled.next().expect("slot 6")?;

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
}
