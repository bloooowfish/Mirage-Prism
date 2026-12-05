mod env_slices;
mod gc;
mod material_build;
mod material_select;
mod prefetch;
mod scene_prefetch;
mod slots;
mod textures;

pub use env_slices::EnvSlicePlan;
pub use material_build::GpuMaterial;
pub(crate) use scene_prefetch::PrefetchedSceneAssets;
pub use scene_prefetch::SceneAssetPrefetch;
pub use slots::{CbRole, MaterialPassBinding, SysTexRole, VsSrvRole};
pub(crate) use textures::load_multi_cubemap_array_srv_with_cs;
#[cfg(test)]
pub use textures::{BLUE_NOISE_PATHS, SYSTEM_TEXTURE_PATHS};
pub use textures::{
    SystemTextures, create_1x1_bgra_srv, create_2d_srv, create_aniso_sampler,
    create_immutable_buffer, load_cubemap_array_srv,
};

use std::collections::HashMap;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, ID3D11Buffer, ID3D11Device,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};

use crate::assets::GameAssets;
use crate::assets::mdl::{RawMdl, RawMesh};
use crate::assets::mtrl::MtrlFile;

pub struct GpuModel {
    pub vb: ID3D11Buffer,
    pub ib: ID3D11Buffer,
    pub meshes: Vec<RawMesh>,
}

pub struct GpuCache {
    pub models: HashMap<String, GpuModel>,
    pub materials: HashMap<(String, bool, bool), Option<GpuMaterial>>,
    pub textures: HashMap<String, ID3D11ShaderResourceView>,
    pub samplers: HashMap<(u8, u8), ID3D11SamplerState>,
    pub max_anisotropy: u32,
    pub white_srv: ID3D11ShaderResourceView,
    pub flat_normal_srv: ID3D11ShaderResourceView,
    pub mid_spec_srv: ID3D11ShaderResourceView,
    pub default_wrap_sampler: ID3D11SamplerState,
    pub total_tex_bytes: usize,
    pub skipped_materials: Vec<String>,
    texture_fallbacks: TextureFallbacks,
    prefetched_mtrls: HashMap<String, MtrlFile>,
    /// Texture bytes from a [`SceneAssetPrefetch`], consumed by `prefetch_textures`.
    staged_texture_bytes: HashMap<String, Vec<u8>>,
    /// Load statistics of ShPks adopted from a [`SceneAssetPrefetch`] (reported with the batch).
    adopted_shpk_stats: Vec<(String, (u64, f64, f64))>,
    /// Apricot (VFX) ShPks parsed by a [`SceneAssetPrefetch`], taken by `VfxRenderer::new`.
    prefetched_apricot: HashMap<String, crate::assets::shpk::ShpkPackage>,
    use_gen: u64,
    model_last_used: HashMap<String, u64>,
    material_last_used: HashMap<(String, bool, bool), u64>,
    texture_meta: HashMap<String, (usize, u64)>,
}

#[derive(Default)]
struct TextureFallbacks {
    missing: usize,
    unsupported: usize,
    truncated: usize,
}

impl TextureFallbacks {
    fn record(counter: &mut usize, reason: &'static str, format: Option<u32>) {
        *counter = counter.saturating_add(1);
        if counter.is_power_of_two() {
            tracing::warn!(target: "mirage_prism::renderer::d3d11", error_kind = reason,
                count = *counter, format, "Using fallback texture");
        }
    }

    fn missing(&mut self) {
        Self::record(&mut self.missing, "missing_texture", None);
    }

    fn unsupported(&mut self, format: u32) {
        Self::record(
            &mut self.unsupported,
            "unsupported_texture_format",
            Some(format),
        );
    }

    fn truncated(&mut self) {
        Self::record(&mut self.truncated, "truncated_texture", None);
    }
}

pub(super) fn create_gpu_model_from_raw(
    device: &ID3D11Device,
    lod0_vb: &[u8],
    lod0_ib: &[u8],
    meshes: Vec<RawMesh>,
) -> Result<GpuModel> {
    let vb_bytes = if lod0_vb.is_empty() {
        &[0u8; 16][..]
    } else {
        lod0_vb
    };
    let ib_bytes = if lod0_ib.is_empty() {
        &[0u8; 16][..]
    } else {
        lod0_ib
    };
    let vb = create_immutable_buffer(device, vb_bytes, D3D11_BIND_VERTEX_BUFFER.0 as u32, 0, 0)?;
    let ib = create_immutable_buffer(device, ib_bytes, D3D11_BIND_INDEX_BUFFER.0 as u32, 0, 0)?;
    Ok(GpuModel { vb, ib, meshes })
}

pub(super) fn create_gpu_model_from_bytes(
    device: &ID3D11Device,
    mdl_path: &str,
    bytes: &[u8],
) -> Result<GpuModel> {
    let raw = RawMdl::parse(bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
    create_gpu_model_from_raw(device, &raw.lod0_vb, &raw.lod0_ib, raw.meshes)
}

impl GpuCache {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        // Flat tangent-space/world-neutral normal: BGRA [255, 128, 128, 255] = RGBA (0.5, 0.5, 1.0, 1.0)
        let flat_normal_srv = create_1x1_bgra_srv(device, [255, 128, 128, 255])?;
        let mid_spec_srv = create_1x1_bgra_srv(device, [128, 128, 128, 255])?;
        let max_anisotropy = 16;
        let default_wrap_sampler = create_aniso_sampler(device, 0, 0, max_anisotropy)?;

        let mut samplers = HashMap::new();
        samplers.insert((0, 0), default_wrap_sampler.clone());

        Ok(Self {
            models: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            samplers,
            max_anisotropy,
            white_srv,
            flat_normal_srv,
            mid_spec_srv,
            default_wrap_sampler,
            total_tex_bytes: 0,
            skipped_materials: Vec::new(),
            texture_fallbacks: TextureFallbacks::default(),
            prefetched_mtrls: HashMap::new(),
            staged_texture_bytes: HashMap::new(),
            adopted_shpk_stats: Vec::new(),
            prefetched_apricot: HashMap::new(),
            use_gen: 0,
            model_last_used: HashMap::new(),
            material_last_used: HashMap::new(),
            texture_meta: HashMap::new(),
        })
    }

    pub fn insert_procedural_model(
        &mut self,
        device: &ID3D11Device,
        mdl_path: &str,
        raw: &RawMdl,
    ) -> Result<()> {
        let generation = self.bump_gen();
        let model =
            create_gpu_model_from_raw(device, &raw.lod0_vb, &raw.lod0_ib, raw.meshes.clone())?;
        self.models.insert(mdl_path.to_string(), model);
        self.model_last_used
            .insert(mdl_path.to_string(), generation);
        Ok(())
    }

    pub fn get_or_load_model(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        mdl_path: &str,
    ) -> Result<&GpuModel> {
        let generation = self.bump_gen();
        if !self.models.contains_key(mdl_path) {
            let bytes = assets
                .read_uncached(mdl_path)
                .with_context(|| format!("Reading MDL {mdl_path}"))?;
            let model = create_gpu_model_from_bytes(device, mdl_path, &bytes)?;
            self.models.insert(mdl_path.to_string(), model);
        }
        self.model_last_used
            .insert(mdl_path.to_string(), generation);
        Ok(self.models.get(mdl_path).unwrap())
    }
}
