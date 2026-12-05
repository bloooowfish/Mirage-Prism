use anyhow::{Result, anyhow};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA,
    D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_SRC_COLOR,
    D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_ALWAYS,
    D3D11_COMPARISON_EQUAL, D3D11_COMPARISON_FUNC, D3D11_COMPARISON_GREATER_EQUAL,
    D3D11_COMPARISON_LESS, D3D11_COMPARISON_LESS_EQUAL, D3D11_COMPARISON_NEVER,
    D3D11_COMPARISON_NOT_EQUAL, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_MODE, D3D11_DEPTH_STENCIL_DESC,
    D3D11_DEPTH_STENCILOP_DESC, D3D11_DEPTH_WRITE_MASK, D3D11_DEPTH_WRITE_MASK_ALL,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_FILL_MODE, D3D11_FILTER,
    D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_STENCIL_OP_KEEP, D3D11_STENCIL_OP_REPLACE, D3D11_STENCIL_OP_ZERO,
    D3D11_TEXTURE_ADDRESS_BORDER, D3D11_TEXTURE_ADDRESS_MODE, D3D11_USAGE_DYNAMIC,
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
    ID3D11RasterizerState, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use crate::renderer::params::ScissorRect;

#[derive(Clone, Copy, Debug)]
pub struct RasterizerDescSpec {
    pub fill: D3D11_FILL_MODE,
    pub cull: D3D11_CULL_MODE,
    pub front_ccw: bool,
    pub scissor: bool,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_bias: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BlendSeparateSpec {
    pub enable: bool,
    pub src_blend: D3D11_BLEND,
    pub dest_blend: D3D11_BLEND,
    pub src_blend_alpha: D3D11_BLEND,
    pub dest_blend_alpha: D3D11_BLEND,
    pub write_mask: u8,
}

pub(crate) const fn scissor_to_rect(scissor: ScissorRect) -> RECT {
    RECT {
        left: scissor.left,
        top: scissor.top,
        right: scissor.right,
        bottom: scissor.bottom,
    }
}

pub(crate) fn unbind_ps_srvs(ctx: &ID3D11DeviceContext) {
    let empty: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
    // SAFETY: The resource-slot slice is valid for the duration of the context call.
    unsafe {
        ctx.PSSetShaderResources(0, Some(&empty));
    }
}

pub fn update_dynamic_buffer(
    ctx: &ID3D11DeviceContext,
    buf: &ID3D11Buffer,
    data: &[u8],
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    crate::renderer::profiler::note_dynamic_upload();
    // SAFETY: The caller packs at most the destination constant buffer size; the successful write mapping is separate from data and is unmapped after copying.
    unsafe {
        ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped.pData.cast::<u8>(), data.len());
        ctx.Unmap(buf, 0);
    }
    Ok(())
}

pub fn create_dynamic_cb(device: &ID3D11Device, byte_width: u32) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buf = None;
    // SAFETY: The descriptor and output slot are valid for buffer creation; no initial CPU data is requested.
    unsafe {
        device.CreateBuffer(&desc, None, Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (dynamic CB) returned null"))
}

pub(crate) fn create_shadow_cmp_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_COMPARISON_MIN_MAG_LINEAR_MIP_POINT,
        AddressU: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressV: D3D11_TEXTURE_ADDRESS_BORDER,
        AddressW: D3D11_TEXTURE_ADDRESS_BORDER,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_LESS_EQUAL,
        BorderColor: [1.0, 1.0, 1.0, 1.0],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut s = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut s))?;
    }
    Ok(s.unwrap())
}

pub(crate) fn create_simple_sampler(
    device: &ID3D11Device,
    filter: D3D11_FILTER,
    addr: D3D11_TEXTURE_ADDRESS_MODE,
    max_lod: f32,
) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: addr,
        AddressV: addr,
        AddressW: addr,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: max_lod,
    };
    let mut s = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateSamplerState(&desc, Some(&mut s))?;
    }
    Ok(s.unwrap())
}

pub fn create_rasterizer_state(
    device: &ID3D11Device,
    spec: RasterizerDescSpec,
) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: spec.fill,
        CullMode: spec.cull,
        FrontCounterClockwise: spec.front_ccw.into(),
        DepthBias: spec.depth_bias,
        DepthBiasClamp: spec.depth_bias_clamp,
        SlopeScaledDepthBias: spec.slope_bias,
        DepthClipEnable: true.into(),
        ScissorEnable: spec.scissor.into(),
        MultisampleEnable: false.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut r = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateRasterizerState(&desc, Some(&mut r))?;
    }
    Ok(r.unwrap())
}

pub(crate) fn create_blend_separate(
    device: &ID3D11Device,
    spec: BlendSeparateSpec,
) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: spec.enable.into(),
        SrcBlend: spec.src_blend,
        DestBlend: spec.dest_blend,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: spec.src_blend_alpha,
        DestBlendAlpha: spec.dest_blend_alpha,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: spec.write_mask,
    };
    let mut b = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateBlendState(&desc, Some(&mut b))?;
    }
    Ok(b.unwrap())
}

pub(crate) fn create_blend_state(
    device: &ID3D11Device,
    additive: bool,
) -> Result<ID3D11BlendState> {
    let dest = if additive {
        D3D11_BLEND_ONE
    } else {
        D3D11_BLEND_ZERO
    };
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: additive,
            src_blend: D3D11_BLEND_ONE,
            dest_blend: dest,
            src_blend_alpha: D3D11_BLEND_ONE,
            dest_blend_alpha: dest,
            write_mask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
    )
}

