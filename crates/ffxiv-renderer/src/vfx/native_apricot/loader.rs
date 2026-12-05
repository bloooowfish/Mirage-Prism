use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11PixelShader, ID3D11VertexShader};

use super::scene_keys::{
    APRICOT_PASS_0, ApricotSceneRequest, ApricotShpkKind, build_apricot_scene_keys,
};
use crate::assets::shpk::{NodePass, ShpkPackage};
use crate::assets::{FastSqPack, SqPackReaderPool, global_worker_pool};
use crate::renderer::d3d_helpers::dxbc_ps_output_count;

pub const APRICOT_SHPK_PATHS: [&str; 4] = [
    "shader/sm5/shpk/apricot_powder.shpk",
    "shader/sm5/shpk/apricot_shape.shpk",
    "shader/sm5/shpk/apricot_model.shpk",
    "shader/sm5/shpk/apricot_lightmodel.shpk",
];

pub const APRICOT_DECAL_SHPK_PATHS: [&str; 2] = [
    "shader/sm5/shpk/apricot_decal.shpk",
    "shader/sm5/shpk/apricot_gbuffer_decal.shpk",
];

pub const APRICOT_SAMPLER_TONEMAP: u32 = 0x5925_95B8;
pub const APRICOT_SAMPLER_DOF_LUT: u32 = 0x1DDF_1E70;

pub(crate) const ALL_APRICOT_PATHS: [&str; 6] = [
    APRICOT_SHPK_PATHS[0],
    APRICOT_SHPK_PATHS[1],
    APRICOT_SHPK_PATHS[2],
    APRICOT_SHPK_PATHS[3],
    APRICOT_DECAL_SHPK_PATHS[0],
    APRICOT_DECAL_SHPK_PATHS[1],
];

