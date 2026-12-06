//! Lazy shared GPU & parsed asset resources owned by `CharacterGpuRuntime`.
//! Allocated only when >= 1 character exists (strict zero-overhead on non-character scenes).

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use bytemuck::cast_slice;
use glam::Vec3;
use physis::tex::{TextureAttribute, TextureFormat};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_BUFFER, D3D11_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BLEND_DESC, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_EQUAL, D3D11_COMPARISON_GREATER_EQUAL,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILTER_MIN_MAG_MIP_POINT,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SAMPLER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_STENCIL_OP_KEEP, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE,
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11SamplerState,
    ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM, DXGI_FORMAT_BC1_UNORM,
    DXGI_FORMAT_BC2_UNORM, DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC4_UNORM, DXGI_FORMAT_BC5_UNORM,
    DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};

use crate::assets::anim::pap::PapFile;
use crate::assets::anim::plt::{PAPLOADTABLE_PATH, PapLoadTable};
use crate::assets::anim::sklb::SkeletonAsset;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::color_set::{COLORSET_COLS, COLORSET_HALF_COUNT, COLORSET_ROWS};
use crate::assets::chara::paths::dx11_prefixed_texture_path;
use crate::assets::chara::stm::StmFile;
use crate::assets::mdl::{RawMdl, RawMesh, RawSubmesh};
use crate::assets::skeleton::{JointMatrix3x4, MAX_SKIN_JOINTS};
use crate::assets::tex::RawTex;
use crate::assets::{FastSqPack, GameAssets, SqPackReaderPool, global_worker_pool};
use crate::renderer::character::shadow::CharaShadowShaders;
use crate::renderer::d3d_helpers::create_dynamic_cb;
use crate::renderer::gpu_cache::{
    create_1x1_bgra_srv, create_2d_srv, create_aniso_sampler, create_immutable_buffer,
};
use crate::scene::character::assemble::CharaAssemblyTables;

const HUMAN_CMP_PATH: &str = "chara/xls/charamake/human.cmp";
const STM_GUD_PATH: &str = "chara/base_material/stainingtemplate_gud.stm";
const STM_LEGACY_PATH: &str = "chara/base_material/stainingtemplate.stm";
const TILE_ORB_ARRAY_PATH: &str = "chara/common/texture/tile_orb_array.tex";
const TILE_NORM_ARRAY_PATH: &str = "chara/common/texture/tile_norm_array.tex";
const SPHERE_D_ARRAY_PATH: &str = "chara/common/texture/sphere_d_array.tex";
const TRANSPARENT_TEX_PATH: &str = "chara/common/texture/transparent.tex";

/// Uploaded character `.mdl` buffers plus skeleton bone tables & attribute metadata.
pub(super) struct CharaGpuModel {
    pub(super) vb: ID3D11Buffer,
    pub(super) ib: ID3D11Buffer,
    pub(super) meshes: Vec<RawMesh>,
    pub(super) material_names: Vec<String>,
    pub(super) bone_names: Vec<String>,
    pub(super) bone_tables: Vec<Vec<u16>>,
    pub(super) attributes: Vec<String>,
    pub(super) submeshes: Vec<RawSubmesh>,
    pub(super) bounds_min: Vec3,
    pub(super) bounds_max: Vec3,
}

