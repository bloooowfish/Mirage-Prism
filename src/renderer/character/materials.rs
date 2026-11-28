//! Character material compilation, isolated CB/SRV roles (preventing `g_InstanceParameter`
//! collision with `gpu_cache/mod.rs`), and 8×32 `RGBA16F` dyed colorset SRV preparation.

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, ID3D11Buffer, ID3D11Device, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::GameAssets;
use crate::assets::mdl::RawVertexElement;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::StageResource;
use crate::renderer::character::resources::{CharaSystemResources, create_colorset_srv};
use crate::renderer::gpu_cache::create_immutable_buffer;
use crate::renderer::shaders::ShaderCache;
use crate::scene::character::material_plan::{
    CharaDrawStage, build_colorset_table_halfs, classify_chara_shader, mesh_has_flow_tangent,
    select_chara_opaque_pass,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CharaCbRole {
    Camera,
    Common,
    PbrCommon,
    Material,
    MaterialDynamic,
    Instance,
    Customize,
    DecalColor,
    ModelParam,
    ConnectionVertex,
    WorldViewMatrix,
    Zero,
}

impl CharaCbRole {
    pub(super) fn from_name(name: &str) -> Self {
        match name {
            "g_CameraParameter" => Self::Camera,
            "g_CommonParameter" => Self::Common,
            "g_PbrParameterCommon" => Self::PbrCommon,
            "g_MaterialParameter" => Self::Material,
            "g_MaterialParameterDynamic" => Self::MaterialDynamic,
            "g_InstanceParameter" => Self::Instance,
            "g_CustomizeParameter" => Self::Customize,
            "g_DecalColor" => Self::DecalColor,
            "g_ModelParameter" => Self::ModelParam,
            "g_ConnectionVertex" => Self::ConnectionVertex,
            "g_WorldViewMatrix" => Self::WorldViewMatrix,
            _ => Self::Zero,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CharaVsSrvRole {
    JointMatrixArray,
    JointMatrixArrayPrev,
    InputConnectionVertex,
}

impl CharaVsSrvRole {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name {
            "g_JointMatrixArray" => Some(Self::JointMatrixArray),
            "g_JointMatrixArrayPrev" => Some(Self::JointMatrixArrayPrev),
            "g_InputConnectionVertex" | "g_InputConnectionVertexPrev" => {
                Some(Self::InputConnectionVertex)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CharaPsSysSrvRole {
    ShaderTypeParameter,
    Dither,
    ReflectionArray,
    ReflectionCube,
}

impl CharaPsSysSrvRole {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name {
            "g_ShaderTypeParameter" => Some(Self::ShaderTypeParameter),
            "g_SamplerDither" => Some(Self::Dither),
            "g_SamplerReflectionArray" => Some(Self::ReflectionArray),
            "g_SamplerReflection" | "g_SamplerCubeMap" | "g_SamplerEnvMap" => {
                Some(Self::ReflectionCube)
            }
            _ => None,
        }
    }
}

/// Prepared GPU binding record for one mesh + material pair of a character part.
pub(super) struct PreparedCharaMaterial {
    pub(super) stage: CharaDrawStage,
    pub(super) vs: ID3D11VertexShader,
    pub(super) ps: ID3D11PixelShader,
    pub(super) input_layout: ID3D11InputLayout,
    pub(super) material_cb: ID3D11Buffer,
    pub(super) two_sided: bool,
    pub(super) vs_cbs: Vec<(u32, CharaCbRole)>,
    pub(super) ps_cbs: Vec<(u32, CharaCbRole)>,
    pub(super) vs_srvs: Vec<(u32, CharaVsSrvRole)>,
    pub(super) ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub(super) ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub(super) ps_sys_srvs: Vec<(u32, CharaPsSysSrvRole)>,
    pub(super) max_srv_slot: u32,
    pub(super) max_sampler_slot: u32,
}

fn shpk_full_path(shpk_name: &str) -> String {
    if shpk_name.starts_with("shader/") {
        shpk_name.to_string()
    } else {
        format!("shader/sm5/shpk/{shpk_name}")
    }
}

fn fallback_srv_for_decl(
    res: &CharaSystemResources,
    decl: &StageResource,
) -> ID3D11ShaderResourceView {
    if decl.name.contains("Normal") || decl.name.contains("normal") {
        res.flat_normal_srv.clone()
    } else if decl.name.contains("Mask") || decl.name.contains("Specular") {
        res.mid_spec_srv.clone()
    } else if decl.name.contains("Decal") {
        res.transparent_tex.clone()
    } else {
        res.white_srv.clone()
    }
}

fn bind_material_samplers(
    device: &ID3D11Device,
    res: &mut CharaSystemResources,
    linear_clamp: &ID3D11SamplerState,
    linear_wrap: &ID3D11SamplerState,
    mtrl: &MtrlFile,
    decls: &[StageResource],
) -> Result<([Option<ID3D11SamplerState>; 16], u32)> {
    let mut ps_samplers: [Option<ID3D11SamplerState>; 16] = Default::default();
    let mut max_slot = 0u32;
    for decl in decls {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        max_slot = max_slot.max(slot as u32 + 1);
        let samp = if decl.name == "g_SamplerIndex" {
            let (u, v) = mtrl
                .samplers
                .iter()
                .find(|s| s.id == decl.id)
                .map_or((0, 0), |ms| {
                    ((ms.flags & 0x3) as u8, ((ms.flags >> 2) & 0x3) as u8)
                });
            // CRITICAL: g_SamplerIndex (s1) is also reused by character.shpk for discrete
            // g_SamplerTable lookups; MUST use POINT filtering to prevent row/SPM interpolation!
            res.get_point_sampler(device, u, v)?
        } else if decl.name == "g_SamplerTable" || decl.name == "g_SamplerSphereMap" {
            linear_clamp.clone()
        } else if decl.name == "g_SamplerTileOrb" || decl.name == "g_SamplerTileNormal" {
            linear_wrap.clone()
        } else if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
            let u = (ms.flags & 0x3) as u8;
            let v = ((ms.flags >> 2) & 0x3) as u8;
            res.get_aniso_sampler(device, u, v)?
        } else {
            linear_wrap.clone()
        };
        ps_samplers[slot] = Some(samp);
    }
    Ok((ps_samplers, max_slot))
}

struct BoundCharaTextures {
    ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    ps_sys_srvs: Vec<(u32, CharaPsSysSrvRole)>,
    max_slot: u32,
}

fn bind_material_textures(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    res: &mut CharaSystemResources,
    mtrl: &MtrlFile,
    decls: &[StageResource],
    colorset_srv: Option<&ID3D11ShaderResourceView>,
) -> Result<BoundCharaTextures> {
    let mut ps_srvs: [Option<ID3D11ShaderResourceView>; 16] = Default::default();
    let mut ps_sys_srvs = Vec::new();
    let mut max_slot = 0u32;

    for decl in decls {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        max_slot = max_slot.max(slot as u32 + 1);
        match decl.name.as_str() {
            "g_SamplerTable" => {
                ps_srvs[slot] = Some(
                    colorset_srv
                        .cloned()
                        .unwrap_or_else(|| res.default_colorset_srv.clone()),
                );
                continue;
            }
            "g_SamplerTileOrb" => {
                ps_srvs[slot] = Some(res.tile_orb_array.clone());
                continue;
            }
            "g_SamplerTileNormal" => {
                ps_srvs[slot] = Some(res.tile_norm_array.clone());
                continue;
            }
            "g_SamplerSphereMap" => {
                ps_srvs[slot] = Some(res.sphere_d_array.clone());
                continue;
            }
            _ => {}
        }
        if let Some(role) = CharaPsSysSrvRole::from_name(&decl.name)
            && (role != CharaPsSysSrvRole::ReflectionCube
                || mtrl.samplers.iter().all(|s| s.id != decl.id))
        {
            ps_sys_srvs.push((slot as u32, role));
            continue;
        }
        if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
            let idx = usize::from(ms.texture_index);
            if let Some(tex_path) = mtrl.texture_paths.get(idx) {
                let flags = mtrl.texture_flags.get(idx).copied().unwrap_or(0);
                if let Some(srv) = res.get_or_load_texture(device, assets, tex_path, flags)? {
                    ps_srvs[slot] = Some(srv);
                }
            }
        }
        if ps_srvs[slot].is_none() {
            ps_srvs[slot] = Some(fallback_srv_for_decl(res, decl));
        }
    }
    Ok(BoundCharaTextures {
        ps_srvs,
        ps_sys_srvs,
        max_slot,
    })
}

pub(super) struct CharaMaterialRequest<'a> {
    pub(super) mtrl_path: &'a str,
    pub(super) mesh_elements: &'a [RawVertexElement],
    pub(super) skinned: bool,
    pub(super) stain0: u8,
    pub(super) stain1: u8,
    pub(super) linear_clamp: &'a ID3D11SamplerState,
    pub(super) linear_wrap: &'a ID3D11SamplerState,
}

/// Compiles shaders, input layout, `g_MaterialParameter` CB, dyed 8×32 `RGBA16F` colorset SRV,
/// and all texture/sampler bindings for one character mesh material.
pub(super) fn prepare_chara_material(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    res: &mut CharaSystemResources,
    req: &CharaMaterialRequest<'_>,
) -> Result<Option<PreparedCharaMaterial>> {
    let Some(mtrl_bytes) = assets.try_read_bytes(req.mtrl_path) else {
        return Ok(None);
    };
    let mtrl = MtrlFile::parse(&mtrl_bytes)
        .with_context(|| format!("Parsing character MTRL {}", req.mtrl_path))?;
    let stage = classify_chara_shader(&mtrl.shpk_name);
    if stage == CharaDrawStage::ForwardGlass {
        // Forward glass/transparency pass lands in M2 (`PASS_BG_GLASS`).
        return Ok(None);
    }

    let shpk_path = shpk_full_path(&mtrl.shpk_name);
    shaders.load_shpk(assets, &shpk_path)?;
    let has_flow = mesh_has_flow_tangent(req.mesh_elements);

    let (pass, vs_cbs, vs_texs, ps_cbs, ps_sams, ps_texs, cb_bytes) = {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("Missing character shpk {shpk_path}"))?;
        let Some(pass) = select_chara_opaque_pass(pkg, req.skinned, has_flow, &mtrl.shader_keys)
        else {
            return Ok(None);
        };
        let Some(vs_stage) = pkg.vertex_shaders.get(pass.vs_index as usize) else {
            return Ok(None);
        };
        let Some(ps_stage) = pkg.pixel_shaders.get(pass.ps_index as usize) else {
            return Ok(None);
        };
        let cb = pkg.build_material_cb(&mtrl.constants, &mtrl.shader_values);
        (
            pass,
            vs_stage.cbs.clone(),
            vs_stage.textures.clone(),
            ps_stage.cbs.clone(),
            ps_stage.samplers.clone(),
            ps_stage.textures.clone(),
            cb,
        )
    };

    let vs = shaders.get_or_create_vs(device, &shpk_path, pass.vs_index)?;
    let ps = shaders.get_or_create_ps(device, &shpk_path, pass.ps_index)?;
    let input_layout =
        shaders.get_or_create_input_layout(device, &shpk_path, pass.vs_index, req.mesh_elements)?;

    let mut padded_cb = cb_bytes;
    let aligned = padded_cb.len().max(16).div_ceil(16) * 16;
    padded_cb.resize(aligned, 0);
    let material_cb = create_immutable_buffer(
        device,
        &padded_cb,
        D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        0,
        0,
    )?;

    let colorset_srv = build_colorset_table_halfs(
        &mtrl,
        res.stm_gud.as_ref(),
        res.stm_legacy.as_ref(),
        req.stain0,
        req.stain1,
    )
    .map(|halfs| create_colorset_srv(device, &halfs))
    .transpose()?;

    let (ps_samplers, max_sampler_slot) = bind_material_samplers(
        device,
        res,
        req.linear_clamp,
        req.linear_wrap,
        &mtrl,
        &ps_sams,
    )?;
    let BoundCharaTextures {
        ps_srvs,
        ps_sys_srvs,
        max_slot: max_srv_slot,
    } = bind_material_textures(device, assets, res, &mtrl, &ps_texs, colorset_srv.as_ref())?;

    let two_sided = (mtrl.material_flags & 0x01) == 0 || (mtrl.material_flags & 0x10) != 0;
    Ok(Some(PreparedCharaMaterial {
        stage,
        vs,
        ps,
        input_layout,
        material_cb,
        two_sided,
        vs_cbs: vs_cbs
            .iter()
            .map(|c| (u32::from(c.slot), CharaCbRole::from_name(&c.name)))
            .collect(),
        ps_cbs: ps_cbs
            .iter()
            .map(|c| (u32::from(c.slot), CharaCbRole::from_name(&c.name)))
            .collect(),
        vs_srvs: vs_texs
            .iter()
            .filter_map(|t| CharaVsSrvRole::from_name(&t.name).map(|r| (u32::from(t.slot), r)))
            .collect(),
        ps_srvs,
        ps_samplers,
        ps_sys_srvs,
        max_srv_slot,
        max_sampler_slot,
    }))
}
