mod env_slices;
mod textures;
pub use env_slices::EnvSlicePlan;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, ID3D11Buffer,
    ID3D11Device, ID3D11PixelShader, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};

use crate::assets::mdl::{RawMdl, RawMesh};
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{
    NodePass, PASS_G_OPAQUE, PASS_G_SEMITRANSPARENCY, PASS_LIGHTING_SEMITRANSPARENCY, PASS_WATER,
    ShpkPackage, StageResource, WATER_KEY_GET_RLR, WATER_VAL_RLR_ON, build_bg_scene_overrides,
};
use crate::assets::{GameAssets, SqPackLocation, normalize_path};
use crate::renderer::shaders::ShaderCache;

pub(crate) use textures::load_multi_cubemap_array_srv;
#[cfg(test)]
pub use textures::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
use textures::{Decoded2dTex, create_2d_tex_from_bytes};
pub use textures::{
    SystemTextures, create_1x1_bgra_srv, create_2d_srv, create_aniso_sampler,
    create_immutable_buffer, load_cubemap_array_srv,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CbRole {
    Camera,
    Instancing,
    PrevInstancing,
    Material,
    PbrCommon,
    Wetness,
    WavingParam,
    PrevWavingParam,
    DecalParam,
    Common,
    AmbientParam,
    AmbientExtra,
    WaterParam,
    LightShaftParam,
    LightShaftInst,
    Zero,
}

impl CbRole {
    pub fn from_name(name: &str) -> Self {
        match name {
            "g_CameraParameter" => Self::Camera,
            "g_InstancingData" => Self::Instancing,
            "g_PreviousInstancingData" => Self::PrevInstancing,
            "g_MaterialParameter" => Self::Material,
            "g_PbrParameterCommon" => Self::PbrCommon,
            "g_WetnessParameter" => Self::Wetness,
            "g_WavingParam" => Self::WavingParam,
            "g_PreviousWavingParam" => Self::PrevWavingParam,
            "g_DecalParameter" => Self::DecalParam,
            "g_CommonParameter" => Self::Common,
            "g_AmbientParam" => Self::AmbientParam,
            "g_AmbientExtra" => Self::AmbientExtra,
            "g_WaterParameter" => Self::WaterParam,
            "g_Parameter" => Self::LightShaftParam,
            "g_InstanceParameter" => Self::LightShaftInst,
            _ => Self::Zero,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysTexRole {
    Depth,
    VPosition,
    LightDiffuse,
    LightSpecular,
    ReflectionArray,
    ReflectionCube,
    WaterReflectionMap,
    RefractionMap,
    Caustics3D,
    Caustics02,
    WaterFresnel,
    WaterDistortion,
    WaterNoise,
    Dither,
    BlueNoise,
    SssKernel,
    DetailNormal,
    DetailColor,
}

impl SysTexRole {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "g_SamplerDepth" => Some(Self::Depth),
            "g_SamplerVPosition" => Some(Self::VPosition),
            "g_SamplerLightDiffuse" => Some(Self::LightDiffuse),
            "g_SamplerLightSpecular" => Some(Self::LightSpecular),
            "g_SamplerReflectionArray" => Some(Self::ReflectionArray),
            "g_SamplerReflection" | "g_SamplerCubeMap" => Some(Self::ReflectionCube),
            "g_SamplerReflectionMap" => Some(Self::WaterReflectionMap),
            "g_SamplerRefractionMap" => Some(Self::RefractionMap),
            "g_SamplerCaustics" => Some(Self::Caustics3D),
            "g_SamplerCaustics02" => Some(Self::Caustics02),
            "g_SamplerFresnel" => Some(Self::WaterFresnel),
            "g_SamplerDistortion" => Some(Self::WaterDistortion),
            "g_SamplerNoise" => Some(Self::WaterNoise),
            "g_SamplerDither" => Some(Self::Dither),
            "g_SamplerBlueNoise" => Some(Self::BlueNoise),
            "g_SamplerSssKernel" => Some(Self::SssKernel),
            "g_SamplerDetailNormalMap" => Some(Self::DetailNormal),
            "g_SamplerDetailColorMap" => Some(Self::DetailColor),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VsSrvRole {
    JointMatrixArray,
    JointMatrixArrayPrev,
}

impl VsSrvRole {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "g_JointMatrixArray" => Some(Self::JointMatrixArray),
            "g_JointMatrixArrayPrev" => Some(Self::JointMatrixArrayPrev),
            _ => None,
        }
    }
}

pub struct GpuModel {
    pub vb: ID3D11Buffer,
    pub ib: ID3D11Buffer,
    pub meshes: Vec<RawMesh>,
}

#[derive(Clone)]
pub struct MaterialPassBinding {
    pub vs_index: u32,
    pub ps_index: u32,
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub vs_sys_srvs: Vec<(u32, VsSrvRole)>,
    pub sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub sys_sampler_slots: Vec<(u32, SysTexRole)>,
    pub ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
    pub max_srv_slot: u32,
    pub max_sampler_slot: u32,
    pub vs_cbs: Vec<(u32, CbRole)>,
    pub ps_cbs: Vec<(u32, CbRole)>,
}

#[derive(Clone)]
pub struct GpuMaterial {
    pub shpk_path: String,
    pub vs_index: u32,
    pub ps_index: u32,
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub material_cb: ID3D11Buffer,
    pub two_sided: bool,
    pub shadow_material_selector: u32,
    pub is_transparent: bool,
    pub is_water: bool,
    pub is_lightshaft: bool,
    pub is_decal: bool,
    pub caustics_refract_rgb: [f32; 3],
    pub decal_param: [f32; 4],
    pub decal_mat0: [f32; 4],
    pub decal_mat1: [f32; 4],
    pub vs_sys_srvs: Vec<(u32, VsSrvRole)>,
    pub sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub sys_sampler_slots: Vec<(u32, SysTexRole)>,
    pub ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
    pub max_srv_slot: u32,
    pub max_sampler_slot: u32,
    pub cutout_srv: Option<ID3D11ShaderResourceView>,
    pub cutout_sampler: Option<ID3D11SamplerState>,
    pub cutout_sampler_uv_mode: Option<(u8, u8)>,
    pub vs_cbs: Vec<(u32, CbRole)>,
    pub ps_cbs: Vec<(u32, CbRole)>,
    pub water_g_semi: Option<MaterialPassBinding>,
    pub water_light_semi: Option<MaterialPassBinding>,
    pub water_rlr: Option<MaterialPassBinding>,
    pub texture_paths: Vec<String>,
}

pub struct GpuCache {
    pub models: HashMap<String, GpuModel>,
    pub materials: HashMap<(String, bool, bool), Option<GpuMaterial>>,
    pub textures: HashMap<String, ID3D11ShaderResourceView>,
    pub samplers: HashMap<(u8, u8), ID3D11SamplerState>,
    pub max_anisotropy: u32,
    pub white_srv: ID3D11ShaderResourceView,
    pub flat_normal_srv: ID3D11ShaderResourceView,
    pub mid_spec_srv: ID3D11ShaderResourceView,
    pub default_wrap_sampler: ID3D11SamplerState,
    pub total_tex_bytes: usize,
    pub skipped_materials: Vec<String>,
    texture_fallbacks: TextureFallbacks,
    prefetched_mtrls: HashMap<String, MtrlFile>,
    use_gen: u64,
    model_last_used: HashMap<String, u64>,
    material_last_used: HashMap<(String, bool, bool), u64>,
    texture_meta: HashMap<String, (usize, u64)>,
}

#[derive(Default)]
struct TextureFallbacks {
    missing: usize,
    unsupported: usize,
    truncated: usize,
}

impl TextureFallbacks {
    fn record(counter: &mut usize, reason: &'static str, format: Option<u32>) {
        *counter = counter.saturating_add(1);
        if counter.is_power_of_two() {
            tracing::warn!(target: "mirage_prism::renderer::d3d11", error_kind = reason,
                count = *counter, format, "Using fallback texture");
        }
    }

    fn missing(&mut self) {
        Self::record(&mut self.missing, "missing_texture", None);
    }

    fn unsupported(&mut self, format: u32) {
        Self::record(
            &mut self.unsupported,
            "unsupported_texture_format",
            Some(format),
        );
    }

    fn truncated(&mut self) {
        Self::record(&mut self.truncated, "truncated_texture", None);
    }
}

type CutoutBinding = (
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11SamplerState>,
    Option<(u8, u8)>,
);

fn extract_cutout_binding(
    ps_textures_decl: &[StageResource],
    ps_samplers_decl: &[StageResource],
    ps_srvs: &[Option<ID3D11ShaderResourceView>; 16],
    ps_samplers: &[Option<ID3D11SamplerState>; 16],
    ps_sampler_uv_modes: &[Option<(u8, u8)>; 16],
) -> CutoutBinding {
    let color0_tex_decl = ps_textures_decl
        .iter()
        .find(|d| d.name == "g_SamplerColorMap0")
        .or_else(|| {
            ps_textures_decl
                .iter()
                .find(|d| d.name.contains("ColorMap0") || d.name.contains("Color"))
        });
    let color0_sam_decl = ps_samplers_decl
        .iter()
        .find(|d| d.name == "g_SamplerColorMap0")
        .or_else(|| {
            ps_samplers_decl
                .iter()
                .find(|d| d.name.contains("ColorMap0") || d.name.contains("Color"))
        });
    let c_srv =
        color0_tex_decl.and_then(|d| ps_srvs.get(usize::from(d.slot)).and_then(|s| s.clone()));
    let c_samp_slot = color0_sam_decl
        .or(color0_tex_decl)
        .map(|d| usize::from(d.slot));
    let c_samp = color0_sam_decl
        .and_then(|d| ps_samplers.get(usize::from(d.slot)).and_then(|s| s.clone()))
        .or_else(|| {
            color0_tex_decl
                .and_then(|d| ps_samplers.get(usize::from(d.slot)).and_then(|s| s.clone()))
        });
    let c_uv = c_samp_slot.and_then(|slot| ps_sampler_uv_modes.get(slot).copied().flatten());
    (c_srv, c_samp, c_uv)
}

type BuiltPassBinding = (
    MaterialPassBinding,
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11SamplerState>,
    Option<(u8, u8)>,
);

struct SelectedMaterialPasses {
    primary: NodePass,
    g_semi: Option<NodePass>,
    l_semi: Option<NodePass>,
    rlr: Option<NodePass>,
}

fn prefetch_worker_count(item_count: usize) -> usize {
    let hw = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    hw.min(item_count.max(1))
}

fn shpk_full_path(shpk_name: &str) -> String {
    if shpk_name.starts_with("shader/") {
        shpk_name.to_string()
    } else {
        format!("shader/sm5/shpk/{shpk_name}")
    }
}

fn select_material_passes(
    pkg: &ShpkPackage,
    mtrl: &MtrlFile,
    shpk_path: &str,
    enable_dither: bool,
    movable: bool,
) -> Option<SelectedMaterialPasses> {
    let is_water = shpk_path.ends_with("water.shpk");
    let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
    let is_decal = shpk_path.ends_with("bgdecal.shpk");
    let subview_main = [
        crate::assets::xiv_crc("Default"),
        crate::assets::xiv_crc("SUB_VIEW_MAIN"),
    ];
    let primary = if is_water {
        pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_WATER)
            .or_else(|| pkg.select_main_pass(&mtrl.shader_keys))
    } else if !is_lightshaft && !is_decal && (mtrl.has_additional_data || enable_dither || movable)
    {
        let mut attempts: Vec<(bool, bool, bool)> = Vec::with_capacity(6);
        if mtrl.has_additional_data {
            attempts.push((true, enable_dither, movable));
        }
        attempts.push((false, enable_dither, movable));
        if enable_dither && movable {
            attempts.push((false, false, movable));
            attempts.push((false, enable_dither, false));
        }
        if mtrl.has_additional_data && (enable_dither || movable) {
            attempts.push((true, false, false));
        }
        if enable_dither || movable {
            attempts.push((false, false, false));
        }

        let mut chosen = None;
        for (par, dit, mov) in attempts {
            let ov = build_bg_scene_overrides(mtrl.data_flags, par, dit, mov);
            if pkg
                .select_node_with_scene_keys(&ov, &mtrl.shader_keys, subview_main)
                .is_some()
            {
                chosen = pkg.select_main_pass_with_scene_keys(&ov, &mtrl.shader_keys);
                if chosen.is_some() {
                    break;
                }
            }
        }
        chosen.or_else(|| pkg.select_main_pass(&mtrl.shader_keys))
    } else {
        pkg.select_main_pass(&mtrl.shader_keys)
    }?;
    let (g_semi, l_semi, rlr) = if is_water {
        (
            pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_G_SEMITRANSPARENCY),
            pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_LIGHTING_SEMITRANSPARENCY),
            pkg.select_pass_by_id(
                &[(WATER_KEY_GET_RLR, WATER_VAL_RLR_ON)],
                &mtrl.shader_keys,
                PASS_WATER,
            ),
        )
    } else {
        (None, None, None)
    };
    Some(SelectedMaterialPasses {
        primary,
        g_semi,
        l_semi,
        rlr,
    })
}