/// Shared lazy character GPU buffers, system texture arrays, overlay states, and asset caches.
pub(super) struct CharaSystemResources {
    pub(super) tile_orb_array: ID3D11ShaderResourceView,
    pub(super) tile_norm_array: ID3D11ShaderResourceView,
    pub(super) sphere_d_array: ID3D11ShaderResourceView,
    pub(super) transparent_tex: ID3D11ShaderResourceView,
    pub(super) white_srv: ID3D11ShaderResourceView,
    pub(super) black_2d_srv: ID3D11ShaderResourceView,
    pub(super) flat_normal_srv: ID3D11ShaderResourceView,
    pub(super) mid_spec_srv: ID3D11ShaderResourceView,
    pub(super) default_colorset_srv: ID3D11ShaderResourceView,
    pub(super) dummy_conn_vtx_srv: ID3D11ShaderResourceView,
    pub(super) cb_instance: ID3D11Buffer,
    pub(super) cb_customize: ID3D11Buffer,
    pub(super) cb_decal_color: ID3D11Buffer,
    pub(super) cb_model_param: ID3D11Buffer,
    pub(super) cb_mat_dynamic: ID3D11Buffer,
    pub(super) cb_conn_vertex: ID3D11Buffer,
    pub(super) cb_world_view: ID3D11Buffer,
    pub(super) cb_screen_param: ID3D11Buffer,
    pub(super) cb_sphere_unrotate: ID3D11Buffer,
    pub(super) cb_ambient_actor: ID3D11Buffer,
    pub(super) cb_zero: ID3D11Buffer,
    pub(super) joint_buf_curr: ID3D11Buffer,
    pub(super) joint_srv_curr: ID3D11ShaderResourceView,
    pub(super) joint_buf_prev: ID3D11Buffer,
    pub(super) joint_srv_prev: ID3D11ShaderResourceView,
    pub(super) ds_overlay: ID3D11DepthStencilState,
    pub(super) ds_chara_composite: ID3D11DepthStencilState,
    pub(super) bs_overlay_tattoo: ID3D11BlendState,
    pub(super) bs_overlay_occlusion: ID3D11BlendState,
    pub(super) shadow: CharaShadowShaders,
    pub(super) cmp: Option<HumanCmp>,
    pub(super) stm_gud: Option<StmFile>,
    pub(super) stm_legacy: Option<StmFile>,
    pub(super) plt: Option<PapLoadTable>,
    pub(super) est_tables: CharaAssemblyTables,
    pub(super) skeletons: HashMap<String, SkeletonAsset>,
    pub(super) models: HashMap<String, CharaGpuModel>,
    paps: HashMap<String, Option<Arc<PapFile>>>,
    textures: HashMap<String, ID3D11ShaderResourceView>,
    /// Texture bytes read ahead by `prefetch_actor_assets`, keyed like `textures` and consumed by
    /// `get_or_load_texture`; cleared once the actor is built.
    staged_textures: HashMap<String, Vec<u8>>,
    aniso_samplers: HashMap<(u8, u8), ID3D11SamplerState>,
    point_samplers: HashMap<(u8, u8), ID3D11SamplerState>,
}

fn tex_dxgi_layout(fmt: TextureFormat) -> Option<(DXGI_FORMAT, Option<u32>, u32)> {
    Some(match fmt {
        TextureFormat::BC1_UNORM => (DXGI_FORMAT_BC1_UNORM, Some(8), 0),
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
        _ => return None,
    })
}

