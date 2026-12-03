use std::collections::{HashMap, HashSet};

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};

use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind, parse_avfx};
use crate::assets::{GameAssets, SqPackLocation, normalize_path};
use crate::renderer::gpu_cache::{GpuCache, load_cubemap_array_srv};
use crate::renderer::vfx::prepare::upload_avfx_model;
use crate::renderer::vfx::{CachedAvfxGpu, VfxExtraTexSrvs};
use crate::scene::VfxInstance;

pub(super) type ReflectionCache = HashMap<String, Option<ID3D11ShaderResourceView>>;

pub(super) struct AssetInputs<'a> {
    pub(super) device: &'a ID3D11Device,
    pub(super) assets: &'a mut GameAssets,
    pub(super) gpu: &'a mut GpuCache,
    pub(super) white_srv: &'a ID3D11ShaderResourceView,
}

impl AssetInputs<'_> {
    pub(super) fn textures(
        &mut self,
        desc: &AvfxParticleDesc,
        tr_cube_cache: &mut ReflectionCache,
    ) -> Result<Option<(ID3D11ShaderResourceView, VfxExtraTexSrvs)>> {
        let device = self.device;
        let gpu = &mut *self.gpu;
        let assets = &mut *self.assets;
        let white_srv = self.white_srv;
        fn load_opt_2d(
            device: &ID3D11Device,
            gpu: &mut GpuCache,
            assets: &mut GameAssets,
            path: Option<&str>,
        ) -> Result<Option<ID3D11ShaderResourceView>> {
            match path {
                Some(p) if !p.is_empty() => Ok(Some(gpu.get_or_load_texture(device, assets, p)?)),
                _ => Ok(None),
            }
        }
        if !particle_needs_textures(desc) {
            return Ok(None);
        }
        let tex = &desc.textures;
        let primary = tex.primary_path();
        let tc1_srv = if primary.is_empty() {
            white_srv.clone()
        } else {
            gpu.get_or_load_texture(device, assets, primary)?
        };
        let tr_srv = match tex.tr_path() {
            Some(path) if !path.is_empty() => {
                if let Some(cached_tr) = tr_cube_cache.get(path) {
                    cached_tr.clone()
                } else {
                    let loaded = load_cubemap_array_srv(device, assets, path)
                        .ok()
                        .map(|(_, cube)| cube);
                    tr_cube_cache.insert(path.to_string(), loaded.clone());
                    loaded
                }
            }
            _ => None,
        };
        let extra = VfxExtraTexSrvs {
            tc2: load_opt_2d(device, gpu, assets, tex.tc2_path())?,
            tc3: load_opt_2d(device, gpu, assets, tex.tc3_path())?,
            tc4: load_opt_2d(device, gpu, assets, tex.tc4_path())?,
            td: load_opt_2d(device, gpu, assets, tex.td_path())?,
            tn: load_opt_2d(device, gpu, assets, tex.tn_path())?,
            tr: tr_srv,
            tp: load_opt_2d(device, gpu, assets, tex.tp_path())?,
        };
        Ok(Some((tc1_srv, extra)))
    }
}

pub(super) fn particle_needs_textures(desc: &AvfxParticleDesc) -> bool {
    let tex = &desc.textures;
    let has_geom = matches!(
        desc.kind,
        AvfxParticleKind::Polyline
            | AvfxParticleKind::Line
            | AvfxParticleKind::Laser
            | AvfxParticleKind::Disc
            | AvfxParticleKind::DecalRing { .. }
    );
    let has_any_extra = tex.tc[1..].iter().any(|slot| slot.binding.enabled)
        || tex.tn.binding.enabled
        || tex.tr.binding.enabled
        || tex.tp.binding.enabled
        || matches!(
            desc.kind,
            AvfxParticleKind::Model { is_light_model, .. }
                if desc.render.fresnel.fresnel_type != 0 || is_light_model
        );
    !tex.primary_path().is_empty() || tex.tc[0].binding.use_screen_copy || has_any_extra || has_geom
}

pub(super) fn prefetch_avfx_assets(
    device: &ID3D11Device,
    assets: &GameAssets,
    instances: &[VfxInstance],
) -> Result<HashMap<String, CachedAvfxGpu>> {
    let mut unique_paths: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for inst in instances {
        if seen.insert(inst.asset_path.as_str()) {
            unique_paths.push(inst.asset_path.clone());
        }
    }
    if unique_paths.is_empty() {
        return Ok(HashMap::new());
    }
    let fast = assets.fast_sqpack();
    let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique_paths
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let loc = fast.locate(&normalize_path(&p));
            (i, p, loc)
        })
        .collect();
    jobs.sort_by(|a, b| {
        let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
    });

    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8)
        .min(jobs.len());
    let chunk_size = jobs.len().div_ceil(workers);
    let mut results: Vec<(usize, String, Result<CachedAvfxGpu>)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in jobs.chunks(chunk_size) {
            let fast_ref = &fast;
            handles.push(s.spawn(move || {
                let mut pool = fast_ref.new_reader_pool();
                let mut out = Vec::with_capacity(chunk.len());
                for (orig_idx, path, loc) in chunk {
                    let bytes = loc
                        .as_ref()
                        .and_then(|l| fast_ref.read_location(l, &mut pool).ok());
                    let parsed = bytes.as_deref().map(parse_avfx).unwrap_or_default();
                    let upload_res = (|| -> Result<CachedAvfxGpu> {
                        let mut meshes = Vec::with_capacity(parsed.models.len());
                        for mdl in &parsed.models {
                            meshes.push(upload_avfx_model(device, mdl)?);
                        }
                        Ok(CachedAvfxGpu { parsed, meshes })
                    })();
                    out.push((*orig_idx, path.clone(), upload_res));
                }
                out
            }));
        }
        let mut all = Vec::with_capacity(jobs.len());
        for h in handles {
            all.extend(h.join().expect("AVFX prefetch worker panicked"));
        }
        all
    });
    results.sort_by_key(|(idx, _, _)| *idx);

    let mut avfx_cache = HashMap::with_capacity(results.len());
    let mut link_warning_count = 0;
    for (_, path, res) in results {
        let cached = res?;
        link_warning_count += cached.parsed.link_warnings.len();
        avfx_cache.insert(path, cached);
    }
    if link_warning_count > 0 {
        tracing::warn!(target: "mirage_prism::renderer::d3d11",
            count = link_warning_count, "AVFX resources have unresolved links");
    }
    Ok(avfx_cache)
}
