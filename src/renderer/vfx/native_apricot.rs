use anyhow::{Context, Result, anyhow};
use half::f16;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_IMMUTABLE, ID3D11Device, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

use crate::assets::GameAssets;
use crate::assets::shpk::ShpkPackage;
use crate::renderer::d3d_helpers::{create_rt_target, dxbc_ps_output_count};

pub const APRICOT_SHPK_PATHS: [&str; 4] = [
    "shader/sm5/shpk/apricot_powder.shpk",
    "shader/sm5/shpk/apricot_shape.shpk",
    "shader/sm5/shpk/apricot_model.shpk",
    "shader/sm5/shpk/apricot_lightmodel.shpk",
];

// Retail `apricot_*.shpk` pass & scene key constants (x64 & DXBC verified).
pub const APRICOT_PASS_0: u32 = 0xC5A5_389C;
#[allow(dead_code)]
pub const APRICOT_KEY_BLEND_ENC: u32 = 0xA19D_807E;
#[allow(dead_code)]
pub const APRICOT_VAL_BLEND_DEFAULT: u32 = 0xDA31_3F25;
#[allow(dead_code)]
pub const APRICOT_VAL_BLEND_PREMUL: u32 = 0x1321_587A;
#[allow(dead_code)]
pub const APRICOT_VAL_BLEND_MULT: u32 = 0x9B8D_F63B;
#[allow(dead_code)]
pub const APRICOT_KEY_LUMA_ALPHA: u32 = 0x2182_C4CC;
#[allow(dead_code)]
pub const APRICOT_VAL_LUMA_OFF: u32 = 0x6B6C_B989;
#[allow(dead_code)]
pub const APRICOT_VAL_LUMA_ON: u32 = 0x0933_F504;
#[allow(dead_code)]
pub const APRICOT_KEY_COLOR1_EN: u32 = 0x3045_0F85;
#[allow(dead_code)]
pub const APRICOT_VAL_COLOR1_ON: u32 = 0x2309_D835;
#[allow(dead_code)]
pub const APRICOT_KEY_SOFT_PARTICLE: u32 = 0x1F6F_0483;
#[allow(dead_code)]
pub const APRICOT_VAL_SOFT_ON: u32 = 0xCA45_570B;

pub const APRICOT_SAMPLER_TONEMAP: u32 = 0x5925_95B8;
pub const APRICOT_SAMPLER_DOF_LUT: u32 = 0x1DDF_1E70;

#[allow(dead_code)]
pub struct LoadedApricotPackage {
    pub path: &'static str,
    pub node_count: usize,
    pub vs_count: usize,
    pub ps_count: usize,
    pub default_vs: ID3D11VertexShader,
    pub default_ps: ID3D11PixelShader,
    pub ps_rt_count: u32,
    pub has_tonemap_sampler: bool,
    pub has_dof_lut_sampler: bool,
}

impl LoadedApricotPackage {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        path: &'static str,
    ) -> Result<Self> {
        let bytes = assets
            .read_bytes(path)
            .with_context(|| format!("missing retail Apricot shader package: {path}"))?;
        let pkg = ShpkPackage::parse(path, &bytes)?;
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
        unsafe {
            device
                .CreateVertexShader(&vs_prog.bytecode, None, Some(&mut default_vs))
                .with_context(|| format!("CreateVertexShader failed for {path}"))?;
            device
                .CreatePixelShader(&ps_prog.bytecode, None, Some(&mut default_ps))
                .with_context(|| format!("CreatePixelShader failed for {path}"))?;
        }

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

        Ok(Self {
            path,
            node_count: pkg.nodes.len(),
            vs_count: pkg.vertex_shaders.len(),
            ps_count: pkg.pixel_shaders.len(),
            default_vs: default_vs.ok_or_else(|| anyhow!("null VS for {path}"))?,
            default_ps: default_ps.ok_or_else(|| anyhow!("null PS for {path}"))?,
            ps_rt_count,
            has_tonemap_sampler,
            has_dof_lut_sampler,
        })
    }
}

#[allow(dead_code)]
pub struct NativeApricotShaders {
    pub packages: Vec<LoadedApricotPackage>,
    pub dof_mask_rtv: ID3D11RenderTargetView,
    pub dof_mask_srv: ID3D11ShaderResourceView,
    pub dof_lut_srv: ID3D11ShaderResourceView,
}

impl NativeApricotShaders {
    pub fn load(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut packages = Vec::with_capacity(APRICOT_SHPK_PATHS.len());
        for &path in &APRICOT_SHPK_PATHS {
            packages.push(LoadedApricotPackage::load(device, assets, path)?);
        }
        let (_, dof_mask_rtv, dof_mask_srv) =
            create_rt_target(device, width.max(1), height.max(1), DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let dof_lut_srv = create_identity_dof_lut(device)?;
        Ok(Self {
            packages,
            dof_mask_rtv,
            dof_mask_srv,
            dof_lut_srv,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        let (_, rtv, srv) =
            create_rt_target(device, width.max(1), height.max(1), DXGI_FORMAT_B8G8R8A8_UNORM)?;
        self.dof_mask_rtv = rtv;
        self.dof_mask_srv = srv;
        Ok(())
    }
}

fn create_identity_dof_lut(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let pixel: [u16; 4] = [
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(0.0).to_bits(),
        f16::from_f32(1.0).to_bits(),
    ];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: std::mem::size_of_val(&pixel) as u32,
        SysMemSlicePitch: 0,
    };
    let mut tex = None;
    let mut srv = None;
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex))?;
        let t = tex.ok_or_else(|| anyhow!("CreateTexture2D (dof_lut) returned null"))?;
        let mut sdesc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        sdesc.Anonymous.Texture2D.MipLevels = 1;
        device.CreateShaderResourceView(&t, Some(&sdesc), Some(&mut srv))?;
    }
    srv.ok_or_else(|| anyhow!("CreateShaderResourceView (dof_lut) returned null"))
}

/// Retail `g_ToneMapParameter` (`0x5384C172`): `[blend, blend, curve, hdr_scale]`.
#[allow(dead_code)]
pub fn pack_apricot_tonemap_param(tm_blend: f32, tm_curve: f32, hdr_scale: f32) -> [f32; 4] {
    [tm_blend, tm_blend, tm_curve, hdr_scale]
}

/// Retail `g_PS_InstanceExtraParameters` (`0xFCAC9DDA`, 32 bytes / 2 `float4`s).
#[allow(dead_code)]
pub fn pack_apricot_instance_extra(
    fresnel_axis_mod: f32,
    calc_color: f32,
    calc_alpha: f32,
    apply_tm: f32,
    blend_state_type: f32,
) -> [[f32; 4]; 2] {
    [
        [fresnel_axis_mod, calc_color, calc_alpha, apply_tm],
        [blend_state_type, 0.0, 0.0, 0.0],
    ]
}

/// Retail `g_PS_DofCocParam` (`0x5D9CEADA`): `[lutStartZ, invRange, 0, 0]`.
#[allow(dead_code)]
pub fn pack_apricot_dof_coc_param(lut_start_z: f32, inv_range: f32) -> [f32; 4] {
    [lut_start_z, inv_range, 0.0, 0.0]
}