fn create_2d_array_tex_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing 2D array TEX {path}"))?;
    let fmt = tex.format().ok_or_else(|| {
        anyhow!(
            "Unsupported array TEX format {:#x} in {path}",
            tex.format_raw
        )
    })?;
    let (dxgi_fmt, bc_blk, px_bytes) = tex_dxgi_layout(fmt)
        .ok_or_else(|| anyhow!("Unsupported array TEX DXGI format {fmt:?} in {path}"))?;
    if !tex
        .attribute
        .contains(TextureAttribute::TEXTURE_TYPE2_D_ARRAY)
        || tex.layers() == 0
        || tex.mip_levels == 0
    {
        bail!("Expected Texture2DArray in {path}");
    }

    let mip_count = usize::from(tex.mip_levels);
    let layer_count = usize::from(tex.layers());
    let mut init = vec![D3D11_SUBRESOURCE_DATA::default(); mip_count * layer_count];
    for mip in 0..tex.mip_levels {
        let slice = tex
            .slice0(mip)
            .with_context(|| format!("Missing mip {mip} in {path}"))?;
        let w = u32::from(slice.width).max(1);
        let h = u32::from(slice.height).max(1);
        let (row_pitch, layer_size) = if let Some(blk) = bc_blk {
            let rp = w.div_ceil(4) * blk;
            (rp, (rp * h.div_ceil(4)) as usize)
        } else {
            let rp = w * px_bytes;
            (rp, (rp * h) as usize)
        };
        let mip_data = tex
            .data
            .get(slice.start..slice.end)
            .and_then(|d| d.get(..layer_size * layer_count))
            .with_context(|| format!("Truncated mip {mip} in {path}"))?;
        for (layer, data) in mip_data.chunks_exact(layer_size).enumerate() {
            init[layer * mip_count + usize::from(mip)] = D3D11_SUBRESOURCE_DATA {
                pSysMem: data.as_ptr().cast(),
                SysMemPitch: row_pitch,
                SysMemSlicePitch: 0,
            };
        }
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: u32::from(tex.width).max(1),
        Height: u32::from(tex.height).max(1),
        MipLevels: u32::from(tex.mip_levels),
        ArraySize: u32::from(tex.layers()),
        Format: dxgi_fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut srv) = (None, None);
    // SAFETY: Every subresource range in `init` references valid bounds within `tex.data` which
    // lives through `CreateTexture2D`; D3D11 infers a matching Texture2DArray SRV.
    unsafe {
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut texture))?;
        device.CreateShaderResourceView(
            &texture.context("CreateTexture2D (chara array) returned null")?,
            None,
            Some(&mut srv),
        )?;
    }
    srv.context("CreateShaderResourceView (chara array) returned null")
}

/// Cache/read keys for a material texture, in the order `get_or_load_texture` resolves them:
/// the DX11 `--` variant (texture flag `0x8000`) first, then the path as written.
pub(super) fn texture_resolution_order(tex_path: &str, tex_flags: u16) -> Vec<String> {
    let mut keys = Vec::with_capacity(2);
    if let Some(prefixed) = dx11_prefixed_texture_path(tex_path, tex_flags) {
        keys.push(prefixed);
    }
    if keys.first().is_none_or(|k| k != tex_path) {
        keys.push(tex_path.to_string());
    }
    keys
}

fn create_2d_tex_srv_from_bytes(
    device: &ID3D11Device,
    path: &str,
    bytes: &[u8],
) -> Result<Option<ID3D11ShaderResourceView>> {
    let tex = RawTex::parse(bytes).with_context(|| format!("Parsing TEX {path}"))?;
    let Some(fmt) = tex.format() else {
        return Ok(None);
    };
    let Some((dxgi_fmt, bc_blk, px_bytes)) = tex_dxgi_layout(fmt) else {
        return Ok(None);
    };
    let is_a8 = fmt == TextureFormat::A8_UNORM;
    let mut expanded_mips: Vec<Vec<u8>> = Vec::new();
    let mut subresources = Vec::with_capacity(usize::from(tex.mip_levels));
    for mip in 0..tex.mip_levels {
        let Some(slice) = tex.slice0(mip) else {
            break;
        };
        let w = u32::from(slice.width).max(1);
        let h = u32::from(slice.height).max(1);
        if is_a8 {
            let len = (w * h) as usize;
            let Some(src) = tex.data.get(slice.start..slice.start + len) else {
                break;
            };
            let mut bgra = Vec::with_capacity(len * 4);
            for &a in src {
                bgra.extend_from_slice(&[a, a, a, a]);
            }
            let ptr = bgra.as_ptr().cast::<c_void>();
            expanded_mips.push(bgra);
            subresources.push(D3D11_SUBRESOURCE_DATA {
                pSysMem: ptr,
                SysMemPitch: w * 4,
                SysMemSlicePitch: 0,
            });
            continue;
        }
        let (row_pitch, expected) = if let Some(blk) = bc_blk {
            let rp = w.div_ceil(4) * blk;
            (rp, (rp * h.div_ceil(4)) as usize)
        } else {
            let rp = w * px_bytes;
            (rp, (rp * h) as usize)
        };
        if tex.data.get(slice.start..slice.start + expected).is_none() {
            break;
        }
        subresources.push(D3D11_SUBRESOURCE_DATA {
            // SAFETY: Bounds `slice.start..slice.start + expected` were verified above and `tex.data` outlives upload.
            pSysMem: unsafe { tex.data.as_ptr().add(slice.start).cast::<c_void>() },
            SysMemPitch: row_pitch,
            SysMemSlicePitch: 0,
        });
    }
    if subresources.is_empty() {
        return Ok(None);
    }
    let srv = create_2d_srv(
        device,
        dxgi_fmt,
        u32::from(tex.width).max(1),
        u32::from(tex.height).max(1),
        &subresources,
    )?;
    drop(expanded_mips);
    Ok(Some(srv))
}

