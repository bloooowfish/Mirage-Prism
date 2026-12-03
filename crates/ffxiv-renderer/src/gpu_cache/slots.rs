use windows::Win32::Graphics::Direct3D11::{
    ID3D11PixelShader, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::StageResource;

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

pub(super) type CutoutBinding = (
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11SamplerState>,
    Option<(u8, u8)>,
);

pub(super) type BuiltPassBinding = (
    MaterialPassBinding,
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11SamplerState>,
    Option<(u8, u8)>,
);

pub(super) fn classify_sys_role(decl: &StageResource, mtrl: &MtrlFile) -> Option<SysTexRole> {
    if let Some(role) = SysTexRole::from_name(&decl.name) {
        Some(role)
    } else if decl.name == "g_SamplerEnvMap" && mtrl.samplers.iter().all(|s| s.id != decl.id) {
        Some(SysTexRole::ReflectionCube)
    } else {
        None
    }
}

pub(super) fn extract_cutout_binding(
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