#[derive(Default)]
struct MaterialPrefetchTargets {
    vs: BTreeSet<(String, u32)>,
    ps: BTreeSet<(String, u32)>,
    texs: BTreeSet<String>,
}

fn collect_pass_resources(
    pkg: &ShpkPackage,
    mtrl: &MtrlFile,
    shpk_path: &str,
    pass: NodePass,
    shaders: &ShaderCache,
    existing_textures: &HashMap<String, ID3D11ShaderResourceView>,
    targets: &mut MaterialPrefetchTargets,
) -> bool {
    if pkg.vertex_shaders.get(pass.vs_index as usize).is_none() {
        return false;
    }
    let Some(ps_stage) = pkg.pixel_shaders.get(pass.ps_index as usize) else {
        return false;
    };
    if !shaders.has_vs(shpk_path, pass.vs_index) {
        targets.vs.insert((shpk_path.to_string(), pass.vs_index));
    }
    if !shaders.has_ps(shpk_path, pass.ps_index) {
        targets.ps.insert((shpk_path.to_string(), pass.ps_index));
    }
    let mut slot_filled = [false; 16];
    for decl in &ps_stage.samplers {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id)
            && !slot_filled[slot]
            && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
            && !tex_path.is_empty()
        {
            slot_filled[slot] = true;
            if !existing_textures.contains_key(tex_path) {
                targets.texs.insert(tex_path.clone());
            }
        }
    }
    for decl in &ps_stage.textures {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id)
            && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
            && !tex_path.is_empty()
            && !existing_textures.contains_key(tex_path)
        {
            targets.texs.insert(tex_path.clone());
        }
    }
    true
}