/// Uploads an `8 × 32` `DXGI_FORMAT_R16G16B16A16_FLOAT` character colorset (`g_SamplerTable`).
pub(super) fn create_colorset_srv(
    device: &ID3D11Device,
    halfs: &[u16; COLORSET_HALF_COUNT],
) -> Result<ID3D11ShaderResourceView> {
    let bytes: &[u8] = cast_slice(halfs);
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: (COLORSET_COLS * 8) as u32,
        SysMemSlicePitch: 0,
    }];
    create_2d_srv(
        device,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        COLORSET_COLS as u32,
        COLORSET_ROWS as u32,
        &init,
    )
}

fn create_dynamic_joint_buffer(
    device: &ID3D11Device,
) -> Result<(ID3D11Buffer, ID3D11ShaderResourceView)> {
    let stride = std::mem::size_of::<JointMatrix3x4>() as u32;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: (MAX_SKIN_JOINTS as u32) * stride,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: stride,
    };
    let mut buf: Option<ID3D11Buffer> = None;
    // SAFETY: Buffer descriptor and output slot are live local values for this device call.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    let buf = buf.ok_or_else(|| anyhow!("CreateBuffer (dynamic joint palette) null"))?;
    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        ..Default::default()
    };
    srv_desc.Anonymous.Buffer.Anonymous2.NumElements = MAX_SKIN_JOINTS as u32;
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    // SAFETY: `buf` is a structured buffer on `device` matching `srv_desc`.
    unsafe {
        device.CreateShaderResourceView(&buf, Some(&srv_desc), Some(&mut srv))?;
    }
    Ok((
        buf,
        srv.ok_or_else(|| anyhow!("CreateShaderResourceView (joint palette) null"))?,
    ))
}

fn create_dummy_conn_vtx_srv(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    // 16B `{0, 0, 0, -1.0}` StructuredBuffer<float4>: required by `skin.shpk` VS.
    let sentinel: [f32; 4] = [0.0, 0.0, 0.0, -1.0];
    let buf = create_immutable_buffer(
        device,
        cast_slice(&sentinel),
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        16,
    )?;
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        ..Default::default()
    };
    desc.Anonymous.Buffer.Anonymous2.NumElements = 1;
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    // SAFETY: `buf` is a 1-element 16B structured buffer on `device` matching `desc`.
    unsafe {
        device.CreateShaderResourceView(&buf, Some(&desc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (dummy_conn_vtx) null"))
}

fn create_overlay_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
        StencilEnable: true.into(),
        StencilReadMask: 0xF0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: Descriptor and output slot remain live throughout CreateDepthStencilState.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (chara overlay) null"))
}

/// Retail per-material `PASS_COMPOSITE` (`0x955C0B73`) depth/stencil state: matches the exact
/// `PASS_G_OPAQUE` depth (`DepthFunc = EQUAL`, `DepthWrite = ZERO`) and character stencil `0x20`.
fn create_chara_composite_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_EQUAL,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D11_COMPARISON_EQUAL,
        StencilEnable: true.into(),
        StencilReadMask: 0xF0,
        StencilWriteMask: 0xF0,
        FrontFace: op,
        BackFace: op,
    };
    let mut ds = None;
    // SAFETY: Descriptor and output slot remain live throughout CreateDepthStencilState.
    unsafe {
        device.CreateDepthStencilState(&desc, Some(&mut ds))?;
    }
    ds.ok_or_else(|| anyhow!("CreateDepthStencilState (chara composite) null"))
}

