use crate::renderer::camera::Camera;
use crate::renderer::culling::light_volume::{DepthSideMode, SpotVolume};
use crate::renderer::d3d_helpers::{
    create_dynamic_cb, create_frame_targets, create_local_light_depth_ds, create_local_light_ds,
    update_dynamic_buffer,
};
use crate::renderer::native_passes::build_unit_cone_mesh;
use crate::renderer::shaders::compile_hlsl;
use crate::renderer::states::RasterizerStates;
use anyhow::Result;
use glam::Vec3;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

const PIXEL_SHADER: &str = r"
cbuffer Geometry : register(b0) { float4 clip[96]; };
float4 vs(uint id : SV_VertexID) : SV_Position { return clip[id]; }
float4 ps() : SV_Target { return float4(1, 1, 1, 1); }
";

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut ctx) = (None, None);
    // SAFETY: The feature-level slice and output slots live throughout device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
    }
    Ok((device.unwrap(), ctx.unwrap()))
}

#[test]
fn spot_front_back_and_boundary_quad_cover_the_same_receiver_pixel_on_d3d11() -> Result<()> {
    let (device, ctx) = device()?;
    let raster = RasterizerStates::new(&device)?;
    let front = create_local_light_depth_ds(&device, D3D11_COMPARISON_GREATER_EQUAL)?;
    let back = create_local_light_depth_ds(&device, D3D11_COMPARISON_LESS_EQUAL)?;
    let quad = create_local_light_ds(&device)?;
    let targets = create_frame_targets(&device, None, 1, 1)?;
    let output = &targets.gbuf_rtv[0];
    // SAFETY: The retained color view owns its one-pixel B8G8R8A8 target.
    let color = unsafe { output.GetResource()? };
    let geometry = create_dynamic_cb(&device, 96 * 16)?;
    let vs_code = compile_hlsl(PIXEL_SHADER, "vs", "vs_5_0")?;
    let ps_code = compile_hlsl(PIXEL_SHADER, "ps", "ps_5_0")?;
    let (mut vs, mut ps, mut staging) = (None, None, None);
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
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    // SAFETY: The compiled programs, one-pixel viewport, CB and typed staging descriptor are valid.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        device.CreateVertexShader(&vs_code, None, Some(&mut vs))?;
        device.CreatePixelShader(&ps_code, None, Some(&mut ps))?;
        ctx.VSSetShader(vs.as_ref(), None);
        ctx.PSSetShader(ps.as_ref(), None);
        ctx.VSSetConstantBuffers(0, Some(&[Some(geometry.clone())]));
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            Width: 1.0,
            Height: 1.0,
            MaxDepth: 1.0,
            ..Default::default()
        }]));
    }
    let stage = staging.unwrap();
    let cone = SpotVolume::new(Vec3::ZERO, Vec3::Z, 5.0, 60.0, 10.0).unwrap();
    let (verts, indices) = build_unit_cone_mesh();
    let receiver = Vec3::new(0.2, 0.1, 3.0);
    for (eye_z, expected) in [
        (-2.0, DepthSideMode::Front),
        (1.5, DepthSideMode::Back),
        (0.0, DepthSideMode::Quad),
    ] {
        let camera = Camera::look_at(Vec3::new(0.12, 0.05, eye_z), receiver);
        let side = cone.depth_side(camera.pos, camera.near * 3.0 + 0.15, camera.far);
        assert_eq!(side, expected);
        let vp = camera.projection_matrix(1.0) * camera.view_matrix();
        let depth = vp.project_point3(receiver).z;
        for mode in [DepthSideMode::Quad, side] {
            let mut clip = [[0.0f32; 4]; 96];
            let (count, rs, ds) = if mode == DepthSideMode::Quad {
                clip[..3].copy_from_slice(&[
                    [-1.0, -1.0, 0.9999, 1.0],
                    [3.0, -1.0, 0.9999, 1.0],
                    [-1.0, 3.0, 0.9999, 1.0],
                ]);
                (3, &raster.cull_back, &quad)
            } else {
                for (out, &i) in clip.iter_mut().zip(&indices) {
                    *out = (vp * cone.world * Vec3::from(verts[i as usize]).extend(1.0)).to_array();
                }
                if mode == DepthSideMode::Front {
                    (indices.len() as u32, &raster.cull_back, &front)
                } else {
                    (indices.len() as u32, &raster.cull_front, &back)
                }
            };
            update_dynamic_buffer(&ctx, &geometry, bytemuck::cast_slice(&clip))?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: The 1x1 color and D24S8 views are compatible. Draw only reads uploaded
            // vertices; the four mapped bytes are copied before unmapping the staging texture.
            let pixel = unsafe {
                ctx.RSSetState(rs);
                ctx.OMSetDepthStencilState(ds, 0);
                ctx.OMSetRenderTargets(Some(&[Some(output.clone())]), Some(&targets.depth_dsv));
                ctx.ClearDepthStencilView(
                    &targets.depth_dsv,
                    (D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL).0,
                    depth,
                    0x10,
                );
                ctx.ClearRenderTargetView(output, &[0.0; 4]);
                ctx.Draw(count, 0);
                ctx.OMSetRenderTargets(None, None);
                ctx.CopyResource(&stage, &color);
                ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let pixel = mapped.pData.cast::<[u8; 4]>().read_unaligned();
                ctx.Unmap(&stage, 0);
                pixel
            };
            assert_eq!(pixel, [255; 4], "{mode:?} at z={eye_z} lost the receiver");
        }
    }
    Ok(())
}
