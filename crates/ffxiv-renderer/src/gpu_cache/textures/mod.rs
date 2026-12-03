mod cubemap;
mod d3d_upload;
mod decode;

pub use cubemap::load_cubemap_array_srv;
#[cfg(test)]
pub(crate) use cubemap::load_multi_cubemap_array_srv;
pub(crate) use cubemap::load_multi_cubemap_array_srv_with_cs;
#[cfg(test)]
pub use cubemap::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
pub(super) use d3d_upload::create_2d_tex_from_bytes;
pub use d3d_upload::{
    SystemTextures, create_1x1_bgra_srv, create_2d_srv, create_aniso_sampler,
    create_immutable_buffer,
};
pub(super) use decode::Decoded2dTex;

#[cfg(test)]
use anyhow::Result;
#[cfg(test)]
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURECUBE, D3D11_SRV_DIMENSION_TEXTURECUBEARRAY,
};
#[cfg(test)]
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};

#[cfg(test)]
use crate::assets::GameAssets;
#[cfg(test)]
use cubemap::{CubeViews, assemble_cube_views};
#[cfg(test)]
use d3d_upload::{DETAIL_COLOR_PATH, DETAIL_NORMAL_PATH, load_detail_array};

#[cfg(test)]
#[path = "../reflection_tests.rs"]
mod reflection_tests;

#[cfg(test)]
#[path = "../detail_arrays_tests.rs"]
mod detail_arrays_tests;