fn create_overlay_tattoo_bs(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC {
        IndependentBlendEnable: true.into(),
        ..Default::default()
    };
    // Write ONLY RT2 (albedo): alpha-blend RGB, keep destination AO in RT2.a.
    desc.RenderTarget[2] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_SRC_ALPHA,
        DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ZERO,
        DestBlendAlpha: D3D11_BLEND_ONE,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut bs = None;
    // SAFETY: Descriptor and output slot remain live throughout CreateBlendState.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut bs))?;
    }
    bs.ok_or_else(|| anyhow!("CreateBlendState (chara overlay tattoo) null"))
}

fn create_overlay_occlusion_bs(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC {
        IndependentBlendEnable: true.into(),
        ..Default::default()
    };
    // Verified from characterocclusion.shpk PS: outputs o1=(lerp(1,v1.z,a),1,1,1) & o2=(lerp(1,v1.y,a),...,1)
    // -> multiplicative blend (dst * src) on RT1 & RT2 only, preserving destination alpha.
    let mul_rt = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_DEST_COLOR,
        DestBlend: D3D11_BLEND_ZERO,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ZERO,
        DestBlendAlpha: D3D11_BLEND_ONE,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    desc.RenderTarget[1] = mul_rt;
    desc.RenderTarget[2] = mul_rt;
    let mut bs = None;
    // SAFETY: Descriptor and output slot remain live throughout CreateBlendState.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut bs))?;
    }
    bs.ok_or_else(|| anyhow!("CreateBlendState (chara overlay occlusion) null"))
}

fn decode_addr_mode(bits: u8) -> D3D11_TEXTURE_ADDRESS_MODE {
    match bits & 0x3 {
        1 => D3D11_TEXTURE_ADDRESS_MIRROR,
        2 => D3D11_TEXTURE_ADDRESS_CLAMP,
        _ => D3D11_TEXTURE_ADDRESS_WRAP,
    }
}

fn create_point_sampler(
    device: &ID3D11Device,
    u_mode: u8,
    v_mode: u8,
) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
        AddressU: decode_addr_mode(u_mode),
        AddressV: decode_addr_mode(v_mode),
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut samp = None;
    // SAFETY: Descriptor and output slot remain live throughout CreateSamplerState.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut samp))?;
    }
    samp.ok_or_else(|| anyhow!("CreateSamplerState (chara point) null"))
}

fn load_array_or_fallback(
    device: &ID3D11Device,
    bytes: Option<&[u8]>,
    path: &str,
    fallback_bgra: [u8; 4],
) -> Result<ID3D11ShaderResourceView> {
    if let Some(bytes) = bytes
        && let Ok(srv) = create_2d_array_tex_from_bytes(device, path, bytes)
    {
        return Ok(srv);
    }
    // 1x1 1-slice Texture2DArray fallback so HLSL `Texture2DArray` sampling stays well-defined.
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: fallback_bgra.as_ptr().cast(),
        SysMemPitch: 4,
        SysMemSlicePitch: 0,
    }];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let (mut tex, mut srv) = (None, None);
    // SAFETY: Local 4-byte pixel and descriptors stay live for texture/SRV creation.
    unsafe {
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut tex))?;
        let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        srv_desc.ViewDimension =
            windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2DARRAY;
        srv_desc.Anonymous.Texture2DArray.MipLevels = 1;
        srv_desc.Anonymous.Texture2DArray.ArraySize = 1;
        device.CreateShaderResourceView(
            &tex.context("fallback array tex null")?,
            Some(&srv_desc),
            Some(&mut srv),
        )?;
    }
    srv.context("fallback array srv null")
}

