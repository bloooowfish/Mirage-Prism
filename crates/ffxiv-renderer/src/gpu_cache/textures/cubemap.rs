use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURECUBE, D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS, D3D11_RESOURCE_MISC_TEXTURECUBE,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_UAV_DIMENSION_TEXTURE2DARRAY, D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_IMMUTABLE, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};

use crate::assets::shcd::ShcdProgram;
use crate::assets::{GameAssets, SqPackReaderPool, global_worker_pool};
use crate::renderer::d3d_helpers::{
    create_black_cube_array_srv, create_dynamic_cb, update_dynamic_buffer,
};

use super::super::EnvSlicePlan;
use super::decode::decode_cubemap_tex;

/// Generates a seamless 32x32x32 3D caustics interference volume (`water.shpk` `g_SamplerCaustics`).
pub const SYSTEM_TEXTURE_PATHS: [&str; 9] = [
    "common/graphics/texture/-caustics.tex",
    "common/graphics/texture/-caustics02.tex",
    "common/graphics/texture/-fresnel.tex",
    "common/graphics/texture/-distortion.tex",
    "common/graphics/texture/-noise.tex",
    "common/graphics/texture/-omni_shadow_index_table.tex",
    "common/graphics/texture/-sss_kernel_ssst.tex",
    "common/graphics/texture/-dither.tex",
    "common/graphics/texture/-bn_64_00.tex",
];

pub const BLUE_NOISE_PATHS: [&str; 16] = [
    "common/graphics/texture/-bn_64_00.tex",
    "common/graphics/texture/-bn_64_01.tex",
    "common/graphics/texture/-bn_64_02.tex",
    "common/graphics/texture/-bn_64_03.tex",
    "common/graphics/texture/-bn_64_04.tex",
    "common/graphics/texture/-bn_64_05.tex",
    "common/graphics/texture/-bn_64_06.tex",
    "common/graphics/texture/-bn_64_07.tex",
    "common/graphics/texture/-bn_64_08.tex",
    "common/graphics/texture/-bn_64_09.tex",
    "common/graphics/texture/-bn_64_10.tex",
    "common/graphics/texture/-bn_64_11.tex",
    "common/graphics/texture/-bn_64_12.tex",
    "common/graphics/texture/-bn_64_13.tex",
    "common/graphics/texture/-bn_64_14.tex",
    "common/graphics/texture/-bn_64_15.tex",
];

pub(super) type CubeViews = (ID3D11ShaderResourceView, ID3D11ShaderResourceView);

fn create_cubemap_views_from_bytes(
    device: &ID3D11Device,
    tex_path: &str,
    bytes: &[u8],
) -> Result<CubeViews> {
    let parsed = decode_cubemap_tex(tex_path, bytes)?;
    let subresources: Vec<D3D11_SUBRESOURCE_DATA> = parsed
        .faces
        .iter()
        .map(|&(data, row_pitch)| D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: row_pitch,
            SysMemSlicePitch: 0,
        })
        .collect();

    let desc = D3D11_TEXTURE2D_DESC {
        Width: parsed.width,
        Height: parsed.height,
        MipLevels: parsed.valid_mips as u32,
        ArraySize: 6,
        Format: parsed.dxgi_fmt,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
    };
    let mut cube: Option<ID3D11Texture2D> = None;
    // SAFETY: The array contains one checked byte range per face and mip; bytes outlives CreateTexture2D.
    unsafe {
        device.CreateTexture2D(&desc, Some(subresources.as_ptr()), Some(&mut cube))?;
    }
    let cube = cube.ok_or_else(|| anyhow!("CreateTexture2D (cubemap) returned null"))?;

    let mut array_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: parsed.dxgi_fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    array_desc.Anonymous.TextureCubeArray.MipLevels = parsed.valid_mips as u32;
    array_desc.Anonymous.TextureCubeArray.NumCubes = 1;
    let mut array_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&array_desc), Some(&mut array_srv))?;
    }

    let mut cube_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: parsed.dxgi_fmt,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE,
        ..Default::default()
    };
    cube_desc.Anonymous.TextureCube.MipLevels = parsed.valid_mips as u32;
    let mut cube_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&cube, Some(&cube_desc), Some(&mut cube_srv))?;
    }

    Ok((
        array_srv
            .ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap array) returned null"))?,
        cube_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (cubemap) returned null"))?,
    ))
}

