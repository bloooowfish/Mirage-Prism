mod env_slices;
mod textures;
pub(crate) use env_slices::EnvSlicePlan;

use std::collections::HashMap;
use std::ffi::c_void;

use anyhow::{Context, Result, anyhow};
use physis::Platform;
use physis::ReadableFile;
use physis::tex::{Texture, TextureFormat};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER,
    D3D11_SUBRESOURCE_DATA, ID3D11Buffer, ID3D11Device, ID3D11PixelShader, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_BC1_UNORM,
    DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC4_UNORM, DXGI_FORMAT_BC5_UNORM,
    DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use crate::assets::GameAssets;
use crate::assets::mdl::{RawMdl, RawMesh};
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{
    NodePass, PASS_G_OPAQUE, PASS_G_SEMITRANSPARENCY, PASS_LIGHTING_SEMITRANSPARENCY, PASS_WATER,
    StageResource, WATER_KEY_GET_RLR, WATER_VAL_RLR_ON, build_bg_scene_overrides,
};
use crate::renderer::shaders::ShaderCache;

#[cfg(test)]
pub use textures::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
pub use textures::{
    SystemTextures, create_1x1_bgra_srv, create_2d_srv, create_aniso_sampler,
    create_immutable_buffer, load_cubemap_array_srv, load_multi_cubemap_array_srv,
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
    pub max_srv_slot: u32,
    pub max_sampler_slot: u32,
    pub cutout_srv: Option<ID3D11ShaderResourceView>,
    pub cutout_sampler: Option<ID3D11SamplerState>,
    pub vs_cbs: Vec<(u32, CbRole)>,
    pub ps_cbs: Vec<(u32, CbRole)>,
    pub water_g_semi: Option<MaterialPassBinding>,
    pub water_light_semi: Option<MaterialPassBinding>,
    pub water_rlr: Option<MaterialPassBinding>,
}

pub struct GpuCache {
    pub models: HashMap<String, GpuModel>,
    pub materials: HashMap<(String, bool, bool), Option<GpuMaterial>>,
    pub textures: HashMap<String, ID3D11ShaderResourceView>,
    pub samplers: HashMap<(u8, u8), ID3D11SamplerState>,
    pub white_srv: ID3D11ShaderResourceView,
    pub flat_normal_srv: ID3D11ShaderResourceView,
    pub mid_spec_srv: ID3D11ShaderResourceView,
    pub default_wrap_sampler: ID3D11SamplerState,
    pub total_tex_bytes: usize,
    pub skipped_materials: Vec<String>,
}