fn prefetch_mtrl_files(
    fast: &Arc<crate::assets::FastSqPack>,
    unique_mtrls: Vec<String>,
) -> Result<Vec<(String, MtrlFile)>> {
    if unique_mtrls.is_empty() {
        return Ok(Vec::new());
    }
    let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique_mtrls
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let loc = fast.locate(&normalize_path(&p));
            (i, p, loc)
        })
        .collect();
    jobs.sort_by(|a, b| {
        let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
    });
    let workers = prefetch_worker_count(jobs.len());
    let chunk_size = jobs.len().div_ceil(workers);
    let mut parsed_mtrls: Vec<(usize, String, Result<MtrlFile>)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in jobs.chunks(chunk_size) {
            handles.push(s.spawn(move || {
                let mut pool = fast.new_reader_pool();
                let mut out = Vec::with_capacity(chunk.len());
                for (orig_idx, path, loc) in chunk {
                    let res = match loc {
                        Some(loc) => fast
                            .read_location(loc, &mut pool)
                            .with_context(|| format!("Reading MTRL {path}"))
                            .and_then(|bytes| {
                                MtrlFile::parse(&bytes)
                                    .with_context(|| format!("Parsing MTRL {path}"))
                            }),
                        None => Err(anyhow!("Reading MTRL {path}: not found")),
                    };
                    out.push((*orig_idx, path.clone(), res));
                }
                out
            }));
        }
        let mut all = Vec::with_capacity(jobs.len());
        for h in handles {
            all.extend(h.join().expect("MTRL prefetch worker panicked"));
        }
        all
    });
    parsed_mtrls.sort_by_key(|(idx, _, _)| *idx);
    let mut out = Vec::with_capacity(parsed_mtrls.len());
    for (_, path, res) in parsed_mtrls {
        out.push((path, res?));
    }
    Ok(out)
}

fn prefetch_shpk_files(
    fast: &Arc<crate::assets::FastSqPack>,
    unique_shpks: Vec<String>,
) -> Result<Vec<(String, ShpkPackage)>> {
    if unique_shpks.is_empty() {
        return Ok(Vec::new());
    }
    let workers = prefetch_worker_count(unique_shpks.len());
    let chunk_size = unique_shpks.len().div_ceil(workers);
    let mut loaded: Vec<(usize, String, Result<ShpkPackage>)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for (ci, chunk) in unique_shpks.chunks(chunk_size).enumerate() {
            let base_idx = ci * chunk_size;
            handles.push(s.spawn(move || {
                let mut pool = fast.new_reader_pool();
                let mut out = Vec::with_capacity(chunk.len());
                for (off, path) in chunk.iter().enumerate() {
                    let res = fast
                        .read_with_pool(&normalize_path(path), &mut pool)
                        .with_context(|| format!("Reading ShPk {path}"))
                        .and_then(|bytes| ShpkPackage::parse_shared(path, Arc::from(bytes)));
                    out.push((base_idx + off, path.clone(), res));
                }
                out
            }));
        }
        let mut all = Vec::with_capacity(unique_shpks.len());
        for h in handles {
            all.extend(h.join().expect("ShPk prefetch worker panicked"));
        }
        all
    });
    loaded.sort_by_key(|(idx, _, _)| *idx);
    let mut out = Vec::with_capacity(loaded.len());
    for (_, path, res) in loaded {
        out.push((path, res?));
    }
    Ok(out)
}