const SYSTEM_TEXTURE_PATHS: [&str; 4] = [
    TILE_ORB_ARRAY_PATH,
    TILE_NORM_ARRAY_PATH,
    SPHERE_D_ARRAY_PATH,
    TRANSPARENT_TEX_PATH,
];

/// Reads the shared character texture arrays and `transparent.tex` in parallel.
fn read_system_textures(fast: &Arc<FastSqPack>) -> [Option<Vec<u8>>; 4] {
    let tasks: Vec<_> = SYSTEM_TEXTURE_PATHS
        .iter()
        .map(|&path| {
            let fast = Arc::clone(fast);
            move |pool: &mut SqPackReaderPool| fast.read_with_pool(path, pool).ok()
        })
        .collect();
    let mut out = global_worker_pool().run_all(tasks).into_iter();
    std::array::from_fn(|_| out.next().flatten())
}

/// Parsed character lookup tables read through the (raw-cached) `GameAssets` path.
struct CharaTables {
    cmp: Option<HumanCmp>,
    stm_gud: Option<StmFile>,
    stm_legacy: Option<StmFile>,
    plt: Option<PapLoadTable>,
    est_tables: CharaAssemblyTables,
}

impl CharaTables {
    fn load(assets: &mut GameAssets) -> Self {
        Self {
            cmp: assets
                .try_read_bytes(HUMAN_CMP_PATH)
                .and_then(|b| HumanCmp::parse(&b).ok()),
            stm_gud: assets
                .try_read_bytes(STM_GUD_PATH)
                .and_then(|b| StmFile::parse(&b).ok()),
            stm_legacy: assets
                .try_read_bytes(STM_LEGACY_PATH)
                .and_then(|b| StmFile::parse(&b).ok()),
            plt: assets
                .try_read_bytes(PAPLOADTABLE_PATH)
                .and_then(|b| PapLoadTable::parse(&b).ok()),
            est_tables: CharaAssemblyTables::load(assets),
        }
    }
}

