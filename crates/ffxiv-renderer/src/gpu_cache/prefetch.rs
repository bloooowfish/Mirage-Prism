use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11PixelShader, ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{NodePass, ShpkPackage};
use crate::assets::{GameAssets, SqPackLocation, normalize_path};
use crate::renderer::shaders::ShaderCache;

use super::material_select::{select_material_passes, shpk_full_path};
use super::textures::{Decoded2dTex, create_2d_tex_from_bytes};
use super::{GpuCache, GpuModel, create_gpu_model_from_bytes};

fn prefetch_worker_count(item_count: usize) -> usize {
    let hw = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    hw.min(item_count.max(1))
}

#[derive(Default)]
struct MaterialPrefetchTargets {
    vs: BTreeSet<(String, u32)>,
    ps: BTreeSet<(String, u32)>,
    texs: BTreeSet<String>,
}

fn collect_pass_resources(
    pkg: &ShpkPackage,
    mtrl: &MtrlFile,
    shpk_path: &str,
    pass: NodePass,
    shaders: &ShaderCache,
    existing_textures: &HashMap<String, ID3D11ShaderResourceView>,
    targets: &mut MaterialPrefetchTargets,
) -> bool {
    if pkg.vertex_shaders.get(pass.vs_index as usize).is_none() {
        return false;
    }
    let Some(ps_stage) = pkg.pixel_shaders.get(pass.ps_index as usize) else {
        return false;
    };
    if !shaders.has_vs(shpk_path, pass.vs_index) {
        targets.vs.insert((shpk_path.to_string(), pass.vs_index));
    }
    if !shaders.has_ps(shpk_path, pass.ps_index) {
        targets.ps.insert((shpk_path.to_string(), pass.ps_index));
    }
    let mut slot_filled = [false; 16];
    for decl in &ps_stage.samplers {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id)
            && !slot_filled[slot]
            && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
            && !tex_path.is_empty()
        {
            slot_filled[slot] = true;
            if !existing_textures.contains_key(tex_path) {
                targets.texs.insert(tex_path.clone());
            }
        }
    }
    for decl in &ps_stage.textures {
        let slot = usize::from(decl.slot);
        if slot >= 16 {
            continue;
        }
        if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id)
            && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
            && !tex_path.is_empty()
            && !existing_textures.contains_key(tex_path)
        {
            targets.texs.insert(tex_path.clone());
        }
    }
    true
}

fn prefetch_mtrl_files(
    fast: &Arc<crate::assets::FastSqPack>,
    unique_mtrls: Vec<String>,
) -> Result<Vec<(String, MtrlFile)>> {
    if unique_mtrls.is_empty() {
        return Ok(Vec::new());
    }
    let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique_mtrls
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
    let workers = prefetch_worker_count(jobs.len());
    let chunk_size = jobs.len().div_ceil(workers);
    let mut parsed_mtrls: Vec<(usize, String, Result<MtrlFile>)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in jobs.chunks(chunk_size) {
            handles.push(s.spawn(move || {
                let mut pool = fast.new_reader_pool();
                let mut out = Vec::with_capacity(chunk.len());
                for (orig_idx, path, loc) in chunk {
                    let res = match loc {
                        Some(loc) => fast
                            .read_location(loc, &mut pool)
                            .with_context(|| format!("Reading MTRL {path}"))
                            .and_then(|bytes| {
                                MtrlFile::parse(&bytes)
                                    .with_context(|| format!("Parsing MTRL {path}"))
                            }),
                        None => Err(anyhow!("Reading MTRL {path}: not found")),
                    };
                    out.push((*orig_idx, path.clone(), res));
                }
                out
            }));
        }
        let mut all = Vec::with_capacity(jobs.len());
        for h in handles {
            all.extend(h.join().expect("MTRL prefetch worker panicked"));
        }
        all
    });
    parsed_mtrls.sort_by_key(|(idx, _, _)| *idx);
    let mut out = Vec::with_capacity(parsed_mtrls.len());
    for (_, path, res) in parsed_mtrls {
        out.push((path, res?));
    }
    Ok(out)
}

fn prefetch_shpk_files(
    fast: &Arc<crate::assets::FastSqPack>,
    unique_shpks: Vec<String>,
) -> Result<Vec<(String, ShpkPackage)>> {
    if unique_shpks.is_empty() {
        return Ok(Vec::new());
    }
    let workers = prefetch_worker_count(unique_shpks.len());
    let chunk_size = unique_shpks.len().div_ceil(workers);
    let mut loaded: Vec<(usize, String, Result<ShpkPackage>)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for (ci, chunk) in unique_shpks.chunks(chunk_size).enumerate() {
            let base_idx = ci * chunk_size;
            handles.push(s.spawn(move || {
                let mut pool = fast.new_reader_pool();
                let mut out = Vec::with_capacity(chunk.len());
                for (off, path) in chunk.iter().enumerate() {
                    let res = fast
                        .read_with_pool(&normalize_path(path), &mut pool)
                        .with_context(|| format!("Reading ShPk {path}"))
                        .and_then(|bytes| ShpkPackage::parse_shared(path, Arc::from(bytes)));
                    out.push((base_idx + off, path.clone(), res));
                }
                out
            }));
        }
        let mut all = Vec::with_capacity(unique_shpks.len());
        for h in handles {
            all.extend(h.join().expect("ShPk prefetch worker panicked"));
        }
        all
    });
    loaded.sort_by_key(|(idx, _, _)| *idx);
    let mut out = Vec::with_capacity(loaded.len());
    for (_, path, res) in loaded {
        out.push((path, res?));
    }
    Ok(out)
}