fn create_vs_batch(
    device: &ID3D11Device,
    shaders: &ShaderCache,
    jobs: Vec<(String, u32)>,
) -> Result<Vec<(String, u32, ID3D11VertexShader)>> {
    let mut out = Vec::with_capacity(jobs.len());
    for (shpk_path, vs_idx) in jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .vertex_shaders
            .bytecode(vs_idx as usize)
            .ok_or_else(|| anyhow!("VS index {vs_idx} out of bounds in {shpk_path}"))?;
        let mut vs = None;
        // SAFETY: ID3D11Device::CreateVertexShader is free-threaded; bytecode slice stays live during creation.
        unsafe {
            device.CreateVertexShader(bc, None, Some(&mut vs))?;
        }
        out.push((
            shpk_path,
            vs_idx,
            vs.ok_or_else(|| anyhow!("CreateVertexShader returned null"))?,
        ));
    }
    Ok(out)
}

fn create_ps_batch(
    device: &ID3D11Device,
    shaders: &ShaderCache,
    jobs: Vec<(String, u32)>,
) -> Result<Vec<(String, u32, ID3D11PixelShader)>> {
    let mut out = Vec::with_capacity(jobs.len());
    for (shpk_path, ps_idx) in jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .pixel_shaders
            .bytecode(ps_idx as usize)
            .ok_or_else(|| anyhow!("PS index {ps_idx} out of bounds in {shpk_path}"))?;
        let mut ps = None;
        // SAFETY: ID3D11Device::CreatePixelShader is free-threaded; bytecode slice stays live during creation.
        unsafe {
            device.CreatePixelShader(bc, None, Some(&mut ps))?;
        }
        out.push((
            shpk_path,
            ps_idx,
            ps.ok_or_else(|| anyhow!("CreatePixelShader returned null"))?,
        ));
    }
    Ok(out)
}

fn create_gpu_model_from_raw(
    device: &ID3D11Device,
    lod0_vb: &[u8],
    lod0_ib: &[u8],
    meshes: Vec<RawMesh>,
) -> Result<GpuModel> {
    let vb_bytes = if lod0_vb.is_empty() {
        &[0u8; 16][..]
    } else {
        lod0_vb
    };
    let ib_bytes = if lod0_ib.is_empty() {
        &[0u8; 16][..]
    } else {
        lod0_ib
    };
    let vb = create_immutable_buffer(device, vb_bytes, D3D11_BIND_VERTEX_BUFFER.0 as u32, 0, 0)?;
    let ib = create_immutable_buffer(device, ib_bytes, D3D11_BIND_INDEX_BUFFER.0 as u32, 0, 0)?;
    Ok(GpuModel { vb, ib, meshes })
}

fn create_gpu_model_from_bytes(
    device: &ID3D11Device,
    mdl_path: &str,
    bytes: &[u8],
) -> Result<GpuModel> {
    let raw = RawMdl::parse(bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
    create_gpu_model_from_raw(device, &raw.lod0_vb, &raw.lod0_ib, raw.meshes)
}

fn extract_water_refraction_color(cb_bytes: &[u8]) -> [f32; 3] {
    // Verified `water.shpk PS[2]`: refraction/tint RGB resides at byte offset 128..140 (`cb0[8].xyz`).
    if let Some(slice) = cb_bytes.get(128..140) {
        let r = f32::from_le_bytes(slice[0..4].try_into().unwrap_or([0; 4]));
        let g = f32::from_le_bytes(slice[4..8].try_into().unwrap_or([0; 4]));
        let b = f32::from_le_bytes(slice[8..12].try_into().unwrap_or([0; 4]));
        if r.is_finite() && g.is_finite() && b.is_finite() && r.max(g).max(b) > 0.02 {
            return [r.clamp(0.05, 1.5), g.clamp(0.05, 1.5), b.clamp(0.05, 1.5)];
        }
    }
    [0.55, 0.78, 0.88]
}

fn extract_decal_material_params(cb_bytes: &[u8]) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let read_f32_at = |off: usize| -> Option<f32> {
        let s = cb_bytes.get(off..off + 4)?;
        let v = f32::from_le_bytes(s.try_into().ok()?);
        v.is_finite().then_some(v)
    };
    let u_offset = read_f32_at(0).unwrap_or(0.0).clamp(-4.0, 4.0);
    let alpha_clip = read_f32_at(4)
        .filter(|&v| v > 0.01 && v < 0.99)
        .unwrap_or(0.5);
    (
        [u_offset, 1.0, 1.0, alpha_clip],
        [1.0, 1.0, 1.0, 128.0],
        [0.0; 4],
    )
}

impl GpuCache {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        // Flat tangent-space/world-neutral normal: BGRA [255, 128, 128, 255] = RGBA (0.5, 0.5, 1.0, 1.0)
        let flat_normal_srv = create_1x1_bgra_srv(device, [255, 128, 128, 255])?;
        let mid_spec_srv = create_1x1_bgra_srv(device, [128, 128, 128, 255])?;
        let max_anisotropy = 16;
        let default_wrap_sampler = create_aniso_sampler(device, 0, 0, max_anisotropy)?;

        let mut samplers = HashMap::new();
        samplers.insert((0, 0), default_wrap_sampler.clone());

