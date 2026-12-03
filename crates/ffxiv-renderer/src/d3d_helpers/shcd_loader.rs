use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11ComputeShader, ID3D11Device, ID3D11GeometryShader, ID3D11PixelShader, ID3D11VertexShader,
};

use crate::assets::shcd::ShcdProgram;
use crate::assets::{FastSqPack, GameAssets, SqPackReaderPool};
use crate::renderer::shaders::compile_hlsl;

pub(crate) fn create_vs_from_bc(
    device: &ID3D11Device,
    bc: &[u8],
    label: &str,
) -> Result<ID3D11VertexShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot receives the owned COM reference.
    unsafe {
        device
            .CreateVertexShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreateVertexShader failed for {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreateVertexShader returned null for {label}"))
}

pub(crate) fn create_gs_from_bc(
    device: &ID3D11Device,
    bc: &[u8],
    label: &str,
) -> Result<ID3D11GeometryShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot receives the owned COM reference.
    unsafe {
        device
            .CreateGeometryShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreateGeometryShader failed for {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreateGeometryShader returned null for {label}"))
}

pub(crate) fn create_ps_from_bc(
    device: &ID3D11Device,
    bc: &[u8],
    label: &str,
) -> Result<ID3D11PixelShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot receives the owned COM reference.
    unsafe {
        device
            .CreatePixelShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreatePixelShader failed for {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreatePixelShader returned null for {label}"))
}

pub(crate) fn create_cs_from_bc(
    device: &ID3D11Device,
    bc: &[u8],
    label: &str,
) -> Result<ID3D11ComputeShader> {
    let mut sh = None;
    // SAFETY: The device reads the borrowed shader bytecode during creation; the output slot receives the owned COM reference.
    unsafe {
        device
            .CreateComputeShader(bc, None, Some(&mut sh))
            .with_context(|| format!("CreateComputeShader failed for {label}"))?;
    }
    sh.ok_or_else(|| anyhow!("CreateComputeShader returned null for {label}"))
}

pub(crate) fn load_shcd_vs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11VertexShader> {
    let (vs, _) = load_shcd_vs_with_bc(device, assets, path)?;
    Ok(vs)
}

pub(crate) fn load_shcd_vs_with_bc(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<(ID3D11VertexShader, Vec<u8>)> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading ShCd VS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let vs = create_vs_from_bc(device, &prog.bytecode, path)?;
    Ok((vs, prog.bytecode))
}

pub(crate) fn load_shcd_ps(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading ShCd PS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_ps_from_bc(device, &prog.bytecode, path)
}

pub(crate) fn load_shcd_cs(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    path: &str,
) -> Result<ID3D11ComputeShader> {
    let bytes = assets
        .read_bytes(path)
        .with_context(|| format!("Reading ShCd CS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_cs_from_bc(device, &prog.bytecode, path)
}

pub(crate) fn load_shcd_vs_fast(
    device: &ID3D11Device,
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
) -> Result<(ID3D11VertexShader, Vec<u8>)> {
    let bytes = fast
        .read_with_pool(path, pool)
        .with_context(|| format!("Reading ShCd VS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    let vs = create_vs_from_bc(device, &prog.bytecode, path)?;
    Ok((vs, prog.bytecode))
}

pub(crate) fn load_shcd_ps_fast(
    device: &ID3D11Device,
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
) -> Result<ID3D11PixelShader> {
    let bytes = fast
        .read_with_pool(path, pool)
        .with_context(|| format!("Reading ShCd PS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_ps_from_bc(device, &prog.bytecode, path)
}

pub(crate) fn load_shcd_cs_fast(
    device: &ID3D11Device,
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    path: &str,
) -> Result<ID3D11ComputeShader> {
    let bytes = fast
        .read_with_pool(path, pool)
        .with_context(|| format!("Reading ShCd CS {path}"))?;
    let prog = ShcdProgram::parse(path, &bytes)?;
    create_cs_from_bc(device, &prog.bytecode, path)
}

pub(crate) fn compile_vs(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11VertexShader> {
    let bc = compile_hlsl(src, entry, "vs_5_0")?;
    create_vs_from_bc(device, &bc, entry)
}

pub(crate) fn compile_ps(
    device: &ID3D11Device,
    src: &str,
    entry: &str,
) -> Result<ID3D11PixelShader> {
    let bc = compile_hlsl(src, entry, "ps_5_0")?;
    create_ps_from_bc(device, &bc, entry)
}