fn create_vs_batch(
    device: &ID3D11Device,
    shaders: &ShaderCache,
    jobs: Vec<(String, u32)>,
) -> Result<Vec<(String, u32, ID3D11VertexShader)>> {
    let mut out = Vec::with_capacity(jobs.len());
    for (shpk_path, vs_idx) in jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .vertex_shaders
            .bytecode(vs_idx as usize)
            .ok_or_else(|| anyhow!("VS index {vs_idx} out of bounds in {shpk_path}"))?;
        let mut vs = None;
        // SAFETY: ID3D11Device::CreateVertexShader is free-threaded; bytecode slice stays live during creation.
        unsafe {
            device.CreateVertexShader(bc, None, Some(&mut vs))?;
        }
        out.push((
            shpk_path,
            vs_idx,
            vs.ok_or_else(|| anyhow!("CreateVertexShader returned null"))?,
        ));
    }
    Ok(out)
}

fn create_ps_batch(
    device: &ID3D11Device,
    shaders: &ShaderCache,
    jobs: Vec<(String, u32)>,
) -> Result<Vec<(String, u32, ID3D11PixelShader)>> {
    let mut out = Vec::with_capacity(jobs.len());
    for (shpk_path, ps_idx) in jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .pixel_shaders
            .bytecode(ps_idx as usize)
            .ok_or_else(|| anyhow!("PS index {ps_idx} out of bounds in {shpk_path}"))?;
        let mut ps = None;
        // SAFETY: ID3D11Device::CreatePixelShader is free-threaded; bytecode slice stays live during creation.
        unsafe {
            device.CreatePixelShader(bc, None, Some(&mut ps))?;
        }
        out.push((
            shpk_path,
            ps_idx,
            ps.ok_or_else(|| anyhow!("CreatePixelShader returned null"))?,
        ));
    }
    Ok(out)
}

impl GpuCache {
    pub fn clear_prefetch_cache(&mut self) {
        self.prefetched_mtrls.clear();
        self.prefetched_mtrls.shrink_to_fit();
    }