        Ok(Self {
            models: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            samplers,
            max_anisotropy,
            white_srv,
            flat_normal_srv,
            mid_spec_srv,
            default_wrap_sampler,
            total_tex_bytes: 0,
            skipped_materials: Vec::new(),
            texture_fallbacks: TextureFallbacks::default(),
            prefetched_mtrls: HashMap::new(),
            use_gen: 0,
            model_last_used: HashMap::new(),
            material_last_used: HashMap::new(),
            texture_meta: HashMap::new(),
        })
    }

    fn bump_gen(&mut self) -> u64 {
        self.use_gen = self.use_gen.wrapping_add(1);
        self.use_gen
    }

    pub fn gc_unreferenced(
        &mut self,
        active_mdls: &HashSet<&str>,
        active_mtrls: &HashSet<(&str, bool, bool)>,
        active_texs: &HashSet<&str>,
        max_tex_bytes: usize,
    ) -> usize {
        if self.total_tex_bytes <= max_tex_bytes {
            return 0;
        }
        self.materials
            .retain(|(p, d, m), _| active_mtrls.contains(&(p.as_str(), *d, *m)));
        self.material_last_used
            .retain(|k, _| self.materials.contains_key(k));
        self.models.retain(|p, _| active_mdls.contains(p.as_str()));
        self.model_last_used
            .retain(|k, _| self.models.contains_key(k));

        let mut candidates: Vec<(u64, String, usize)> = self
            .textures
            .keys()
            .filter(|k| !active_texs.contains(k.as_str()))
            .map(|k| {
                let (bytes, last_gen) = self.texture_meta.get(k).copied().unwrap_or((0, 0));
                (last_gen, k.clone(), bytes)
            })
            .collect();
        candidates.sort_by_key(|(last_gen, _, _)| *last_gen);

        let mut evicted = 0usize;
        for (_, key, bytes) in candidates {
            if self.total_tex_bytes <= max_tex_bytes {
                break;
            }
            if self.textures.remove(&key).is_some() {
                self.texture_meta.remove(&key);
                self.total_tex_bytes = self.total_tex_bytes.saturating_sub(bytes);
                evicted += 1;
            }
        }
        evicted
    }

    pub fn clear_prefetch_cache(&mut self) {
        self.prefetched_mtrls.clear();
        self.prefetched_mtrls.shrink_to_fit();
    }

    fn prefetch_scene_models(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
    ) -> Result<()> {
        let manifest = assets.take_scene_mdl_manifest();
        if manifest.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();
        let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = manifest
            .into_iter()
            .filter(|p| !self.models.contains_key(p))
            .enumerate()
            .map(|(orig_idx, path)| {
                let loc = fast.locate(&normalize_path(&path));
                (orig_idx, path, loc)
            })
            .collect();
        if jobs.is_empty() {
            return Ok(());
        }
        jobs.sort_by(|a, b| {
            let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
        });

        let workers = prefetch_worker_count(jobs.len());
        let chunk_size = jobs.len().div_ceil(workers);
        let mut results: Vec<(usize, String, Result<GpuModel>)> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for chunk in jobs.chunks(chunk_size) {
                let fast_ref = &fast;
                handles.push(s.spawn(move || {
                    let mut pool = fast_ref.new_reader_pool();
                    let mut out = Vec::with_capacity(chunk.len());
                    for (orig_idx, path, loc) in chunk {
                        let res = match loc {
                            Some(loc) => fast_ref
                                .read_location(loc, &mut pool)
                                .with_context(|| format!("Reading MDL {path}"))
                                .and_then(|bytes| {
                                    create_gpu_model_from_bytes(device, path, &bytes)
                                }),
                            None => Err(anyhow!("Reading MDL {path}: not found in SqPack")),
                        };
                        out.push((*orig_idx, path.clone(), res));
                    }
                    out
                }));
            }
            let mut all = Vec::with_capacity(jobs.len());
            for h in handles {
                all.extend(h.join().expect("MDL prefetch worker panicked"));
            }
            all
        });
        results.sort_by_key(|(idx, _, _)| *idx);
        let generation = self.bump_gen();
        for (_, path, res) in results {
            self.model_last_used.insert(path.clone(), generation);
            self.models.insert(path, res?);
        }
        Ok(())
    }

    pub fn prefetch_textures(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        paths: &[String],
    ) -> Result<()> {
        let mut unique: Vec<String> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for p in paths {
            if !p.is_empty() && !self.textures.contains_key(p) && seen.insert(p.as_str()) {
                unique.push(p.clone());
            }
        }
        if unique.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();
        let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique
            .into_iter()
            .enumerate()
            .map(|(orig_idx, path)| {
                let loc = fast.locate(&normalize_path(&path));
                (orig_idx, path, loc)
            })
            .collect();
        jobs.sort_by(|a, b| {
            let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
        });

        let workers = prefetch_worker_count(jobs.len());
        let chunk_size = jobs.len().div_ceil(workers);
        let mut results: Vec<(usize, String, Result<Option<Decoded2dTex>>)> =
            std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(workers);
                for chunk in jobs.chunks(chunk_size) {
                    let fast_ref = &fast;
                    handles.push(s.spawn(move || {
                        let mut pool = fast_ref.new_reader_pool();
                        let mut out = Vec::with_capacity(chunk.len());
                        for (orig_idx, path, loc) in chunk {
                            let res = match loc {
                                Some(loc) => match fast_ref.read_location(loc, &mut pool) {
                                    Ok(bytes) => {
                                        create_2d_tex_from_bytes(device, path, &bytes).map(Some)
                                    }
                                    Err(_) => Ok(None),
                                },
                                None => Ok(None),
                            };
                            out.push((*orig_idx, path.clone(), res));
                        }
                        out
                    }));
                }
                let mut all = Vec::with_capacity(jobs.len());
                for h in handles {
                    all.extend(h.join().expect("TEX prefetch worker panicked"));
                }
                all
            });
        results.sort_by_key(|(idx, _, _)| *idx);
        let generation = self.bump_gen();
        for (_, tex_path, res) in results {
            match res? {
                Some(Decoded2dTex::Created { srv, gpu_bytes }) => {
                    self.total_tex_bytes += gpu_bytes;
                    self.texture_meta
                        .insert(tex_path.clone(), (gpu_bytes, generation));
                    self.textures.insert(tex_path, srv);
                }
                Some(Decoded2dTex::UnsupportedFormat(raw_fmt)) => {
                    self.texture_fallbacks.unsupported(raw_fmt);
                    self.texture_meta.insert(tex_path.clone(), (0, generation));
                    self.textures.insert(tex_path, self.white_srv.clone());
                }
                Some(Decoded2dTex::EmptyMip0) => {
                    self.texture_fallbacks.truncated();
                    self.texture_meta.insert(tex_path.clone(), (0, generation));
                    self.textures.insert(tex_path, self.white_srv.clone());
                }
                None => {
                    self.texture_fallbacks.missing();
                    self.texture_meta.insert(tex_path.clone(), (0, generation));
                    self.textures.insert(tex_path, self.white_srv.clone());
                }
            }
        }
        Ok(())
    }

    fn prefetch_scene_materials(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
    ) -> Result<()> {
        let manifest = assets.take_scene_mtrl_manifest();
        if manifest.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();

        let unique_mtrls: Vec<String> = manifest
            .iter()
            .map(|e| e.path.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| !self.prefetched_mtrls.contains_key(p))
            .collect();
        for (path, mtrl) in prefetch_mtrl_files(&fast, unique_mtrls)? {
            self.prefetched_mtrls.insert(path, mtrl);
        }

        let unique_shpks: Vec<String> = self
            .prefetched_mtrls
            .values()
            .map(|m| shpk_full_path(&m.shpk_name))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| !shaders.has_shpk(p))
            .collect();
        for (path, pkg) in prefetch_shpk_files(&fast, unique_shpks)? {
            shaders.insert_shpk(path, pkg);
        }

        let mut targets = MaterialPrefetchTargets::default();
        for entry in &manifest {
            let Some(mtrl) = self.prefetched_mtrls.get(&entry.path) else {
                continue;
            };
            let shpk_path = shpk_full_path(&mtrl.shpk_name);
            let Some(pkg) = shaders.get_shpk(&shpk_path) else {
                continue;
            };
            let enable_dither = if !mtrl.has_additional_data && !entry.movable {
                entry.any_clip
            } else {
                entry.bounded_dither
            };
            let Some(selected) =
                select_material_passes(pkg, mtrl, &shpk_path, enable_dither, entry.movable)
            else {
                continue;
            };
            if !collect_pass_resources(
                pkg,
                mtrl,
                &shpk_path,
                selected.primary,
                shaders,
                &self.textures,
                &mut targets,
            ) {
                continue;
            }
            for extra in [selected.g_semi, selected.l_semi, selected.rlr]
                .into_iter()
                .flatten()
            {
                let _ = collect_pass_resources(
                    pkg,
                    mtrl,
                    &shpk_path,
                    extra,
                    shaders,
                    &self.textures,
                    &mut targets,
                );
            }
        }

        let vs_jobs: Vec<(String, u32)> = targets.vs.into_iter().collect();
        let ps_jobs: Vec<(String, u32)> = targets.ps.into_iter().collect();
        let tex_paths: Vec<String> = targets.texs.into_iter().collect();

        let (created_vs, created_ps) = std::thread::scope(|s| -> Result<_> {
            let shaders_ref = &*shaders;
            let vs_handle = s.spawn(move || create_vs_batch(device, shaders_ref, vs_jobs));
            let ps_handle = s.spawn(move || create_ps_batch(device, shaders_ref, ps_jobs));
            self.prefetch_textures(device, assets, &tex_paths)?;
            let vs_res = vs_handle
                .join()
                .map_err(|_| anyhow!("VS creation worker panicked"))??;
            let ps_res = ps_handle
                .join()
                .map_err(|_| anyhow!("PS creation worker panicked"))??;
            Ok((vs_res, ps_res))
        })?;

        for (shpk_path, vs_idx, vs) in created_vs {
            shaders.insert_vs(shpk_path, vs_idx, vs);
        }
        for (shpk_path, ps_idx, ps) in created_ps {
            shaders.insert_ps(shpk_path, ps_idx, ps);
        }
        Ok(())
    }

    pub fn insert_procedural_model(
        &mut self,
        device: &ID3D11Device,
        mdl_path: &str,
        raw: &RawMdl,
    ) -> Result<()> {
        let generation = self.bump_gen();
        let model =
            create_gpu_model_from_raw(device, &raw.lod0_vb, &raw.lod0_ib, raw.meshes.clone())?;
        self.models.insert(mdl_path.to_string(), model);
        self.model_last_used
            .insert(mdl_path.to_string(), generation);
        Ok(())
    }

    pub fn get_or_load_model(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        mdl_path: &str,
    ) -> Result<&GpuModel> {
        self.prefetch_scene_models(device, assets)?;
        let generation = self.bump_gen();
        if !self.models.contains_key(mdl_path) {
            let bytes = assets
                .read_uncached(mdl_path)
                .with_context(|| format!("Reading MDL {mdl_path}"))?;
            let model = create_gpu_model_from_bytes(device, mdl_path, &bytes)?;
            self.models.insert(mdl_path.to_string(), model);
        }
        self.model_last_used
            .insert(mdl_path.to_string(), generation);
        Ok(self.models.get(mdl_path).unwrap())
    }

    pub fn get_or_load_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
    ) -> Result<Option<&GpuMaterial>> {
        self.get_or_load_material_variant(device, assets, shaders, mtrl_path, false, false)
    }

    pub fn ensure_scene_materials_prefetched(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
    ) -> Result<()> {
        self.prefetch_scene_materials(device, assets, shaders)
    }

    pub fn material_has_additional_data(&self, assets: &mut GameAssets, mtrl_path: &str) -> bool {
        if let Some(mtrl) = self.prefetched_mtrls.get(mtrl_path) {
            return mtrl.has_additional_data;
        }
        assets
            .try_read_bytes(mtrl_path)
            .and_then(|b| b.get(15).copied())
            .is_some_and(|sz| sz >= 4)
    }

    pub fn get_or_load_material_variant(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
        enable_dither: bool,
        movable: bool,
    ) -> Result<Option<&GpuMaterial>> {
        self.prefetch_scene_materials(device, assets, shaders)?;
        let generation = self.bump_gen();
        let key = (mtrl_path.to_string(), enable_dither, movable);
        if !self.materials.contains_key(&key) {
            let loaded =
                self.build_material(device, assets, shaders, mtrl_path, enable_dither, movable)?;
            if loaded.is_none() {
                self.skipped_materials.push(mtrl_path.to_string());
            }
            self.materials.insert(key.clone(), loaded);
        }
        self.material_last_used.insert(key.clone(), generation);
        Ok(self.materials.get(&key).and_then(|o| o.as_ref()))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: separate shader selection from material resource binding"
    )]
    fn build_pass_binding(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl: &MtrlFile,
        shpk_path: &str,
        pass: NodePass,
        extract_cutout: bool,
    ) -> Result<Option<BuiltPassBinding>> {
        let (vs_cbs, vs_textures_decl, ps_cbs, ps_samplers_decl, ps_textures_decl) = {
            let pkg = shaders
                .get_shpk(shpk_path)
                .ok_or_else(|| anyhow!("Missing loaded shpk {shpk_path}"))?;
            let Some(vs_stage) = pkg.vertex_shaders.get(pass.vs_index as usize) else {
                return Ok(None);
            };
            let Some(ps_stage) = pkg.pixel_shaders.get(pass.ps_index as usize) else {
                return Ok(None);
            };
            (
                vs_stage.cbs.clone(),
                vs_stage.textures.clone(),
                ps_stage.cbs.clone(),
                ps_stage.samplers.clone(),
                ps_stage.textures.clone(),
            )
        };
        let vs_sys_srvs: Vec<(u32, VsSrvRole)> = vs_textures_decl
            .iter()
            .filter_map(|t| VsSrvRole::from_name(&t.name).map(|role| (u32::from(t.slot), role)))
            .collect();

        let vs = shaders.get_or_create_vs(device, shpk_path, pass.vs_index)?;
        let ps = shaders.get_or_create_ps(device, shpk_path, pass.ps_index)?;

        let mut ps_srvs: [Option<ID3D11ShaderResourceView>; 16] = Default::default();
        let mut ps_samplers: [Option<ID3D11SamplerState>; 16] = Default::default();
        let mut ps_sampler_uv_modes: [Option<(u8, u8)>; 16] = [None; 16];
        let mut max_srv_slot = 0u32;
        let mut max_sampler_slot = 0u32;
        let mut sys_sampler_slots = Vec::new();

        for decl in &ps_samplers_decl {
            let slot = usize::from(decl.slot);
            if slot >= 16 {
                continue;
            }
            if let Some(role) = SysTexRole::from_name(&decl.name) {
                sys_sampler_slots.push((decl.slot as u32, role));
            } else if decl.name == "g_SamplerEnvMap"
                && mtrl.samplers.iter().all(|s| s.id != decl.id)
            {
                sys_sampler_slots.push((decl.slot as u32, SysTexRole::ReflectionCube));
            }
            max_sampler_slot = max_sampler_slot.max(slot as u32 + 1);
            if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
                let u_mode = (ms.flags & 0x3) as u8;
                let v_mode = ((ms.flags >> 2) & 0x3) as u8;
                let samp = self.get_or_create_sampler(device, u_mode, v_mode)?;
                ps_samplers[slot] = Some(samp);
                ps_sampler_uv_modes[slot] = Some((u_mode, v_mode));
                if ps_srvs[slot].is_none()
                    && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
                    && !tex_path.is_empty()
                {
                    let srv = self.get_or_load_texture(device, assets, tex_path)?;
                    ps_srvs[slot] = Some(srv);
                    max_srv_slot = max_srv_slot.max(slot as u32 + 1);
                }
            } else {
                ps_samplers[slot] = Some(self.default_wrap_sampler.clone());
                ps_sampler_uv_modes[slot] = Some((0, 0));
            }
        }

        let mut sys_tex_slots = Vec::new();
        for decl in &ps_textures_decl {
            let slot = usize::from(decl.slot);
            if slot >= 16 {
                continue;
            }
            if let Some(role) = SysTexRole::from_name(&decl.name) {
                sys_tex_slots.push((decl.slot as u32, role));
            } else if decl.name == "g_SamplerEnvMap"
                && mtrl.samplers.iter().all(|s| s.id != decl.id)
            {
                sys_tex_slots.push((decl.slot as u32, SysTexRole::ReflectionCube));
            }
            max_srv_slot = max_srv_slot.max(slot as u32 + 1);
            if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
                if let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
                    && !tex_path.is_empty()
                {
                    let srv = self.get_or_load_texture(device, assets, tex_path)?;
                    ps_srvs[slot] = Some(srv);
                }
                if ps_samplers[slot].is_none() {
                    let u_mode = (ms.flags & 0x3) as u8;
                    let v_mode = ((ms.flags >> 2) & 0x3) as u8;
                    ps_samplers[slot] = Some(self.get_or_create_sampler(device, u_mode, v_mode)?);
                    ps_sampler_uv_modes[slot] = Some((u_mode, v_mode));
                    max_sampler_slot = max_sampler_slot.max(slot as u32 + 1);
                }
            }
            if ps_srvs[slot].is_none() {
                ps_srvs[slot] = Some(self.fallback_for_decl(decl));
            }
        }

        for slot in 0..(max_srv_slot as usize) {
            if ps_srvs[slot].is_some() && ps_samplers[slot].is_none() {
                ps_samplers[slot] = Some(self.default_wrap_sampler.clone());
                ps_sampler_uv_modes[slot] = Some((0, 0));
                max_sampler_slot = max_sampler_slot.max(slot as u32 + 1);
            }
        }

        let (cutout_srv, cutout_sampler, cutout_sampler_uv_mode) = if extract_cutout {
            extract_cutout_binding(
                &ps_textures_decl,
                &ps_samplers_decl,
                &ps_srvs,
                &ps_samplers,
                &ps_sampler_uv_modes,
            )
        } else {
            (None, None, None)
        };

        let binding = MaterialPassBinding {
            vs_index: pass.vs_index,
            ps_index: pass.ps_index,
            vs,
            ps,
            vs_sys_srvs,
            sys_tex_slots,
            sys_sampler_slots,
            ps_srvs,
            ps_samplers,
            ps_sampler_uv_modes,
            max_srv_slot,
            max_sampler_slot,
            vs_cbs: vs_cbs
                .iter()
                .map(|c| (u32::from(c.slot), CbRole::from_name(&c.name)))
                .collect(),
            ps_cbs: ps_cbs
                .iter()
                .map(|c| (u32::from(c.slot), CbRole::from_name(&c.name)))
                .collect(),
        };
        Ok(Some((
            binding,
            cutout_srv,
            cutout_sampler,
            cutout_sampler_uv_mode,
        )))
    }

    fn build_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
        enable_dither: bool,
        movable: bool,
    ) -> Result<Option<GpuMaterial>> {
        let mtrl = if let Some(cached) = self.prefetched_mtrls.get(mtrl_path) {
            cached.clone()
        } else {
            let bytes = assets
                .read_bytes(mtrl_path)
                .with_context(|| format!("Reading MTRL {mtrl_path}"))?;
            MtrlFile::parse(&bytes).with_context(|| format!("Parsing MTRL {mtrl_path}"))?
        };

        let shpk_path = shpk_full_path(&mtrl.shpk_name);
        shaders.load_shpk(assets, &shpk_path)?;

        let is_water = shpk_path.ends_with("water.shpk");
        let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
        let is_decal = shpk_path.ends_with("bgdecal.shpk");
        let (selected, material_cb_bytes) = {
            let pkg = shaders
                .get_shpk(&shpk_path)
                .ok_or_else(|| anyhow!("Missing loaded shpk {shpk_path}"))?;
            let Some(selected) =
                select_material_passes(pkg, &mtrl, &shpk_path, enable_dither, movable)
            else {
                return Ok(None);
            };
            let cb_bytes = pkg.build_material_cb(&mtrl.constants, &mtrl.shader_values);
            (selected, cb_bytes)
        };
        let SelectedMaterialPasses {
            primary: pass,
            g_semi: g_semi_pass,
            l_semi: l_semi_pass,
            rlr: rlr_pass,
        } = selected;

        let Some((main_bind, cutout_srv, cutout_sampler, cutout_sampler_uv_mode)) =
            self.build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, pass, true)?
        else {
            return Ok(None);
        };
        let water_g_semi = match g_semi_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _, _)| b),
            None => None,
        };
        let water_light_semi = match l_semi_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _, _)| b),
            None => None,
        };
        let water_rlr = match rlr_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _, _)| b),
            None => None,
        };

        let mut padded_cb = material_cb_bytes;
        let target_len = padded_cb.len().max(16).div_ceil(16) * 16;
        padded_cb.resize(target_len, 0);
        let material_cb = create_immutable_buffer(
            device,
            &padded_cb,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;

        let two_sided = (mtrl.material_flags & 0x01) == 0;
        let is_transparent = pass.pass_id != PASS_G_OPAQUE;
        let caustics_refract_rgb = if is_water {
            extract_water_refraction_color(&padded_cb)
        } else {
            [0.55, 0.78, 0.88]
        };
        let (decal_param, decal_mat0, decal_mat1) = if is_decal {
            extract_decal_material_params(&padded_cb)
        } else {
            ([0.0, 1.0, 1.0, 0.5], [1.0, 1.0, 1.0, 128.0], [0.0; 4])
        };

        Ok(Some(GpuMaterial {
            shpk_path,
            vs_index: main_bind.vs_index,
            ps_index: main_bind.ps_index,
            vs: main_bind.vs,
            ps: main_bind.ps,
            material_cb,
            two_sided,
            shadow_material_selector: (mtrl.data_flags >> 2) & 3,
            is_transparent,
            is_water,
            is_lightshaft,
            is_decal,
            caustics_refract_rgb,
            decal_param,
            decal_mat0,
            decal_mat1,
            vs_sys_srvs: main_bind.vs_sys_srvs,
            sys_tex_slots: main_bind.sys_tex_slots,
            sys_sampler_slots: main_bind.sys_sampler_slots,
            ps_srvs: main_bind.ps_srvs,
            ps_samplers: main_bind.ps_samplers,
            ps_sampler_uv_modes: main_bind.ps_sampler_uv_modes,
            max_srv_slot: main_bind.max_srv_slot,
            max_sampler_slot: main_bind.max_sampler_slot,
            cutout_srv,
            cutout_sampler,
            cutout_sampler_uv_mode,
            vs_cbs: main_bind.vs_cbs,
            ps_cbs: main_bind.ps_cbs,
            water_g_semi,
            water_light_semi,
            water_rlr,
            texture_paths: mtrl
                .texture_paths
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect(),
        }))
    }

    fn fallback_for_decl(&self, decl: &StageResource) -> ID3D11ShaderResourceView {
        if decl.name.contains("Normal") || decl.name.contains("normal") {
            self.flat_normal_srv.clone()
        } else if decl.name.contains("Specular") || decl.name.contains("Mask") {
            self.mid_spec_srv.clone()
        } else {
            self.white_srv.clone()
        }
    }

    pub fn set_anisotropy(&mut self, device: &ID3D11Device, max_anisotropy: u32) -> Result<()> {
        let clamped = max_anisotropy.clamp(1, 16);
        if self.max_anisotropy == clamped {
            return Ok(());
        }
        self.max_anisotropy = clamped;
        self.samplers.clear();
        self.default_wrap_sampler = create_aniso_sampler(device, 0, 0, clamped)?;
        self.samplers
            .insert((0, 0), self.default_wrap_sampler.clone());
        Ok(())
    }

    pub fn get_or_create_sampler(
        &mut self,
        device: &ID3D11Device,
        u_mode: u8,
        v_mode: u8,
    ) -> Result<ID3D11SamplerState> {
        let key = (u_mode & 0x3, v_mode & 0x3);
        if let Some(s) = self.samplers.get(&key) {
            return Ok(s.clone());
        }
        let s = create_aniso_sampler(device, key.0, key.1, self.max_anisotropy)?;
        self.samplers.insert(key, s.clone());
        Ok(s)
    }

    pub fn get_or_load_texture(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        tex_path: &str,
    ) -> Result<ID3D11ShaderResourceView> {
        if tex_path.is_empty() {
            return Ok(self.white_srv.clone());
        }
        let generation = self.bump_gen();
        if let Some(srv) = self.textures.get(tex_path).cloned() {
            if let Some((_, last_gen)) = self.texture_meta.get_mut(tex_path) {
                *last_gen = generation;
            }
            return Ok(srv);
        }

        let Some(bytes) = assets.try_read_uncached(tex_path) else {
            self.texture_fallbacks.missing();
            self.texture_meta
                .insert(tex_path.to_string(), (0, generation));
            self.textures
                .insert(tex_path.to_string(), self.white_srv.clone());
            return Ok(self.white_srv.clone());
        };
        match create_2d_tex_from_bytes(device, tex_path, &bytes)? {
            Decoded2dTex::Created { srv, gpu_bytes } => {
                self.total_tex_bytes += gpu_bytes;
                self.texture_meta
                    .insert(tex_path.to_string(), (gpu_bytes, generation));
                self.textures.insert(tex_path.to_string(), srv.clone());
                Ok(srv)
            }
            Decoded2dTex::UnsupportedFormat(raw_fmt) => {
                self.texture_fallbacks.unsupported(raw_fmt);
                self.texture_meta
                    .insert(tex_path.to_string(), (0, generation));
                self.textures
                    .insert(tex_path.to_string(), self.white_srv.clone());
                Ok(self.white_srv.clone())
            }
            Decoded2dTex::EmptyMip0 => {
                self.texture_fallbacks.truncated();
                self.texture_meta
                    .insert(tex_path.to_string(), (0, generation));
                self.textures
                    .insert(tex_path.to_string(), self.white_srv.clone());
                Ok(self.white_srv.clone())
            }
        }
    }
}
