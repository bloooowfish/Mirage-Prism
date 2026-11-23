use super::*;
use std::path::PathBuf;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0, D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

#[test]
fn detail_arrays_preserve_all_retail_bc1_layers_and_mips() -> Result<()> {
    let (mut device, mut context) = (None, None);
    // SAFETY: Device creation receives valid feature-level and output storage.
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
            Some(&mut context),
        )?;
    }
    let (device, context) = (device.unwrap(), context.unwrap());
    let game = std::env::var_os("MIRAGE_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(crate::cli::DEFAULT_GAME_DIR));
    let mut assets = GameAssets::open(&game)?;
    for path in [DETAIL_NORMAL_PATH, DETAIL_COLOR_PATH] {
        let raw = assets.read_bytes(path)?;
        let view = load_detail_array(&device, &mut assets, path)?;
        let mut view_desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: The SRV retains its 2D array resource and both descriptors have valid output storage.
        let texture: ID3D11Texture2D = unsafe {
            view.GetDesc(&mut view_desc);
            let texture: ID3D11Texture2D = view.GetResource()?.cast()?;
            texture.GetDesc(&mut desc);
            texture
        };
        assert_eq!(view_desc.ViewDimension, D3D11_SRV_DIMENSION_TEXTURE2DARRAY);
        assert_eq!(
            (desc.Width, desc.Height, desc.ArraySize, desc.MipLevels),
            (256, 256, 32, 9)
        );
        assert_eq!(view_desc.Format, DXGI_FORMAT_BC1_UNORM);
        let stage_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..desc
        };
        let mut staging = None;
        // SAFETY: Source and destination have identical formats, dimensions and subresource counts.
        let staging = unsafe {
            device.CreateTexture2D(&stage_desc, None, Some(&mut staging))?;
            let staging = staging.unwrap();
            context.CopyResource(&staging, &texture);
            staging
        };
        for mip in 0..desc.MipLevels {
            let header_field = 28 + mip as usize * 4;
            let mip_offset =
                u32::from_le_bytes(raw[header_field..header_field + 4].try_into().unwrap())
                    as usize;
            let rows = (desc.Height >> mip).max(1).div_ceil(4) as usize;
            let row_bytes = (desc.Width >> mip).max(1).div_ceil(4) as usize * 8;
            for layer in 0..desc.ArraySize {
                let index = mip + layer * desc.MipLevels;
                let start = mip_offset + layer as usize * rows * row_bytes;
                let expected = &raw[start..start + rows * row_bytes];
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                // SAFETY: The staging copy contains every row. Each row is read before Unmap
                // using the pitch provided by D3D11, excluding any row padding.
                let matches = unsafe {
                    context.Map(&staging, index, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                    let bytes = mapped.pData.cast::<u8>();
                    let equal = expected
                        .chunks_exact(row_bytes)
                        .enumerate()
                        .all(|(row, want)| {
                            std::slice::from_raw_parts(
                                bytes.add(row * mapped.RowPitch as usize),
                                row_bytes,
                            ) == want
                        });
                    context.Unmap(&staging, index);
                    equal
                };
                assert!(matches, "{path} layer {layer} mip {mip}");
            }
        }
    }
    Ok(())
}