    pub(crate) fn prefetch_scene_models(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        manifest: &[String],
    ) -> Result<()> {
        if manifest.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();
        let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = manifest
            .iter()
            .filter(|p| !self.models.contains_key(p.as_str()))
            .enumerate()
            .map(|(orig_idx, path)| {
                let loc = fast.locate(&normalize_path(path));
                (orig_idx, path.clone(), loc)
            })
            .collect();
        if jobs.is_empty() {
            return Ok(());
        }
        jobs.sort_by(|a, b| {
            let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
        });

        let workers = prefetch_worker_count(jobs.len());
        let chunk_size = jobs.len().div_ceil(workers);
        let mut results: Vec<(usize, String, Result<GpuModel>)> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for chunk in jobs.chunks(chunk_size) {
                let fast_ref = &fast;
                handles.push(s.spawn(move || {
                    let mut pool = fast_ref.new_reader_pool();
                    let mut out = Vec::with_capacity(chunk.len());
                    for (orig_idx, path, loc) in chunk {
                        let res = match loc {
                            Some(loc) => fast_ref
                                .read_location(loc, &mut pool)
                                .with_context(|| format!("Reading MDL {path}"))
                                .and_then(|bytes| {
                                    create_gpu_model_from_bytes(device, path, &bytes)
                                }),
                            None => Err(anyhow!("Reading MDL {path}: not found in SqPack")),
                        };
                        out.push((*orig_idx, path.clone(), res));
                    }
                    out
                }));
            }
            let mut all = Vec::with_capacity(jobs.len());
            for h in handles {
                all.extend(h.join().expect("MDL prefetch worker panicked"));
            }
            all
        });
        results.sort_by_key(|(idx, _, _)| *idx);
        let generation = self.bump_gen();
        for (_, path, res) in results {
            self.model_last_used.insert(path.clone(), generation);
            self.models.insert(path, res?);
        }
        Ok(())
    }

    pub fn prefetch_textures(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        paths: &[String],
    ) -> Result<()> {
        let mut unique: Vec<String> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for p in paths {
            if !p.is_empty() && !self.textures.contains_key(p) && seen.insert(p.as_str()) {
                unique.push(p.clone());
            }
        }
        if unique.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();
        let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique
            .into_iter()
            .enumerate()
            .map(|(orig_idx, path)| {
                let loc = fast.locate(&normalize_path(&path));
                (orig_idx, path, loc)
            })
            .collect();
        jobs.sort_by(|a, b| {
            let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
            ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
        });

        let workers = prefetch_worker_count(jobs.len());
        let chunk_size = jobs.len().div_ceil(workers);
        let mut results: Vec<(usize, String, Result<Option<Decoded2dTex>>)> =
            std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(workers);
                for chunk in jobs.chunks(chunk_size) {
                    let fast_ref = &fast;
                    handles.push(s.spawn(move || {
                        let mut pool = fast_ref.new_reader_pool();
                        let mut out = Vec::with_capacity(chunk.len());
                        for (orig_idx, path, loc) in chunk {
                            let res = match loc {
                                Some(loc) => match fast_ref.read_location(loc, &mut pool) {
                                    Ok(bytes) => {
                                        create_2d_tex_from_bytes(device, path, &bytes).map(Some)
                                    }
                                    Err(_) => Ok(None),
                                },
                                None => Ok(None),
                            };
                            out.push((*orig_idx, path.clone(), res));
                        }
                        out
                    }));
                }
                let mut all = Vec::with_capacity(jobs.len());
                for h in handles {
                    all.extend(h.join().expect("TEX prefetch worker panicked"));
                }
                all
            });
        results.sort_by_key(|(idx, _, _)| *idx);
        let generation = self.bump_gen();
        for (_, tex_path, res) in results {
            let _ = self.insert_decoded_texture(tex_path, res?, generation);
        }
        Ok(())
    }

    pub(super) fn prefetch_scene_materials(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        shaders: &mut ShaderCache,
        manifest: &[crate::scene::SceneMtrlManifestEntry],
    ) -> Result<()> {
        if manifest.is_empty() {
            return Ok(());
        }
        let fast = assets.fast_sqpack();

        let unique_mtrls: Vec<String> = manifest
            .iter()
            .map(|e| e.path.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| !self.prefetched_mtrls.contains_key(p))
            .collect();
        for (path, mtrl) in prefetch_mtrl_files(&fast, unique_mtrls)? {
            self.prefetched_mtrls.insert(path, mtrl);
        }

        let unique_shpks: Vec<String> = self
            .prefetched_mtrls
            .values()
            .map(|m| shpk_full_path(&m.shpk_name))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| !shaders.has_shpk(p))
            .collect();
        for (path, pkg) in prefetch_shpk_files(&fast, unique_shpks)? {
            shaders.insert_shpk(path, pkg);
        }

        let mut targets = MaterialPrefetchTargets::default();
        for entry in manifest {
            let Some(mtrl) = self.prefetched_mtrls.get(&entry.path) else {
                continue;
            };
            let shpk_path = shpk_full_path(&mtrl.shpk_name);
            let Some(pkg) = shaders.get_shpk(&shpk_path) else {
                continue;
            };
            let enable_dither = if !mtrl.has_additional_data && !entry.movable {
                entry.any_clip
            } else {
                entry.bounded_dither
            };
            let Some(selected) =
                select_material_passes(pkg, mtrl, &shpk_path, enable_dither, entry.movable)
            else {
                continue;
            };
            if !collect_pass_resources(
                pkg,
                mtrl,
                &shpk_path,
                selected.primary,
                shaders,
                &self.textures,
                &mut targets,
            ) {
                continue;
            }
            for extra in [selected.g_semi, selected.l_semi, selected.rlr]
                .into_iter()
                .flatten()
            {
                let _ = collect_pass_resources(
                    pkg,
                    mtrl,
                    &shpk_path,
                    extra,
                    shaders,
                    &self.textures,
                    &mut targets,
                );
            }
        }

        let vs_jobs: Vec<(String, u32)> = targets.vs.into_iter().collect();
        let ps_jobs: Vec<(String, u32)> = targets.ps.into_iter().collect();
        let tex_paths: Vec<String> = targets.texs.into_iter().collect();

        let (created_vs, created_ps) = std::thread::scope(|s| -> Result<_> {
            let shaders_ref = &*shaders;
            let vs_handle = s.spawn(move || create_vs_batch(device, shaders_ref, vs_jobs));
            let ps_handle = s.spawn(move || create_ps_batch(device, shaders_ref, ps_jobs));
            self.prefetch_textures(device, assets, &tex_paths)?;
            let vs_res = vs_handle
                .join()
                .map_err(|_| anyhow!("VS creation worker panicked"))??;
            let ps_res = ps_handle
                .join()
                .map_err(|_| anyhow!("PS creation worker panicked"))??;
            Ok((vs_res, ps_res))
        })?;

        for (shpk_path, vs_idx, vs) in created_vs {
            shaders.insert_vs(shpk_path, vs_idx, vs);
        }
        for (shpk_path, ps_idx, ps) in created_ps {
            shaders.insert_ps(shpk_path, ps_idx, ps);
        }
        Ok(())
    }

    pub fn ensure_scene_materials_prefetched(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        shaders: &mut ShaderCache,
        manifest: &[crate::scene::SceneMtrlManifestEntry],
    ) -> Result<()> {
        self.prefetch_scene_materials(device, assets, shaders, manifest)
    }
}
