//! Device-free decode of a scene's materials, shader packages and textures.
//!
//! `build_prepared_batches` reads MTRLs, then ShPks, then textures, each behind a barrier and
//! only after the D3D11 device and the fixed passes exist. None of those reads needs the device,
//! so the app starts [`SceneAssetPrefetch`] as soon as `Scene::build` returns: it decodes on the
//! worker pool's background lane (foreground startup work keeps priority) while the device is
//! joined and the renderer initializes, and the batch build adopts the results.
//!
//! Textures are read speculatively for every texture a material samples. Pass selection later
//! picks the ones that are uploaded; unused bytes are dropped once the batches are built. The
//! VFX Apricot packages are parsed the same way for scenes with VFX instances.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::ShpkPackage;
use crate::assets::{FastSqPack, GameAssets, SqPackLocation, global_worker_pool, normalize_path};
use crate::renderer::profiler::StageClock;
use crate::renderer::vfx::native_apricot::ALL_APRICOT_PATHS;
use crate::scene::Scene;

use super::material_select::shpk_full_path;

/// A parsed ShPk and its (bytes, read ms, parse ms) load statistics.
pub(crate) type PrefetchedShpk = (String, ShpkPackage, (u64, f64, f64));

/// Decoded scene assets handed to the batch build.
#[derive(Default)]
pub(crate) struct PrefetchedSceneAssets {
    pub(crate) mtrls: Vec<(String, MtrlFile)>,
    pub(crate) shpks: Vec<PrefetchedShpk>,
    pub(crate) textures: HashMap<String, Vec<u8>>,
    /// All Apricot (VFX) packages, parsed when the scene has VFX instances.
    pub(crate) apricot: HashMap<String, ShpkPackage>,
}

/// Background decode started right after `Scene::build` (see module docs).
pub struct SceneAssetPrefetch {
    handle: Mutex<Option<JoinHandle<PrefetchedSceneAssets>>>,
}

enum DecodeJob {
    Shpk(String),
    Texture(String),
    Apricot(String),
}

enum Decoded {
    Shpk(Box<PrefetchedShpk>),
    Texture(String, Vec<u8>),
    Apricot(String, Box<ShpkPackage>),
}

/// Texture paths a material samples (`samplers[*].texture_index`), skipping empty paths.
pub(crate) fn sampled_texture_paths(mtrl: &MtrlFile) -> impl Iterator<Item = &String> {
    mtrl.samplers
        .iter()
        .filter_map(|s| mtrl.texture_paths.get(usize::from(s.texture_index)))
        .filter(|p| !p.is_empty())
}

fn located<T>(
    fast: &FastSqPack,
    items: Vec<(String, T)>,
) -> Vec<(T, String, Option<SqPackLocation>)> {
    let mut jobs: Vec<_> = items
        .into_iter()
        .map(|(path, item)| {
            let loc = fast.locate(&normalize_path(&path));
            (item, path, loc)
        })
        .collect();
    // Read in `.dat` order for locality.
    jobs.sort_by(|a, b| {
        let ka = a.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        let kb = b.2.as_ref().map(|l| (l.dat_path.as_path(), l.offset));
        ka.cmp(&kb)
    });
    jobs
}

fn decode_mtrls(fast: &Arc<FastSqPack>, paths: Vec<String>) -> Vec<(String, MtrlFile)> {
    let jobs = located(fast, paths.into_iter().map(|p| (p, ())).collect());
    let fast = Arc::clone(fast);
    global_worker_pool().map_chunks_background(jobs, move |chunk, pool| {
        chunk
            .into_iter()
            .filter_map(|((), path, loc)| {
                let bytes = fast.read_location(&loc?, pool).ok()?;
                let mtrl = MtrlFile::parse(&bytes).ok()?;
                Some((path, mtrl))
            })
            .collect()
    })
}

