use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11PixelShader, ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{NodePass, ShpkPackage};
use crate::assets::{GameAssets, SqPackLocation, global_worker_pool, normalize_path};
use crate::renderer::d3d_helpers::{create_ps_from_bc, create_vs_from_bc};
use crate::renderer::profiler::{BatchLoadBreakdown, ShpkLoadStats, StageClock};
use crate::renderer::shaders::ShaderCache;

use super::material_select::{select_material_passes, shpk_full_path};
use super::textures::{Decoded2dTex, create_2d_tex_from_bytes};
use super::{GpuCache, GpuModel, create_gpu_model_from_bytes};

fn sort_jobs_by_sqpack_loc<T>(jobs: &mut [(usize, T, Option<SqPackLocation>)]) {
    jobs.sort_by(|a, b| {
        let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        ka.cmp(&kb).then_with(|| a.0.cmp(&b.0))
    });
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
    sort_jobs_by_sqpack_loc(&mut jobs);
    let fast_ref = Arc::clone(fast);
    let mut parsed_mtrls: Vec<(usize, String, Result<MtrlFile>)> =
        global_worker_pool().map_chunks(jobs, move |chunk, pool| {
            chunk
                .into_iter()
                .map(|(orig_idx, path, loc)| {
                    let res = match loc {
                        Some(loc) => fast_ref
                            .read_location(&loc, pool)
                            .with_context(|| format!("Reading MTRL {path}"))
                            .and_then(|bytes| {
                                MtrlFile::parse(&bytes)
                                    .with_context(|| format!("Parsing MTRL {path}"))
                            }),
                        None => Err(anyhow!("Reading MTRL {path}: not found")),
                    };
                    (orig_idx, path, res)
                })
                .collect()
        });
    parsed_mtrls.sort_by_key(|(idx, _, _)| *idx);
    let mut out = Vec::with_capacity(parsed_mtrls.len());
    for (_, path, res) in parsed_mtrls {
        out.push((path, res?));
    }
    Ok(out)
}

/// One worker's `.shpk` result: original index, path, parsed package, and (bytes, read ms, parse ms).
type LoadedShpk = (usize, String, Result<ShpkPackage>, (u64, f64, f64));

fn prefetch_shpk_files(
    fast: &Arc<crate::assets::FastSqPack>,
    unique_shpks: Vec<String>,
    stats: &mut ShpkLoadStats,
) -> Result<Vec<(String, ShpkPackage)>> {
    if unique_shpks.is_empty() {
        return Ok(Vec::new());
    }
    let mut jobs: Vec<(usize, String, Option<SqPackLocation>)> = unique_shpks
        .into_iter()
        .enumerate()
        .map(|(i, path)| {
            let loc = fast.locate(&normalize_path(&path));
            (i, path, loc)
        })
        .collect();
    sort_jobs_by_sqpack_loc(&mut jobs);
    let fast_ref = Arc::clone(fast);
    let mut loaded: Vec<LoadedShpk> = global_worker_pool().map_chunks(jobs, move |chunk, pool| {
        chunk
            .into_iter()
            .map(|(orig_idx, path, loc)| {
                let mut clock = StageClock::start();
                let read = match loc {
                    Some(loc) => fast_ref
                        .read_location(&loc, pool)
                        .with_context(|| format!("Reading ShPk {path}")),
                    None => fast_ref
                        .read_with_pool(&normalize_path(&path), pool)
                        .with_context(|| format!("Reading ShPk {path}")),
                };
                let read_ms = clock.lap();
                let bytes = read.as_ref().map_or(0, |b| b.len() as u64);
                let res = read.and_then(|b| ShpkPackage::parse_shared(&path, Arc::from(b)));
                let parse_ms = clock.lap();
                (orig_idx, path, res, (bytes, read_ms, parse_ms))
            })
            .collect()
    });
    loaded.sort_by_key(|(idx, ..)| *idx);
    let mut out = Vec::with_capacity(loaded.len());
    for (_, path, res, (bytes, read_ms, parse_ms)) in loaded {
        stats.record(&path, bytes, read_ms, parse_ms);
        out.push((path, res?));
    }
    Ok(out)
}

/// A texture to create: bytes staged by a scene prefetch, or read from SqPack.
struct TextureSource {
    path: String,
    staged: Option<Vec<u8>>,
}

enum PrefetchedStageShader {
    Vs(String, u32, ID3D11VertexShader),
    Ps(String, u32, ID3D11PixelShader),
}

/// `(shpk path, is_vs, stage index, DXBC bytecode)` copied out of the shader cache.
type StageShaderJob = (String, bool, u32, Vec<u8>);