pub fn load_cubemap_array_srv(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    tex_path: &str,
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    let bytes = assets
        .read_uncached(tex_path)
        .with_context(|| format!("Reading cubemap TEX {tex_path}"))?;
    create_cubemap_views_from_bytes(device, tex_path, &bytes)
}

/// Builds a multi-probe `TextureCubeArray` + primary `TextureCube` via retail `CopyEnvLocation.shcd`.
#[cfg(test)]
pub(crate) fn load_multi_cubemap_array_srv(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    paths: &[String],
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    load_multi_cubemap_array_srv_with_cs(device, ctx, assets, linear_clamp, paths, None)
}

pub(crate) fn load_multi_cubemap_array_srv_with_cs(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    paths: &[String],
    cached_copy_cs: Option<&ID3D11ComputeShader>,
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    let loaded: Vec<Option<CubeViews>> = if paths.len() <= 1 {
        paths
            .iter()
            .map(|path| load_cubemap_array_srv(device, assets, path).ok())
            .collect()
    } else {
        let fast = assets.fast_sqpack();
        let tasks: Vec<_> = paths
            .iter()
            .map(|path| {
                let dev = device.clone();
                let fast_ref = Arc::clone(&fast);
                let path = path.clone();
                move |pool: &mut SqPackReaderPool| -> Result<CubeViews> {
                    let norm = crate::assets::normalize_path(&path);
                    let bytes = fast_ref
                        .read_with_pool(&norm, pool)
                        .with_context(|| format!("Reading cubemap TEX {path}"))?;
                    create_cubemap_views_from_bytes(&dev, &path, &bytes)
                }
            })
            .collect();
        global_worker_pool()
            .run_all(tasks)
            .into_iter()
            .map(Result::ok)
            .collect()
    };
    let missing = loaded.iter().filter(|views| views.is_none()).count();
    if missing > 0 {
        tracing::warn!(target: "mirage_prism::renderer::d3d11",
            missing, total = paths.len(), "Scene cubemaps could not be loaded");
    }
    assemble_cube_views_with_cs(device, ctx, assets, linear_clamp, loaded, cached_copy_cs)
}

#[cfg(test)]
pub(super) fn assemble_cube_views(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    loaded: Vec<Option<CubeViews>>,
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    assemble_cube_views_with_cs(device, ctx, assets, linear_clamp, loaded, None)
}

pub(super) fn assemble_cube_views_with_cs(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    loaded: Vec<Option<CubeViews>>,
    cached_copy_cs: Option<&ID3D11ComputeShader>,
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    EnvSlicePlan,
)> {
    let first_index = loaded.iter().position(Option::is_some);
    let plan = EnvSlicePlan::from_loaded(loaded.iter().map(Option::is_some));
    let path_count = loaded.len();
    let mut valid = loaded.into_iter().flatten();
    let Some((primary_array, primary_cube)) = valid.next() else {
        let (array, cube) = create_black_cube_array_srv(device)?;
        return Ok((array, cube, plan));
    };
    let mut cubes = vec![primary_cube.clone()];
    cubes.extend(valid.map(|(_, cube)| cube));
    // Retail `sub_1404596D0` always runs `CopyEnvLocation.shcd` into the 128x128 8-mip
    // RGBA16F TextureCubeArray whenever `cube_count >= 1` (including single-probe zones).
    match pack_cube_array(device, ctx, assets, linear_clamp, &cubes, cached_copy_cs) {
        Ok(array) => Ok((array, primary_cube, plan)),
        Err(err) => {
            tracing::warn!(target: "mirage_prism::renderer::d3d11",
                error_kind = crate::diag::classify_core_error(&err), "Using primary cubemap after array failure");
            let primary_plan =
                EnvSlicePlan::from_loaded((0..path_count).map(|i| Some(i) == first_index));
            Ok((primary_array, primary_cube, primary_plan))
        }
    }
}