fn run_decode_job(
    fast: &FastSqPack,
    job: DecodeJob,
    loc: SqPackLocation,
    pool: &mut crate::assets::SqPackReaderPool,
) -> Option<Decoded> {
    match job {
        DecodeJob::Shpk(path) => {
            let mut clock = StageClock::start();
            let bytes = fast.read_location(&loc, pool).ok()?;
            let read_ms = clock.lap();
            let len = bytes.len() as u64;
            let pkg = ShpkPackage::parse_shared(&path, Arc::from(bytes)).ok()?;
            let parse_ms = clock.lap();
            Some(Decoded::Shpk(Box::new((
                path,
                pkg,
                (len, read_ms, parse_ms),
            ))))
        }
        DecodeJob::Texture(path) => {
            let bytes = fast.read_location(&loc, pool).ok()?;
            Some(Decoded::Texture(path, bytes))
        }
        DecodeJob::Apricot(path) => {
            let bytes = fast.read_location(&loc, pool).ok()?;
            let pkg = ShpkPackage::parse_shared(&path, Arc::from(bytes)).ok()?;
            Some(Decoded::Apricot(path, Box::new(pkg)))
        }
    }
}

fn decode_scene(
    fast: &Arc<FastSqPack>,
    mtrl_paths: Vec<String>,
    with_apricot: bool,
) -> PrefetchedSceneAssets {
    let mtrls = decode_mtrls(fast, mtrl_paths);
    let shpks: BTreeSet<String> = mtrls
        .iter()
        .map(|(_, m)| shpk_full_path(&m.shpk_name))
        .collect();
    let textures: BTreeSet<String> = mtrls
        .iter()
        .flat_map(|(_, m)| sampled_texture_paths(m).cloned())
        .collect();
    let jobs: Vec<(String, DecodeJob)> = shpks
        .into_iter()
        .map(|p| (p.clone(), DecodeJob::Shpk(p)))
        .chain(
            textures
                .into_iter()
                .map(|p| (p.clone(), DecodeJob::Texture(p))),
        )
        .chain(
            ALL_APRICOT_PATHS
                .iter()
                .filter(|_| with_apricot)
                .map(|&p| (p.to_owned(), DecodeJob::Apricot(p.to_owned()))),
        )
        .collect();
    let jobs = located(fast, jobs);
    let fast = Arc::clone(fast);
    let decoded = global_worker_pool().map_chunks_background(jobs, move |chunk, pool| {
        chunk
            .into_iter()
            .filter_map(|(job, _, loc)| run_decode_job(&fast, job, loc?, pool))
            .collect()
    });
    let mut out = PrefetchedSceneAssets {
        mtrls,
        ..PrefetchedSceneAssets::default()
    };
    for item in decoded {
        match item {
            Decoded::Shpk(shpk) => out.shpks.push(*shpk),
            Decoded::Texture(path, bytes) => {
                out.textures.insert(path, bytes);
            }
            Decoded::Apricot(path, pkg) => {
                out.apricot.insert(path, *pkg);
            }
        }
    }
    out
}

impl SceneAssetPrefetch {
    /// Starts decoding `scene`'s materials, shader packages and sampled textures.
    pub fn spawn(assets: &GameAssets, scene: &Scene) -> Self {
        let fast = assets.fast_sqpack();
        let mtrl_paths: Vec<String> = scene
            .prefetch_manifest
            .mtrls
            .iter()
            .map(|e| e.path.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        // Which Apricot kinds are needed is only known after the emitters are built, so every
        // package is parsed speculatively when the scene has any VFX.
        let with_apricot = !scene.vfx_instances.is_empty();
        let handle = thread::Builder::new()
            .name("mirage-scene-prefetch".to_owned())
            .spawn(move || decode_scene(&fast, mtrl_paths, with_apricot));
        if let Err(error) = &handle {
            tracing::debug!(target: "mirage_prism::renderer::load", operation = "scene_prefetch", %error, "Scene prefetch thread unavailable; batches read inline");
        }
        Self {
            handle: Mutex::new(handle.ok()),
        }
    }

    /// Waits for the decode once; later calls (or a failed decode thread) return `None`.
    pub(crate) fn take(&self) -> Option<PrefetchedSceneAssets> {
        let handle = self.handle.lock().ok()?.take()?;
        match handle.join() {
            Ok(assets) => Some(assets),
            Err(_) => {
                tracing::warn!(target: "mirage_prism::renderer::load", operation = "scene_prefetch", "Scene prefetch thread panicked; batches read inline");
                None
            }
        }
    }
}