/// Copies the requested VS/PS bytecode out of loaded packages (main thread; needs the cache).
fn collect_stage_shader_jobs(
    shaders: &ShaderCache,
    vs_jobs: Vec<(String, u32)>,
    ps_jobs: Vec<(String, u32)>,
) -> Result<Vec<StageShaderJob>> {
    let mut raw_jobs: Vec<(String, bool, u32, Vec<u8>)> =
        Vec::with_capacity(vs_jobs.len() + ps_jobs.len());
    for (shpk_path, vs_idx) in vs_jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .vertex_shaders
            .bytecode(vs_idx as usize)
            .ok_or_else(|| anyhow!("VS index {vs_idx} out of bounds in {shpk_path}"))?;
        raw_jobs.push((shpk_path, true, vs_idx, bc.to_vec()));
    }
    for (shpk_path, ps_idx) in ps_jobs {
        let pkg = shaders
            .get_shpk(&shpk_path)
            .ok_or_else(|| anyhow!("ShPk not loaded: {shpk_path}"))?;
        let bc = pkg
            .pixel_shaders
            .bytecode(ps_idx as usize)
            .ok_or_else(|| anyhow!("PS index {ps_idx} out of bounds in {shpk_path}"))?;
        raw_jobs.push((shpk_path, false, ps_idx, bc.to_vec()));
    }
    Ok(raw_jobs)
}

/// Creates VS/PS objects on the worker pool; independent of the shader cache and textures.
fn create_stage_shaders_batch(
    device: &ID3D11Device,
    raw_jobs: Vec<StageShaderJob>,
) -> Result<Vec<PrefetchedStageShader>> {
    if raw_jobs.is_empty() {
        return Ok(Vec::new());
    }
    let dev = device.clone();
    let results: Vec<Result<PrefetchedStageShader>> =
        global_worker_pool().map_chunks(raw_jobs, move |chunk, _| {
            chunk
                .into_iter()
                .map(|(shpk_path, is_vs, idx, bc)| {
                    if is_vs {
                        create_vs_from_bc(&dev, &bc, &shpk_path)
                            .map(|vs| PrefetchedStageShader::Vs(shpk_path, idx, vs))
                    } else {
                        create_ps_from_bc(&dev, &bc, &shpk_path)
                            .map(|ps| PrefetchedStageShader::Ps(shpk_path, idx, ps))
                    }
                })
                .collect()
        });
    results.into_iter().collect()
}

impl GpuCache {
    /// Adopts a scene decode started before the device existed (see [`super::SceneAssetPrefetch`]);
    /// `None` (no prefetch, or it failed) leaves the batch build reading inline.
    pub(crate) fn adopt_scene_prefetch(
        &mut self,
        shaders: &mut ShaderCache,
        prefetched: Option<super::PrefetchedSceneAssets>,
    ) {
        let Some(prefetched) = prefetched else {
            return;
        };
        for (path, mtrl) in prefetched.mtrls {
            self.prefetched_mtrls.entry(path).or_insert(mtrl);
        }
        for (path, pkg, stats) in prefetched.shpks {
            if !shaders.has_shpk(&path) {
                shaders.insert_shpk(path.clone(), pkg);
                self.adopted_shpk_stats.push((path, stats));
            }
        }
        self.staged_texture_bytes = prefetched.textures;
    }

    /// Waits for the Apricot ShPks a scene prefetch parsed and keeps them for `VfxRenderer::new`
    /// to take. Without a prefetch (or if it failed) VFX shaders load inline.
    pub(crate) fn adopt_prefetched_apricot(
        &mut self,
        prefetch: Option<&super::SceneAssetPrefetch>,
    ) {
        if let Some(apricot) = prefetch.and_then(super::SceneAssetPrefetch::take_apricot) {
            self.prefetched_apricot = apricot;
        }
    }

    /// Hands over Apricot ShPks parsed by a scene prefetch (empty when there was none).
    pub(crate) fn take_prefetched_apricot(&mut self) -> HashMap<String, ShpkPackage> {
        std::mem::take(&mut self.prefetched_apricot)
    }

    pub fn clear_prefetch_cache(&mut self) {
        self.prefetched_mtrls.clear();
        self.prefetched_mtrls.shrink_to_fit();
    }