pub(crate) fn kind_slot_index(kind: ApricotShpkKind) -> usize {
    match kind {
        ApricotShpkKind::Powder => 0,
        ApricotShpkKind::Shape => 1,
        ApricotShpkKind::Model => 2,
        ApricotShpkKind::LightModel => 3,
        ApricotShpkKind::Decal => 4,
        ApricotShpkKind::GBufferDecal => 5,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApricotCbSlot {
    VsViewProj,
    VsProjInv,
    VsPerInstance,
    PsViewProjInv,
    PsInstanceExtra,
    PsDocument,
    PsModelSpecific,
    PsModelLight,
    PsToneMap,
    PsDofCoc,
    PsParameters,
    PsUvTransform,
    PsShading,
    PsDecalSpecific,
    ZeroFallback,
}

impl ApricotCbSlot {
    pub fn from_id(id: u32) -> Self {
        match id {
            0xFE4B_6980 => Self::VsViewProj,
            0x53CF_4462 => Self::VsProjInv,
            0x3AA5_C7E1 => Self::VsPerInstance,
            0xAC2A_66C9 => Self::PsViewProjInv,
            0xFCAC_9DDA => Self::PsInstanceExtra,
            0x3AC5_1127 => Self::PsDocument,
            0x1FEB_F18F => Self::PsModelSpecific,
            0x988D_1ABE => Self::PsModelLight,
            0x5384_C172 => Self::PsToneMap,
            0x5D9C_EADA => Self::PsDofCoc,
            0xABCD_80A5 => Self::PsParameters,
            0x22F9_941B => Self::PsUvTransform,
            0xE526_7DD8 => Self::PsShading,
            0x3438_DAFC => Self::PsDecalSpecific,
            _ => Self::ZeroFallback,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApricotTexSlot {
    Color1,
    Color2,
    Color3,
    Color4,
    Distortion,
    Normal,
    Palette,
    Reflection,
    Depth,
    ToneMap,
    DofLut,
    WhiteFallback,
}

impl ApricotTexSlot {
    pub fn from_id(id: u32) -> Self {
        match id {
            0x77B7_4A36 => Self::Color1,
            0xEEBE_1B8C => Self::Color2,
            0x99B9_2B1A => Self::Color3,
            0x07DD_BEB9 => Self::Color4,
            0xD703_3544 => Self::Distortion,
            0x0C5E_C1F1 => Self::Normal,
            0x7817_77B1 => Self::Palette,
            0xF33E_870F => Self::Reflection,
            0x2C8F_F4B0 => Self::Depth,
            APRICOT_SAMPLER_TONEMAP => Self::ToneMap,
            APRICOT_SAMPLER_DOF_LUT => Self::DofLut,
            _ => Self::WhiteFallback,
        }
    }
}

pub struct CompiledApricotVs {
    pub shader: ID3D11VertexShader,
    pub cbs: Vec<(u32, ApricotCbSlot)>,
}

pub struct CompiledApricotPs {
    pub shader: ID3D11PixelShader,
    pub cbs: Vec<(u32, ApricotCbSlot)>,
    pub texs: Vec<(u32, ApricotTexSlot)>,
    pub sams: Vec<(u32, ApricotTexSlot)>,
}

pub struct LoadedApricotPackage {
    pub path: &'static str,
    pub pkg: ShpkPackage,
    pub node_count: usize,
    pub vs_count: usize,
    pub ps_count: usize,
    pub default_vs: ID3D11VertexShader,
    pub default_ps: ID3D11PixelShader,
    pub ps_rt_count: u32,
    pub has_tonemap_sampler: bool,
    pub has_dof_lut_sampler: bool,
    pub(crate) selector_cache: HashMap<ApricotSceneRequest, NodePass>,
    pub(crate) vs_cache: HashMap<u32, CompiledApricotVs>,
    ps_cache: HashMap<u32, CompiledApricotPs>,
}

impl LoadedApricotPackage {
    pub(crate) fn load_from_fast(
        device: &ID3D11Device,
        fast: &FastSqPack,
        path: &'static str,
    ) -> Result<Self> {
        let mut pool = fast.new_reader_pool();
        Self::load_from_fast_with_pool(device, fast, &mut pool, path)
    }

    pub(crate) fn load_from_fast_with_pool(
        device: &ID3D11Device,
        fast: &FastSqPack,
        pool: &mut SqPackReaderPool,
        path: &'static str,
    ) -> Result<Self> {
        let bytes = fast
            .read_with_pool(path, pool)
            .with_context(|| format!("missing retail Apricot shader package: {path}"))?;
        let pkg = ShpkPackage::parse_shared(path, Arc::from(bytes))?;
        Self::from_package(device, path, pkg)
    }

    /// Builds the package's default PASS_0 shaders from an already parsed ShPk.
    pub(crate) fn from_package(
        device: &ID3D11Device,
        path: &'static str,
        pkg: ShpkPackage,
    ) -> Result<Self> {
        let pass = pkg
            .select_pass_by_id(&[], &[], APRICOT_PASS_0)
            .ok_or_else(|| anyhow!("{path} missing PASS_0 (0x{APRICOT_PASS_0:08X})"))?;
        let vs_prog = pkg
            .vertex_shaders
            .get(pass.vs_index as usize)
            .ok_or_else(|| anyhow!("{path} invalid vs_index {}", pass.vs_index))?;
        let ps_prog = pkg
            .pixel_shaders
            .get(pass.ps_index as usize)
            .ok_or_else(|| anyhow!("{path} invalid ps_index {}", pass.ps_index))?;

        let mut default_vs = None;
        let mut default_ps = None;
        // SAFETY: Both bytecode slices and shader output slots remain live during the device calls.
        unsafe {
            device
                .CreateVertexShader(&vs_prog.bytecode, None, Some(&mut default_vs))
                .with_context(|| format!("CreateVertexShader failed for {path}"))?;
            device
                .CreatePixelShader(&ps_prog.bytecode, None, Some(&mut default_ps))
                .with_context(|| format!("CreatePixelShader failed for {path}"))?;
        }
        let default_vs = default_vs.ok_or_else(|| anyhow!("null VS for {path}"))?;
        let default_ps = default_ps.ok_or_else(|| anyhow!("null PS for {path}"))?;

        let ps_rt_count = dxbc_ps_output_count(&ps_prog.bytecode);
        let has_tonemap_sampler = ps_prog
            .samplers
            .iter()
            .chain(ps_prog.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_TONEMAP);
        let has_dof_lut_sampler = ps_prog
            .samplers
            .iter()
            .chain(ps_prog.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_DOF_LUT);

        let mut vs_cache = HashMap::new();
        vs_cache.insert(
            pass.vs_index,
            CompiledApricotVs {
                shader: default_vs.clone(),
                cbs: vs_prog
                    .cbs
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                    .collect(),
            },
        );
        let mut ps_cache = HashMap::new();
        ps_cache.insert(
            pass.ps_index,
            CompiledApricotPs {
                shader: default_ps.clone(),
                cbs: ps_prog
                    .cbs
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                    .collect(),
                texs: ps_prog
                    .textures
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                    .collect(),
                sams: ps_prog
                    .samplers
                    .iter()
                    .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                    .collect(),
            },
        );

        Ok(Self {
            path,
            node_count: pkg.nodes.len(),
            vs_count: pkg.vertex_shaders.len(),
            ps_count: pkg.pixel_shaders.len(),
            pkg,
            default_vs,
            default_ps,
            ps_rt_count,
            has_tonemap_sampler,
            has_dof_lut_sampler,
            selector_cache: HashMap::new(),
            vs_cache,
            ps_cache,
        })
    }

    pub(crate) fn resolve_and_compile(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        req: ApricotSceneRequest,
    ) -> Result<(u32, u32)> {
        let pass = if let Some(&cached) = self.selector_cache.get(&req) {
            cached
        } else {
            let (ov, hard) = build_apricot_scene_keys(kind, &req);
            let p = self
                .pkg
                .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
                .ok_or_else(|| anyhow!("{} missing PASS_0 fallback", self.path))?;
            self.selector_cache.insert(req, p);
            p
        };

        if !self.vs_cache.contains_key(&pass.vs_index) {
            let vs_prog = self
                .pkg
                .vertex_shaders
                .get(pass.vs_index as usize)
                .ok_or_else(|| anyhow!("{} invalid vs_index {}", self.path, pass.vs_index))?;
            let mut vs = None;
            // SAFETY: The selected bytecode and writable output slot live through vertex shader creation.
            unsafe {
                device
                    .CreateVertexShader(&vs_prog.bytecode, None, Some(&mut vs))
                    .with_context(|| {
                        format!(
                            "CreateVertexShader failed for {} vs={}",
                            self.path, pass.vs_index
                        )
                    })?;
            }
            self.vs_cache.insert(
                pass.vs_index,
                CompiledApricotVs {
                    shader: vs.ok_or_else(|| anyhow!("null VS"))?,
                    cbs: vs_prog
                        .cbs
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                        .collect(),
                },
            );
        }

        if !self.ps_cache.contains_key(&pass.ps_index) {
            let ps_prog = self
                .pkg
                .pixel_shaders
                .get(pass.ps_index as usize)
                .ok_or_else(|| anyhow!("{} invalid ps_index {}", self.path, pass.ps_index))?;
            let mut ps = None;
            // SAFETY: The selected bytecode and writable output slot live through pixel shader creation.
            unsafe {
                device
                    .CreatePixelShader(&ps_prog.bytecode, None, Some(&mut ps))
                    .with_context(|| {
                        format!(
                            "CreatePixelShader failed for {} ps={}",
                            self.path, pass.ps_index
                        )
                    })?;
            }
            self.ps_cache.insert(
                pass.ps_index,
                CompiledApricotPs {
                    shader: ps.ok_or_else(|| anyhow!("null PS"))?,
                    cbs: ps_prog
                        .cbs
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotCbSlot::from_id(r.id)))
                        .collect(),
                    texs: ps_prog
                        .textures
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                        .collect(),
                    sams: ps_prog
                        .samplers
                        .iter()
                        .map(|r| (u32::from(r.slot), ApricotTexSlot::from_id(r.id)))
                        .collect(),
                },
            );
        }

        Ok((pass.vs_index, pass.ps_index))
    }

    pub fn compiled(
        &self,
        vs_idx: u32,
        ps_idx: u32,
    ) -> Result<(&CompiledApricotVs, &CompiledApricotPs)> {
        let vs = self
            .vs_cache
            .get(&vs_idx)
            .with_context(|| format!("{} unprepared VS {vs_idx}", self.path))?;
        let ps = self
            .ps_cache
            .get(&ps_idx)
            .with_context(|| format!("{} unprepared PS {ps_idx}", self.path))?;
        Ok((vs, ps))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ApricotNeededKinds {
    pub powder: bool,
    pub shape: bool,
    pub model: bool,
    pub light_model: bool,
    pub decal: bool,
    pub gbuffer_decal: bool,
}

impl ApricotNeededKinds {
    fn as_flags(self) -> [bool; 6] {
        [
            self.powder,
            self.shape,
            self.model,
            self.light_model,
            self.decal,
            self.gbuffer_decal,
        ]
    }
}

/// Loads the needed Apricot packages, reusing `prefetched` parsed ShPks (keyed by path) and
/// reading the rest.
pub(super) fn load_apricot_packages(
    device: &ID3D11Device,
    fast: &Arc<FastSqPack>,
    needed: ApricotNeededKinds,
    mut prefetched: HashMap<String, ShpkPackage>,
) -> Result<[Option<LoadedApricotPackage>; 6]> {
    let flags = needed.as_flags();
    let mut indices = Vec::with_capacity(6);
    let mut tasks = Vec::with_capacity(6);
    for (idx, flag) in flags.into_iter().enumerate() {
        if flag {
            let dev = device.clone();
            let fast_ref = Arc::clone(fast);
            let path = ALL_APRICOT_PATHS[idx];
            let parsed = prefetched.remove(path);
            indices.push(idx);
            tasks.push(move |pool: &mut SqPackReaderPool| match parsed {
                Some(pkg) => LoadedApricotPackage::from_package(&dev, path, pkg),
                None => LoadedApricotPackage::load_from_fast_with_pool(&dev, &fast_ref, pool, path),
            });
        }
    }
    let loaded = global_worker_pool().run_all(tasks);
    let mut slots: [Option<LoadedApricotPackage>; 6] = [None, None, None, None, None, None];
    for (idx, res) in indices.into_iter().zip(loaded) {
        slots[idx] = Some(res?);
    }
    Ok(slots)
}
