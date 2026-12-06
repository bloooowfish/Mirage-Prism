//! Parallel asset read-ahead for one character actor.
//!
//! `prepare_actor_parts` resolves shader packages and material textures one mesh at a time, so
//! their SqPack reads (a few MiB of ShPk each, plus BC textures) run back to back. Before that
//! serial pass this module walks the same visible meshes, parses their materials, and reads every
//! missing ShPk and material texture on the worker pool. Parsed ShPks go straight into the shader
//! cache (the serial pass would load them anyway); texture bytes are staged on
//! `CharaSystemResources` and consumed by `get_or_load_texture`, so the texture cache ends up
//! holding exactly what the serial pass binds.

use std::sync::Arc;

use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::resources::{CharaSystemResources, texture_resolution_order};
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::ShpkPackage;
use crate::assets::{FastSqPack, GameAssets, SqPackReaderPool, global_worker_pool};
use crate::renderer::shaders::ShaderCache;
use crate::scene::character::assemble::{AssembledCharacterPlan, resolve_part_material_paths};
use crate::scene::character::ghost_mesh::{compute_hidden_attr_bits, visible_mesh_index_spans};

/// One read-ahead job: a whole ShPk, or a texture tried key by key until one is readable.
enum PrefetchJob {
    Shpk(String),
    Texture(Vec<String>),
}

enum Prefetched {
    Shpk(String, Box<ShpkPackage>),
    Texture(String, Vec<u8>),
}

/// Full `shader/sm5/shpk/...` path for a material's ShPk name (matches `ShaderCache::load_shpk`).
fn shpk_full_path(shpk_name: &str) -> String {
    if shpk_name.starts_with("shader/") {
        shpk_name.to_string()
    } else {
        format!("shader/sm5/shpk/{shpk_name}")
    }
}

/// Texture paths and flags a material actually samples (`samplers[*].texture_index`), deduped.
pub(crate) fn sampled_texture_requests(mtrl: &MtrlFile) -> Vec<(String, u16)> {
    let mut out: Vec<(String, u16)> = Vec::new();
    for sampler in &mtrl.samplers {
        let idx = usize::from(sampler.texture_index);
        let Some(path) = mtrl.texture_paths.get(idx) else {
            continue;
        };
        let flags = mtrl.texture_flags.get(idx).copied().unwrap_or(0);
        if !out.iter().any(|(p, f)| p == path && *f == flags) {
            out.push((path.clone(), flags));
        }
    }
    out
}

/// Keys worth reading ahead for one texture: the resolution order up to (not including) the
/// first key already cached, because resolution stops there. Empty when nothing is needed.
pub(crate) fn texture_fetch_keys(
    tex_path: &str,
    tex_flags: u16,
    is_cached: impl Fn(&str) -> bool,
) -> Vec<String> {
    if tex_path.is_empty() {
        return Vec::new();
    }
    texture_resolution_order(tex_path, tex_flags)
        .into_iter()
        .take_while(|key| !is_cached(key))
        .collect()
}

/// Material paths of every mesh `prepare_actor_parts` will try to draw (visible index spans and
/// a valid material slot), loading each part's model on the way (the serial pass reuses it).
fn visible_material_paths(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    res: &mut CharaSystemResources,
    plan: &AssembledCharacterPlan,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in &plan.parts {
        let Ok(mdl) = res.get_or_load_model(device, assets, &part.mdl_path) else {
            continue;
        };
        let paths = resolve_part_material_paths(plan, part, &mdl.material_names);
        let hidden =
            compute_hidden_attr_bits(&mdl.attributes, part.attribute_mask, &part.hidden_attrs);
        for mesh in &mdl.meshes {
            if visible_mesh_index_spans(mesh, &mdl.submeshes, hidden).is_empty() {
                continue;
            }
            if let Some(path) = paths.get(usize::from(mesh.material_index))
                && !out.contains(path)
            {
                out.push(path.clone());
            }
        }
    }
    out
}

/// Builds the ShPk and texture read-ahead jobs for the actor's materials.
fn collect_jobs(
    assets: &mut GameAssets,
    shaders: &ShaderCache,
    res: &CharaSystemResources,
    mtrl_paths: &[String],
) -> Vec<PrefetchJob> {
    let mut shpks: Vec<String> = Vec::new();
    let mut textures: Vec<Vec<String>> = Vec::new();
    for mtrl_path in mtrl_paths {
        // MTRLs are tiny and raw-cached: the serial pass re-reads them from that cache.
        let Some(mtrl) = assets
            .try_read_bytes(mtrl_path)
            .and_then(|bytes| MtrlFile::parse(&bytes).ok())
        else {
            continue;
        };
        let shpk = shpk_full_path(&mtrl.shpk_name);
        if !shaders.has_shpk(&shpk) && !shpks.contains(&shpk) {
            shpks.push(shpk);
        }
        for (path, flags) in sampled_texture_requests(&mtrl) {
            let keys = texture_fetch_keys(&path, flags, |key| res.has_texture(key));
            if !keys.is_empty() && !textures.contains(&keys) {
                textures.push(keys);
            }
        }
    }
    shpks
        .into_iter()
        .map(PrefetchJob::Shpk)
        .chain(textures.into_iter().map(PrefetchJob::Texture))
        .collect()
}

fn run_job(fast: &FastSqPack, job: PrefetchJob, pool: &mut SqPackReaderPool) -> Option<Prefetched> {
    match job {
        PrefetchJob::Shpk(path) => {
            let bytes = fast.read_with_pool(&path, pool).ok()?;
            let pkg = ShpkPackage::parse_shared(&path, Arc::from(bytes)).ok()?;
            Some(Prefetched::Shpk(path, Box::new(pkg)))
        }
        PrefetchJob::Texture(keys) => keys.into_iter().find_map(|key| {
            let bytes = fast
                .read_with_pool(&crate::assets::normalize_path(&key), pool)
                .ok()?;
            Some(Prefetched::Texture(key, bytes))
        }),
    }
}

/// Reads the actor's missing ShPks and material textures in parallel. Failures are skipped: the
/// serial pass repeats the read and reports the error with its usual context.
pub(super) fn prefetch_actor_assets(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    res: &mut CharaSystemResources,
    plan: &AssembledCharacterPlan,
) {
    let mtrl_paths = visible_material_paths(device, assets, res, plan);
    let jobs = collect_jobs(assets, shaders, res, &mtrl_paths);
    if jobs.len() < 2 {
        return;
    }
    let fast = assets.fast_sqpack();
    let tasks: Vec<_> = jobs
        .into_iter()
        .map(|job| {
            let fast = Arc::clone(&fast);
            move |pool: &mut SqPackReaderPool| run_job(&fast, job, pool)
        })
        .collect();
    for fetched in global_worker_pool().run_all(tasks).into_iter().flatten() {
        match fetched {
            Prefetched::Shpk(path, pkg) => shaders.insert_shpk(path, *pkg),
            Prefetched::Texture(key, bytes) => res.stage_texture(key, bytes),
        }
    }
}