impl CharaSystemResources {
    pub(super) fn new(device: &ID3D11Device, assets: &mut GameAssets) -> Result<Self> {
        // The four system textures are read on the worker pool while this thread reads the
        // raw-cached tables (`human.cmp`, staining templates, `paploadtable`) and EST/EQDP data.
        let fast = assets.fast_sqpack();
        let (system_tex, tables) = std::thread::scope(|scope| {
            let textures = scope.spawn(|| read_system_textures(&fast));
            let tables = CharaTables::load(assets);
            let textures = textures
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (textures, tables)
        });
        let [orb_bytes, norm_bytes, sphere_bytes, transparent_bytes] = system_tex;
        let tile_orb_array = load_array_or_fallback(
            device,
            orb_bytes.as_deref(),
            TILE_ORB_ARRAY_PATH,
            [255, 128, 255, 255],
        )?;
        let tile_norm_array = load_array_or_fallback(
            device,
            norm_bytes.as_deref(),
            TILE_NORM_ARRAY_PATH,
            [255, 128, 128, 255],
        )?;
        let sphere_d_array = load_array_or_fallback(
            device,
            sphere_bytes.as_deref(),
            SPHERE_D_ARRAY_PATH,
            [0, 0, 0, 255],
        )?;
        let transparent_tex = transparent_bytes
            .and_then(|b| create_2d_tex_srv_from_bytes(device, TRANSPARENT_TEX_PATH, &b).ok())
            .flatten()
            .unwrap_or(create_1x1_bgra_srv(device, [0, 0, 0, 0])?);
        let CharaTables {
            cmp,
            stm_gud,
            stm_legacy,
            plt,
            est_tables,
        } = tables;

        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        let black_2d_srv = create_1x1_bgra_srv(device, [0, 0, 0, 255])?;
        let flat_normal_srv = create_1x1_bgra_srv(device, [255, 128, 128, 255])?;
        let mid_spec_srv = create_1x1_bgra_srv(device, [0, 128, 128, 255])?;
        let default_colorset_srv = create_colorset_srv(device, &[0u16; COLORSET_HALF_COUNT])?;
        let dummy_conn_vtx_srv = create_dummy_conn_vtx_srv(device)?;

        let (joint_buf_curr, joint_srv_curr) = create_dynamic_joint_buffer(device)?;
        let (joint_buf_prev, joint_srv_prev) = create_dynamic_joint_buffer(device)?;

        let cb_bind = windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER.0 as u32;
        let sphere_unrotate_ident: [[f32; 4]; 3] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let cb_sphere_unrotate =
            create_immutable_buffer(device, cast_slice(&sphere_unrotate_ident), cb_bind, 0, 0)?;
        let cb_zero = create_immutable_buffer(device, &[0u8; 512], cb_bind, 0, 0)?;

        Ok(Self {
            tile_orb_array,
            tile_norm_array,
            sphere_d_array,
            transparent_tex,
            white_srv,
            black_2d_srv,
            flat_normal_srv,
            mid_spec_srv,
            default_colorset_srv,
            dummy_conn_vtx_srv,
            cb_instance: create_dynamic_cb(device, 176)?,
            cb_customize: create_dynamic_cb(device, 112)?,
            cb_decal_color: create_dynamic_cb(device, 16)?,
            cb_model_param: create_dynamic_cb(device, 16)?,
            cb_mat_dynamic: create_dynamic_cb(device, 16)?,
            cb_conn_vertex: create_dynamic_cb(device, 16)?,
            cb_world_view: create_dynamic_cb(device, 96)?,
            cb_screen_param: create_dynamic_cb(device, 48)?,
            cb_sphere_unrotate,
            cb_ambient_actor: create_dynamic_cb(device, 160)?,
            cb_zero,
            joint_buf_curr,
            joint_srv_curr,
            joint_buf_prev,
            joint_srv_prev,
            ds_overlay: create_overlay_ds(device)?,
            ds_chara_composite: create_chara_composite_ds(device)?,
            bs_overlay_tattoo: create_overlay_tattoo_bs(device)?,
            bs_overlay_occlusion: create_overlay_occlusion_bs(device)?,
            shadow: CharaShadowShaders::new(device)?,
            cmp,
            stm_gud,
            stm_legacy,
            plt,
            est_tables,
            skeletons: HashMap::new(),
            models: HashMap::new(),
            paps: HashMap::new(),
            textures: HashMap::new(),
            staged_textures: HashMap::new(),
            aniso_samplers: HashMap::new(),
            point_samplers: HashMap::new(),
        })
    }

    pub(super) fn get_or_load_model(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        mdl_path: &str,
    ) -> Result<&CharaGpuModel> {
        if !self.models.contains_key(mdl_path) {
            let bytes = assets
                .read_uncached(mdl_path)
                .with_context(|| format!("Reading character MDL {mdl_path}"))?;
            let raw = RawMdl::parse(&bytes)
                .with_context(|| format!("Parsing character MDL {mdl_path}"))?;
            let vb_bytes = if raw.lod0_vb.is_empty() {
                &[0u8; 16][..]
            } else {
                &raw.lod0_vb
            };
            let ib_bytes = if raw.lod0_ib.is_empty() {
                &[0u8; 6][..]
            } else {
                &raw.lod0_ib
            };
            let vb =
                create_immutable_buffer(device, vb_bytes, D3D11_BIND_VERTEX_BUFFER.0 as u32, 0, 0)?;
            let ib =
                create_immutable_buffer(device, ib_bytes, D3D11_BIND_INDEX_BUFFER.0 as u32, 0, 0)?;
            self.models.insert(
                mdl_path.to_string(),
                CharaGpuModel {
                    vb,
                    ib,
                    meshes: raw.meshes,
                    material_names: raw.material_names,
                    bone_names: raw.bone_names,
                    bone_tables: raw.bone_tables,
                    attributes: raw.attributes,
                    submeshes: raw.submeshes,
                    bounds_min: raw.bounds_min,
                    bounds_max: raw.bounds_max,
                },
            );
        }
        Ok(self.models.get(mdl_path).expect("inserted model"))
    }