pub(crate) fn create_alpha_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: true,
            src_blend: D3D11_BLEND_SRC_ALPHA,
            dest_blend: D3D11_BLEND_INV_SRC_ALPHA,
            src_blend_alpha: D3D11_BLEND_ONE,
            dest_blend_alpha: D3D11_BLEND_INV_SRC_ALPHA,
            write_mask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
    )
}

/// Alpha blend for HDR composite (`hdr_rtv`) before Glare: preserves/attenuates the `.a` glare mask
/// (`SrcBlendAlpha = ZERO`, `DestBlendAlpha = INV_SRC_ALPHA`) instead of writing opacity into `.a`.
pub(crate) fn create_alpha_blend_state_hdr(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: true,
            src_blend: D3D11_BLEND_SRC_ALPHA,
            dest_blend: D3D11_BLEND_INV_SRC_ALPHA,
            src_blend_alpha: D3D11_BLEND_ZERO,
            dest_blend_alpha: D3D11_BLEND_INV_SRC_ALPHA,
            write_mask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
    )
}

/// Additive blend for HDR composite (`hdr_rtv`) before Glare: leaves the `.a` glare mask untouched
/// (`SrcBlendAlpha = ZERO`, `DestBlendAlpha = ONE`).
pub(crate) fn create_additive_blend_state_hdr(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: true,
            src_blend: D3D11_BLEND_ONE,
            dest_blend: D3D11_BLEND_ONE,
            src_blend_alpha: D3D11_BLEND_ZERO,
            dest_blend_alpha: D3D11_BLEND_ONE,
            write_mask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        },
    )
}

pub(crate) fn create_ssr_merge_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    create_blend_separate(
        device,
        BlendSeparateSpec {
            enable: true,
            src_blend: D3D11_BLEND_SRC_COLOR,
            dest_blend: D3D11_BLEND_ONE,
            src_blend_alpha: D3D11_BLEND_ZERO,
            dest_blend_alpha: D3D11_BLEND_ONE,
            write_mask: 0x7,
        },
    )
}

fn create_ds_state(
    device: &ID3D11Device,
    desc: &D3D11_DEPTH_STENCIL_DESC,
) -> Result<ID3D11DepthStencilState> {
    let mut ds = None;
    // SAFETY: The initialized state descriptor and mutable output slot remain live for the device call.
    unsafe {
        device.CreateDepthStencilState(desc, Some(&mut ds))?;
    }
    Ok(ds.unwrap())
}

fn default_stencil_op() -> D3D11_DEPTH_STENCILOP_DESC {
    D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    }
}

pub(crate) fn create_depth_read_only_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    create_reverse_depth_ds(device, D3D11_DEPTH_WRITE_MASK_ZERO)
}

pub(crate) fn create_reverse_depth_ds(
    device: &ID3D11Device,
    write_mask: D3D11_DEPTH_WRITE_MASK,
) -> Result<ID3D11DepthStencilState> {
    let op = default_stencil_op();
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: write_mask,
            DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
            StencilEnable: false.into(),
            StencilReadMask: 0,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_gbuffer_equal_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = default_stencil_op();
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_EQUAL,
            StencilEnable: false.into(),
            StencilReadMask: 0,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_local_light_depth_ds(
    device: &ID3D11Device,
    func: D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: func,
            StencilEnable: true.into(),
            StencilReadMask: 0xB8,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_gbuffer_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
            StencilEnable: true.into(),
            StencilReadMask: 0xFF,
            StencilWriteMask: 0xFF,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_disabled_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = default_stencil_op();
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: false.into(),
            StencilReadMask: 0,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_shadow_depth_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = default_stencil_op();
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
            StencilEnable: false.into(),
            StencilReadMask: 0,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_dir_light_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFunc: D3D11_COMPARISON_LESS_EQUAL,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_LESS,
            StencilEnable: true.into(),
            StencilReadMask: 0xB9,
            StencilWriteMask: 1,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_local_light_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: true.into(),
            StencilReadMask: 0xB8,
            StencilWriteMask: 0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

/// Retail `bg_composite` Pass 1 (`0x1402946F4`): `ReadMask = 0x90`, `NOT_EQUAL` Ref `0x00`
/// (BG `0x10` + Terrain `0x80`), `WriteMask = 0xF0`, `StencilPassOp = ZERO` to clear upper nibble.
pub(crate) fn create_composite_bg_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilPassOp: D3D11_STENCIL_OP_ZERO,
        StencilFunc: D3D11_COMPARISON_NOT_EQUAL,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: false.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D11_COMPARISON_ALWAYS,
            StencilEnable: true.into(),
            StencilReadMask: 0x90,
            StencilWriteMask: 0xF0,
            FrontFace: op,
            BackFace: op,
        },
    )
}

pub(crate) fn create_water_surface_ds(device: &ID3D11Device) -> Result<ID3D11DepthStencilState> {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilPassOp: D3D11_STENCIL_OP_REPLACE,
        ..default_stencil_op()
    };
    create_ds_state(
        device,
        &D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D11_COMPARISON_GREATER_EQUAL,
            StencilEnable: true.into(),
            StencilReadMask: 0xFF,
            StencilWriteMask: 0x40,
            FrontFace: op,
            BackFace: op,
        },
    )
}