    pub(crate) fn prefetch_scene_models(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        manifest: &[String],
    ) -> Result<()> {
        if manifest.is_empty() {
            return Ok(());
        }
        let mut staged_jobs: Vec<(usize, String, Arc<[u8]>)> = Vec::new();
        let mut disk_jobs: Vec<(usize, String, Option<SqPackLocation>)> = Vec::new();
        let fast = assets.fast_sqpack();
        for (orig_idx, path) in manifest
            .iter()
            .filter(|p| !self.models.contains_key(p.as_str()))
            .enumerate()
        {
            if let Some(bytes) = assets.take_staged_mdl(path) {
                staged_jobs.push((orig_idx, path.clone(), bytes));
            } else {
                let loc = fast.locate(&normalize_path(path));
                disk_jobs.push((orig_idx, path.clone(), loc));
            }
        }
        if staged_jobs.is_empty() && disk_jobs.is_empty() {
            return Ok(());
        }

        let mut results: Vec<(usize, String, Result<GpuModel>)> =
            Vec::with_capacity(staged_jobs.len() + disk_jobs.len());

        if !staged_jobs.is_empty() {
            let dev = device.clone();
            let staged_res = global_worker_pool().map_chunks(staged_jobs, move |chunk, _| {
                chunk
                    .into_iter()
                    .map(|(orig_idx, path, bytes)| {
                        let res = create_gpu_model_from_bytes(&dev, &path, &bytes);
                        (orig_idx, path, res)
                    })
                    .collect()
            });
            results.extend(staged_res);
        }

        if !disk_jobs.is_empty() {
            sort_jobs_by_sqpack_loc(&mut disk_jobs);
            let dev = device.clone();
            let fast_ref = Arc::clone(&fast);
            let disk_res = global_worker_pool().map_chunks(disk_jobs, move |chunk, pool| {
                chunk
                    .into_iter()
                    .map(|(orig_idx, path, loc)| {
                        let res = match loc {
                            Some(loc) => fast_ref
                                .read_location(&loc, pool)
                                .with_context(|| format!("Reading MDL {path}"))
                                .and_then(|bytes| create_gpu_model_from_bytes(&dev, &path, &bytes)),
                            None => Err(anyhow!("Reading MDL {path}: not found in SqPack")),
                        };
                        (orig_idx, path, res)
                    })
                    .collect()
            });
            results.extend(disk_res);
        }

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
        let mut jobs: Vec<(usize, TextureSource, Option<SqPackLocation>)> = unique
            .into_iter()
            .enumerate()
            .map(|(orig_idx, path)| {
                let staged = self.staged_texture_bytes.remove(&path);
                let loc = staged
                    .is_none()
                    .then(|| fast.locate(&normalize_path(&path)))
                    .flatten();
                (orig_idx, TextureSource { path, staged }, loc)
            })
            .collect();
        sort_jobs_by_sqpack_loc(&mut jobs);

        let dev = device.clone();
        let fast_ref = Arc::clone(&fast);
        let mut results: Vec<(usize, String, Result<Option<Decoded2dTex>>)> = global_worker_pool()
            .map_chunks(jobs, move |chunk, pool| {
                chunk
                    .into_iter()
                    .map(|(orig_idx, TextureSource { path, staged }, loc)| {
                        let bytes = match (staged, loc) {
                            (Some(bytes), _) => Some(bytes),
                            (None, Some(loc)) => fast_ref.read_location(&loc, pool).ok(),
                            (None, None) => None,
                        };
                        let res = bytes.map_or(Ok(None), |bytes| {
                            create_2d_tex_from_bytes(&dev, &path, &bytes).map(Some)
                        });
                        (orig_idx, path, res)
                    })
                    .collect()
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
        timings: &mut BatchLoadBreakdown,
    ) -> Result<()> {
        if manifest.is_empty() {
            return Ok(());
        }
        let mut clock = StageClock::start();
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
        timings.mtrl_ms += clock.lap();

        let unique_shpks: Vec<String> = self
            .prefetched_mtrls
            .values()
            .map(|m| shpk_full_path(&m.shpk_name))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| !shaders.has_shpk(p))
            .collect();
        for (path, (bytes, read_ms, parse_ms)) in self.adopted_shpk_stats.drain(..) {
            timings.shpk.record(&path, bytes, read_ms, parse_ms);
        }
        for (path, pkg) in prefetch_shpk_files(&fast, unique_shpks, &mut timings.shpk)? {
            shaders.insert_shpk(path, pkg);
        }
        timings.shpk_ms += clock.lap();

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

        let raw_shader_jobs = collect_stage_shader_jobs(shaders, vs_jobs, ps_jobs)?;
        timings.shaders_ms += clock.lap();
        // VS/PS creation does not depend on textures: overlap it with texture decode/upload.
        let (created_shaders, textures) = std::thread::scope(|scope| {
            let shader_task = scope.spawn(|| create_stage_shaders_batch(device, raw_shader_jobs));
            let textures = self.prefetch_textures(device, assets, &tex_paths);
            let created = shader_task
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (created, textures)
        });
        textures?;
        let created_shaders = created_shaders?;

        for stage in created_shaders {
            match stage {
                PrefetchedStageShader::Vs(shpk_path, vs_idx, vs) => {
                    shaders.insert_vs(shpk_path, vs_idx, vs);
                }
                PrefetchedStageShader::Ps(shpk_path, ps_idx, ps) => {
                    shaders.insert_ps(shpk_path, ps_idx, ps);
                }
            }
        }
        timings.textures_ms += clock.lap();
        // Speculatively read textures no selected pass samples are not needed any more.
        self.staged_texture_bytes = HashMap::new();
        Ok(())
    }

    pub fn ensure_scene_materials_prefetched(
        &mut self,
        device: &ID3D11Device,
        assets: &GameAssets,
        shaders: &mut ShaderCache,
        manifest: &[crate::scene::SceneMtrlManifestEntry],
        timings: &mut BatchLoadBreakdown,
    ) -> Result<()> {
        self.prefetch_scene_materials(device, assets, shaders, manifest, timings)
    }
}