type BuiltPassBinding = (
    MaterialPassBinding,
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11SamplerState>,
);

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
        let default_wrap_sampler = create_aniso_sampler(device, 0, 0)?;

        let mut samplers = HashMap::new();
        samplers.insert((0, 0), default_wrap_sampler.clone());

        Ok(Self {
            models: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            samplers,
            white_srv,
            flat_normal_srv,
            mid_spec_srv,
            default_wrap_sampler,
            total_tex_bytes: 0,
            skipped_materials: Vec::new(),
        })
    }

    pub fn get_or_load_model(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        mdl_path: &str,
    ) -> Result<&GpuModel> {
        if !self.models.contains_key(mdl_path) {
            let bytes = assets
                .read_bytes(mdl_path)
                .with_context(|| format!("Reading MDL {mdl_path}"))?;
            let raw = RawMdl::parse(&bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
            let vb_bytes = if raw.lod0_vb.is_empty() {
                &[0u8; 16][..]
            } else {
                &raw.lod0_vb
            };
            let ib_bytes = if raw.lod0_ib.is_empty() {
                &[0u8; 16][..]
            } else {
                &raw.lod0_ib
            };
            let vb =
                create_immutable_buffer(device, vb_bytes, D3D11_BIND_VERTEX_BUFFER.0 as u32, 0, 0)?;
            let ib =
                create_immutable_buffer(device, ib_bytes, D3D11_BIND_INDEX_BUFFER.0 as u32, 0, 0)?;
            self.models.insert(
                mdl_path.to_string(),
                GpuModel {
                    vb,
                    ib,
                    meshes: raw.meshes,
                },
            );
        }
        Ok(self.models.get(mdl_path).unwrap())
    }

    #[expect(
        dead_code,
        reason = "remediation: retain the default material-variant wrapper until GPU cache API cleanup"
    )]
    pub fn get_or_load_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
    ) -> Result<Option<&GpuMaterial>> {
        self.get_or_load_material_variant(device, assets, shaders, mtrl_path, false, false)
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
        let key = (mtrl_path.to_string(), enable_dither, movable);
        if !self.materials.contains_key(&key) {
            let loaded =
                self.build_material(device, assets, shaders, mtrl_path, enable_dither, movable)?;
            if loaded.is_none() {
                self.skipped_materials.push(mtrl_path.to_string());
            }
            self.materials.insert(key.clone(), loaded);
        }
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
                max_sampler_slot = max_sampler_slot.max(slot as u32 + 1);
            }
        }

        let (cutout_srv, cutout_sampler) = if extract_cutout {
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
            let c_srv = color0_tex_decl.and_then(|d| {
                let slot = usize::from(d.slot);
                ps_srvs.get(slot).and_then(|s| s.clone())
            });
            let c_samp = color0_sam_decl
                .and_then(|d| ps_samplers.get(usize::from(d.slot)).and_then(|s| s.clone()))
                .or_else(|| {
                    color0_tex_decl
                        .and_then(|d| ps_samplers.get(usize::from(d.slot)).and_then(|s| s.clone()))
                });
            (c_srv, c_samp)
        } else {
            (None, None)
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
        Ok(Some((binding, cutout_srv, cutout_sampler)))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split material creation and per-pass binding preparation"
    )]
    fn build_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
        enable_dither: bool,
        movable: bool,
    ) -> Result<Option<GpuMaterial>> {
        let bytes = assets
            .read_bytes(mtrl_path)
            .with_context(|| format!("Reading MTRL {mtrl_path}"))?;
        let mtrl = MtrlFile::parse(&bytes).with_context(|| format!("Parsing MTRL {mtrl_path}"))?;

        let shpk_path = if mtrl.shpk_name.starts_with("shader/") {
            mtrl.shpk_name.clone()
        } else {
            format!("shader/sm5/shpk/{}", mtrl.shpk_name)
        };
        shaders.load_shpk(assets, &shpk_path)?;

        let is_water = shpk_path.ends_with("water.shpk");
        let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
        let is_decal = shpk_path.ends_with("bgdecal.shpk");
        let (pass, material_cb_bytes, g_semi_pass, l_semi_pass, rlr_pass) = {
            let pkg = shaders
                .get_shpk(&shpk_path)
                .ok_or_else(|| anyhow!("Missing loaded shpk {shpk_path}"))?;
            let subview_main = [
                crate::assets::xiv_crc("Default"),
                crate::assets::xiv_crc("SUB_VIEW_MAIN"),
            ];
            let primary = if is_water {
                pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_WATER)
                    .or_else(|| pkg.select_main_pass(&mtrl.shader_keys))
            } else if !is_lightshaft
                && !is_decal
                && (mtrl.has_additional_data || enable_dither || movable)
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
            };
            let Some(pass) = primary else {
                return Ok(None);
            };
            let cb_bytes = pkg.build_material_cb(&mtrl.constants, &mtrl.shader_values);
            if is_water {
                let g_semi = pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_G_SEMITRANSPARENCY);
                let l_semi =
                    pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_LIGHTING_SEMITRANSPARENCY);
                let rlr = pkg.select_pass_by_id(
                    &[(WATER_KEY_GET_RLR, WATER_VAL_RLR_ON)],
                    &mtrl.shader_keys,
                    PASS_WATER,
                );
                (pass, cb_bytes, g_semi, l_semi, rlr)
            } else {
                (pass, cb_bytes, None, None, None)
            }
        };

        let Some((main_bind, cutout_srv, cutout_sampler)) =
            self.build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, pass, true)?
        else {
            return Ok(None);
        };
        let water_g_semi = match g_semi_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _)| b),
            None => None,
        };
        let water_light_semi = match l_semi_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _)| b),
            None => None,
        };
        let water_rlr = match rlr_pass {
            Some(p) => self
                .build_pass_binding(device, assets, shaders, &mtrl, &shpk_path, p, false)?
                .map(|(b, _, _)| b),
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
            max_srv_slot: main_bind.max_srv_slot,
            max_sampler_slot: main_bind.max_sampler_slot,
            cutout_srv,
            cutout_sampler,
            vs_cbs: main_bind.vs_cbs,
            ps_cbs: main_bind.ps_cbs,
            water_g_semi,
            water_light_semi,
            water_rlr,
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
        let s = create_aniso_sampler(device, key.0, key.1)?;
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
        if let Some(srv) = self.textures.get(tex_path) {
            return Ok(srv.clone());
        }

        let Some(bytes) = assets.try_read_bytes(tex_path) else {
            eprintln!("[gpu_cache] warning: missing texture {tex_path}, using fallback");
            self.textures
                .insert(tex_path.to_string(), self.white_srv.clone());
            return Ok(self.white_srv.clone());
        };
        let tex = Texture::from_existing(Platform::Win32, &bytes)
            .map_err(|e| anyhow!("Parsing TEX {tex_path}: {e:?}"))?;

        let is_a8 = tex.format == TextureFormat::A8_UNORM;
        let (dxgi_fmt, bc_block_bytes, pixel_bytes) = match tex.format {
            TextureFormat::BC1_UNORM => (DXGI_FORMAT_BC1_UNORM, Some(8u32), 0u32),
            TextureFormat::BC2_UNORM => (DXGI_FORMAT_BC2_UNORM, Some(16), 0),
            TextureFormat::BC3_UNORM => (DXGI_FORMAT_BC3_UNORM, Some(16), 0),
            TextureFormat::BC4_UNORM => (DXGI_FORMAT_BC4_UNORM, Some(8), 0),
            TextureFormat::BC5_UNORM => (DXGI_FORMAT_BC5_UNORM, Some(16), 0),
            TextureFormat::BC7_UNORM => (DXGI_FORMAT_BC7_UNORM, Some(16), 0),
            TextureFormat::B8G8R8A8_UNORM | TextureFormat::A8_UNORM => {
                (DXGI_FORMAT_B8G8R8A8_UNORM, None, 4)
            }
            TextureFormat::B8G8R8X8_UNORM => (DXGI_FORMAT_B8G8R8X8_UNORM, None, 4),
            TextureFormat::R8_UNORM | TextureFormat::L8_UNORM => (DXGI_FORMAT_R8_UNORM, None, 1),
            TextureFormat::R16G16B16A16_FLOAT => (DXGI_FORMAT_R16G16B16A16_FLOAT, None, 8),
            other => {
                eprintln!(
                    "[gpu_cache] warning: unsupported TEX format {:?} for {tex_path}",
                    other
                );
                self.textures
                    .insert(tex_path.to_string(), self.white_srv.clone());
                return Ok(self.white_srv.clone());
            }
        };

        let mut expanded_mips: Vec<Vec<u8>> = Vec::with_capacity(if is_a8 {
            usize::from(tex.mip_levels)
        } else {
            0
        });
        let mut subresources = Vec::new();
        let mut tex_gpu_bytes = 0usize;
        for mip in 0..tex.mip_levels {
            let Some(slice) = tex.slice(mip, 0) else {
                break;
            };
            let w = u32::from(slice.width).max(1);
            let h = u32::from(slice.height).max(1);
            if is_a8 {
                let src_len = (w * h) as usize;
                let Some(src) = tex.data.get(slice.start..slice.start + src_len) else {
                    break;
                };
                let mut bgra = Vec::with_capacity(src_len * 4);
                for &a in src {
                    bgra.extend_from_slice(&[a, a, a, a]);
                }
                tex_gpu_bytes += bgra.len();
                let ptr = bgra.as_ptr().cast::<c_void>();
                expanded_mips.push(bgra);
                subresources.push(D3D11_SUBRESOURCE_DATA {
                    pSysMem: ptr,
                    SysMemPitch: w * 4,
                    SysMemSlicePitch: 0,
                });
                continue;
            }
            let (row_pitch, expected_len) = if let Some(blk) = bc_block_bytes {
                let rp = w.div_ceil(4) * blk;
                let rows = h.div_ceil(4);
                (rp, (rp * rows) as usize)
            } else {
                let rp = w * pixel_bytes;
                (rp, (rp * h) as usize)
            };
            if tex
                .data
                .get(slice.start..slice.start + expected_len)
                .is_none()
            {
                break;
            }
            tex_gpu_bytes += expected_len;
            subresources.push(D3D11_SUBRESOURCE_DATA {
                // SAFETY: The range check above covers the entire mip starting at slice.start in this texture allocation.
                pSysMem: unsafe { tex.data.as_ptr().add(slice.start).cast::<c_void>() },
                SysMemPitch: row_pitch,
                SysMemSlicePitch: 0,
            });
        }

        if subresources.is_empty() {
            eprintln!("[gpu_cache] warning: empty/truncated mip0 for {tex_path}");
            self.textures
                .insert(tex_path.to_string(), self.white_srv.clone());
            return Ok(self.white_srv.clone());
        }

        let srv = create_2d_srv(
            device,
            dxgi_fmt,
            u32::from(tex.width).max(1),
            u32::from(tex.height).max(1),
            &subresources,
        )
        .with_context(|| format!("Uploading TEX {tex_path} ({:?})", tex.format))?;

        self.total_tex_bytes += tex_gpu_bytes;
        self.textures.insert(tex_path.to_string(), srv.clone());
        Ok(srv)
    }
}
