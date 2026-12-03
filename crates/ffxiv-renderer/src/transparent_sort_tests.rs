use super::*;
use anyhow::Result;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};

use crate::renderer::d3d_helpers::{
    RasterizerDescSpec, create_alpha_blend_state_hdr, create_dynamic_cb, create_rasterizer_state,
    create_rt_target, update_dynamic_buffer,
};
use crate::renderer::shaders::compile_hlsl;

fn panels(view: Mat4) -> Vec<VisibleInstance> {
    [(0, 0, -2.0), (0, 1, -10.0), (1, 0, -5.0)]
        .map(|(batch, instance, z)| VisibleInstance::new(batch, instance, Vec3::Z * z, view))
        .to_vec()
}

impl crate::tests::logic::core_regressions::TransparentOrder {
    pub(crate) fn transparent_runs_follow_view_depth_and_ties() {
        for (view, expected) in [
            (Mat4::IDENTITY, [(0, 1), (1, 0), (0, 0)]),
            (
                Mat4::from_rotation_y(std::f32::consts::PI),
                [(0, 0), (1, 0), (0, 1)],
            ),
        ] {
            let mut visible = panels(view);
            sort_back_to_front(&mut visible);
            let actual: Vec<_> = visible
                .iter()
                .map(|v| (v.batch_idx, v.instance_idx))
                .collect();
            assert_eq!(actual, expected);
            assert_eq!(consecutive_batches(&visible).count(), 3);
        }

        // Same projected depth, including an off-axis item farther away in Euclidean distance.
        let mut ties = [(1, 0, 0.), (0, 1, 20.), (0, 0, 0.)]
            .map(|(b, i, x)| VisibleInstance::new(b, i, Vec3::new(x, 0., -3.), Mat4::IDENTITY));
        sort_back_to_front(&mut ties);
        assert_eq!(
            ties.map(|v| (v.batch_idx, v.instance_idx)),
            [(0, 0), (0, 1), (1, 0)]
        );

        let mut same_batch: Vec<_> = (0..34)
            .map(|i| VisibleInstance::new(0, i, Vec3::NEG_Z * i as f32, Mat4::IDENTITY))
            .collect();
        sort_back_to_front(&mut same_batch);
        let mut chunks =
            consecutive_batches(&same_batch).flat_map(|run| run.chunks(MAX_INSTANCES_PER_DRAW));
        let first = chunks.next().unwrap();
        assert_eq!(
            (first.len(), first[0].instance_idx, first[32].instance_idx),
            (33, 33, 1)
        );
        assert_eq!(chunks.next().unwrap()[0].instance_idx, 0);
        assert!(chunks.next().is_none());
    }
}

const PANELS: &str = r"
float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p * float2(2, -2) + float2(-1, 1), 0.5, 1);
}
cbuffer Tint : register(b0) { float4 color; };
float4 ps() : SV_Target { return color; }
";

#[test]
fn transparent_panels_blend_in_global_order_on_d3d11() -> Result<()> {
    let (mut device, mut ctx) = (None, None);
    // SAFETY: the feature level and both output slots live throughout device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
    }
    let (device, ctx) = (device.unwrap(), ctx.unwrap());
    let (target, rtv, _) = create_rt_target(&device, 1, 1, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
    let blend = create_alpha_blend_state_hdr(&device)?;
    let raster = create_rasterizer_state(
        &device,
        RasterizerDescSpec {
            fill: D3D11_FILL_SOLID,
            cull: D3D11_CULL_NONE,
            front_ccw: false,
            scissor: false,
            depth_bias: 0,
            depth_bias_clamp: 0.,
            slope_bias: 0.,
        },
    )?;
    let tint = create_dynamic_cb(&device, 16)?;
    let vs_code = compile_hlsl(PANELS, "vs", "vs_5_0")?;
    let ps_code = compile_hlsl(PANELS, "ps", "ps_5_0")?;
    let (mut vs, mut ps) = (None, None);
    // SAFETY: compiled shaders and the single-pixel RTV belong to the same live device.
    unsafe {
        device.CreateVertexShader(&vs_code, None, Some(&mut vs))?;
        device.CreatePixelShader(&ps_code, None, Some(&mut ps))?;
        ctx.VSSetShader(vs.as_ref(), None);
        ctx.PSSetShader(ps.as_ref(), None);
        ctx.PSSetConstantBuffers(0, Some(&[Some(tint.clone())]));
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.RSSetState(&raster);
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            Width: 1.,
            Height: 1.,
            MaxDepth: 1.,
            ..Default::default()
        }]));
        ctx.OMSetBlendState(&blend, None, u32::MAX);
        ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        ctx.ClearRenderTargetView(&rtv, &[0.; 4]);
    }
    let mut visible = panels(Mat4::IDENTITY);
    sort_back_to_front(&mut visible);
    for run in consecutive_batches(&visible) {
        let rgb = if run[0].batch_idx == 0 {
            [1f32, 0., 0., 0.5]
        } else {
            [0., 0., 1., 0.5]
        };
        update_dynamic_buffer(&ctx, &tint, bytemuck::cast_slice(&rgb))?;
        for chunk in run.chunks(MAX_INSTANCES_PER_DRAW) {
            // SAFETY: the procedural VS needs only three vertex IDs; this run uses one bound tint.
            unsafe { ctx.DrawInstanced(3, chunk.len() as u32, 0, 0) };
        }
    }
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
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut stage = None;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the matching 1x1 staging resource is mapped for read; copy eight bytes before Unmap.
    let pixel = unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut stage))?;
        let stage = stage.unwrap();
        ctx.OMSetRenderTargets(None, None);
        ctx.CopyResource(&stage, &target);
        ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let pixel = mapped.pData.cast::<[u16; 4]>().read_unaligned();
        ctx.Unmap(&stage, 0);
        pixel.map(|component| half::f16::from_bits(component).to_f32())
    };
    assert_eq!(&pixel[..3], &[0.625, 0., 0.25]);
    Ok(())
}