    pub(super) fn get_or_load_texture(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        tex_path: &str,
        tex_flags: u16,
    ) -> Result<Option<(String, ID3D11ShaderResourceView)>> {
        if tex_path.is_empty() {
            return Ok(None);
        }
        // The DX11 `--` variant wins when it is cached or readable; otherwise the plain path.
        for key in texture_resolution_order(tex_path, tex_flags) {
            if let Some(srv) = self.textures.get(&key) {
                return Ok(Some((key, srv.clone())));
            }
            let bytes = match self.staged_textures.remove(&key) {
                Some(bytes) => bytes,
                None => match assets.try_read_uncached(&key) {
                    Some(bytes) => bytes,
                    None => continue,
                },
            };
            let Some(srv) = create_2d_tex_srv_from_bytes(device, &key, &bytes)? else {
                return Ok(None);
            };
            self.textures.insert(key.clone(), srv.clone());
            return Ok(Some((key, srv)));
        }
        Ok(None)
    }

    pub(super) fn has_texture(&self, key: &str) -> bool {
        self.textures.contains_key(key)
    }

    pub(super) fn stage_texture(&mut self, key: String, bytes: Vec<u8>) {
        self.staged_textures.entry(key).or_insert(bytes);
    }

    pub(super) fn clear_staged_textures(&mut self) {
        self.staged_textures.clear();
    }

    pub(super) fn get_aniso_sampler(
        &mut self,
        device: &ID3D11Device,
        u_mode: u8,
        v_mode: u8,
    ) -> Result<ID3D11SamplerState> {
        let key = (u_mode & 0x3, v_mode & 0x3);
        if let Some(s) = self.aniso_samplers.get(&key) {
            return Ok(s.clone());
        }
        let s = create_aniso_sampler(device, key.0, key.1, 16)?;
        self.aniso_samplers.insert(key, s.clone());
        Ok(s)
    }

    pub(super) fn get_point_sampler(
        &mut self,
        device: &ID3D11Device,
        u_mode: u8,
        v_mode: u8,
    ) -> Result<ID3D11SamplerState> {
        let key = (u_mode & 0x3, v_mode & 0x3);
        if let Some(s) = self.point_samplers.get(&key) {
            return Ok(s.clone());
        }
        let s = create_point_sampler(device, key.0, key.1)?;
        self.point_samplers.insert(key, s.clone());
        Ok(s)
    }

    pub(super) fn get_or_load_skeleton(
        &mut self,
        assets: &mut GameAssets,
        sklb_path: &str,
    ) -> Result<SkeletonAsset> {
        if let Some(skel) = self.skeletons.get(sklb_path) {
            return Ok(skel.clone());
        }
        let bytes = assets
            .read_bytes(sklb_path)
            .with_context(|| format!("Reading character SKLB {sklb_path}"))?;
        let skel = SkeletonAsset::parse_sklb(&bytes)
            .with_context(|| format!("Parsing character SKLB {sklb_path}"))?;
        self.skeletons.insert(sklb_path.to_string(), skel.clone());
        Ok(skel)
    }

    /// Loads and caches an immutable `.pap` animation package by lowercase path so multiple
    /// actors sharing a resident idle `.pap` decode Havok Tagfile v3 only once.
    pub(super) fn get_or_load_pap(
        &mut self,
        assets: &mut GameAssets,
        pap_path: &str,
    ) -> Option<Arc<PapFile>> {
        let key = pap_path.to_ascii_lowercase();
        if let Some(cached) = self.paps.get(&key) {
            return cached.clone();
        }
        let parsed = assets
            .try_read_uncached(&key)
            .and_then(|b| PapFile::parse(&b).ok())
            .map(Arc::new);
        self.paps.insert(key, parsed.clone());
        parsed
    }
}