fn pack_cube_array(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    cube_srvs: &[ID3D11ShaderResourceView],
    cached_copy_cs: Option<&ID3D11ComputeShader>,
) -> Result<ID3D11ShaderResourceView> {
    let owned_cs: ID3D11ComputeShader;
    let cs = if let Some(cached) = cached_copy_cs {
        cached
    } else {
        let shcd_bytes = assets
            .read_bytes("shader/sm5/compute/CopyEnvLocation.shcd")
            .context("Missing shader/sm5/compute/CopyEnvLocation.shcd")?;
        let prog = ShcdProgram::parse("shader/sm5/compute/CopyEnvLocation.shcd", &shcd_bytes)?;
        let mut compiled: Option<ID3D11ComputeShader> = None;
        // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot owns the returned COM reference.
        unsafe {
            device.CreateComputeShader(&prog.bytecode, None, Some(&mut compiled))?;
        }
        owned_cs = compiled
            .ok_or_else(|| anyhow!("CreateComputeShader (CopyEnvLocation) returned null"))?;
        &owned_cs
    };

    const CUBE_SIZE: u32 = 128;
    const MIP_LEVELS: u32 = 8;
    let cube_count = cube_srvs.len() as u32;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: CUBE_SIZE,
        Height: CUBE_SIZE,
        MipLevels: MIP_LEVELS,
        ArraySize: 6 * cube_count,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
    };
    let mut array_tex: Option<ID3D11Texture2D> = None;
    // SAFETY: The device borrows the local texture descriptor and initializes the output slot before any views are created.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut array_tex))?;
    }
    let array_tex = array_tex.ok_or_else(|| anyhow!("CreateTexture2D (multi cube array) null"))?;
    let cb_param = create_dynamic_cb(device, 16)?;

    let empty_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
    let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
    for mip in 0..MIP_LEVELS {
        let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2DARRAY,
            ..Default::default()
        };
        uav_desc.Anonymous.Texture2DArray.MipSlice = mip;
        uav_desc.Anonymous.Texture2DArray.FirstArraySlice = 0;
        uav_desc.Anonymous.Texture2DArray.ArraySize = 6 * cube_count;
        let mut uav = None;
        // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
        unsafe {
            device.CreateUnorderedAccessView(&array_tex, Some(&uav_desc), Some(&mut uav))?;
        }
        let uav = uav.ok_or_else(|| anyhow!("CreateUnorderedAccessView (CopyEnvLocation) null"))?;
        // SAFETY: The single UAV argument matches the explicit view count of one and lives for the binding call.
        unsafe {
            ctx.CSSetUnorderedAccessViews(2, 1, Some(&Some(uav)), None);
        }
        for (ci, src_cube) in cube_srvs.iter().enumerate() {
            let params: [u32; 4] = [(ci as u32) * 6, 0, 6, mip];
            update_dynamic_buffer(ctx, &cb_param, bytemuck::cast_slice(&params))?;
            // SAFETY: The SRV and UAV binding arrays stay live for each call; the output views belong to the dispatch device.
            unsafe {
                ctx.CSSetShader(cs, None);
                ctx.CSSetConstantBuffers(0, Some(&[Some(cb_param.clone())]));
                ctx.CSSetSamplers(0, Some(&[Some(linear_clamp.clone())]));
                ctx.CSSetShaderResources(0, Some(&[Some(src_cube.clone())]));
                ctx.Dispatch(6, 1, 1);
                ctx.CSSetShaderResources(0, Some(&empty_srv));
            }
        }
        // SAFETY: The single UAV argument matches the explicit view count of one and lives for the binding call.
        unsafe {
            ctx.CSSetUnorderedAccessViews(2, 1, Some(empty_uav.as_ptr()), None);
        }
    }
    // SAFETY: The context accepts a null shader to release the prior compute-stage binding.
    unsafe {
        ctx.CSSetShader(None, None);
    }

    let mut arr_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    arr_srv_desc.Anonymous.TextureCubeArray.MipLevels = MIP_LEVELS;
    arr_srv_desc.Anonymous.TextureCubeArray.NumCubes = cube_count;
    let mut array_srv = None;
    // SAFETY: The source texture belongs to this device and stays alive throughout view creation.
    unsafe {
        device.CreateShaderResourceView(&array_tex, Some(&arr_srv_desc), Some(&mut array_srv))?;
    }

    array_srv.ok_or_else(|| anyhow!("CreateShaderResourceView (multi cube array) null"))
}
