use super::*;
use crate::renderer::d3d_helpers::create_simple_sampler;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

fn colored_cube(device: &ID3D11Device, rgba: [f32; 4]) -> Result<CubeViews> {
    let pixel = rgba.map(|c| half::f16::from_f32(c).to_bits());
    let init = [D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: 8,
        SysMemSlicePitch: 8,
    }; 6];
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 6,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    let mut array_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
        ..Default::default()
    };
    array_desc.Anonymous.TextureCubeArray.MipLevels = 1;
    array_desc.Anonymous.TextureCubeArray.NumCubes = 1;
    let mut cube_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURECUBE,
        ..Default::default()
    };
    cube_desc.Anonymous.TextureCube.MipLevels = 1;
    let (mut array, mut cube) = (None, None);
    // SAFETY: all six complete face subresources and both initialized descriptors live across the calls.
    unsafe {
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut texture))?;
        let texture = texture.unwrap();
        device.CreateShaderResourceView(&texture, Some(&array_desc), Some(&mut array))?;
        device.CreateShaderResourceView(&texture, Some(&cube_desc), Some(&mut cube))?;
    }
    Ok((array.unwrap(), cube.unwrap()))
}

fn read_face_center(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    srv: &ID3D11ShaderResourceView,
    physical: u32,
) -> Result<[f32; 4]> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: both views under test are backed by a retained 2D cube texture.
    let src: ID3D11Texture2D = unsafe {
        let src: ID3D11Texture2D = srv.GetResource()?.cast()?;
        src.GetDesc(&mut desc);
        src
    };
    assert_eq!(desc.Format, DXGI_FORMAT_R16G16B16A16_FLOAT);
    assert!(physical * 6 < desc.ArraySize);
    let stage_desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let x = desc.Width / 2;
    let y = desc.Height / 2;
    let pixel = D3D11_BOX {
        left: x,
        right: x + 1,
        top: y,
        bottom: y + 1,
        front: 0,
        back: 1,
    };
    let mut stage = None;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the source box is one texel on face +X; Map exposes eight bytes until Unmap.
    unsafe {
        device.CreateTexture2D(&stage_desc, None, Some(&mut stage))?;
        let stage = stage.unwrap();
        ctx.CopySubresourceRegion(
            &stage,
            0,
            0,
            0,
            0,
            &src,
            physical * 6 * desc.MipLevels,
            Some(&pixel),
        );
        ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let bits = mapped.pData.cast::<[u16; 4]>().read_unaligned();
        ctx.Unmap(&stage, 0);
        Ok(bits.map(|c| half::f16::from_bits(c).to_f32()))
    }
}

#[test]
fn env_slices_load_real_probe_in_either_order_and_sample_mixed_array() -> Result<()> {
    let (mut dev, mut ctx) = (None, None);
    // SAFETY: all requested feature levels and output slots live throughout device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
    }
    let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
    let sampler = create_simple_sampler(
        &dev,
        D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        D3D11_TEXTURE_ADDRESS_CLAMP,
        f32::MAX,
    )?;
    let mut assets = GameAssets::open(crate::tests::core_fixtures::game_dir())?;
    let real = "bg/ffxiv/hou_xx/ind/h1i3/level/envl/evl10854176.tex".to_owned();
    let missing = "missing/reflection-fixture.tex".to_owned();
    for paths in [[missing.clone(), real.clone()], [real, missing]] {
        let (array, cube, plan) =
            load_multi_cubemap_array_srv(&dev, &ctx, &mut assets, &sampler, &paths)?;
        assert!(plan.has_cubemap());
        assert_eq!((plan.physical(0), plan.physical(1)), (0, 0));
        // SAFETY: the packed array SRV wraps the 128x128 8-mip RGBA16F CopyEnvLocation target,
        // while `cube` retains the original 256x256 BC7 primary probe.
        unsafe {
            let texture: ID3D11Texture2D = array.GetResource()?.cast()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            assert_eq!(
                (
                    desc.Width,
                    desc.Height,
                    desc.MipLevels,
                    desc.ArraySize,
                    desc.Format
                ),
                (128, 128, 8, 6, DXGI_FORMAT_R16G16B16A16_FLOAT)
            );
            let second: ID3D11Texture2D = cube.GetResource()?.cast()?;
            let mut cube_desc = D3D11_TEXTURE2D_DESC::default();
            second.GetDesc(&mut cube_desc);
            assert_eq!(
                (
                    cube_desc.Width,
                    cube_desc.Height,
                    cube_desc.ArraySize,
                    cube_desc.Format
                ),
                (256, 256, 6, DXGI_FORMAT_BC7_UNORM)
            );
        }
    }
    let red = [1., 0., 0., 1.];
    let blue = [0., 0., 1., 1.];
    let loaded = vec![
        Some(colored_cube(&dev, red)?),
        None,
        Some(colored_cube(&dev, blue)?),
    ];
    let (array, primary, plan) = assemble_cube_views(&dev, &ctx, &mut assets, &sampler, loaded)?;
    assert_eq!(plan.physical(2), 1);
    assert_eq!(
        &read_face_center(&dev, &ctx, &array, plan.physical(2))?[..3],
        &blue[..3]
    );
    assert_eq!(
        &read_face_center(&dev, &ctx, &array, plan.physical(1))?[..3],
        &red[..3]
    );
    assert_eq!(&read_face_center(&dev, &ctx, &primary, 0)?[..3], &red[..3]);
    Ok(())
}
