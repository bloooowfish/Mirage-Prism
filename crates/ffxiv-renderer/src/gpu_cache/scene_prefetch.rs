//! Device-free decode of a scene's materials, shader packages and textures.
//!
//! `build_prepared_batches` reads MTRLs, then ShPks, then textures, each behind a barrier and
//! only after the D3D11 device and the fixed passes exist. None of those reads needs the device,
//! so the app starts [`SceneAssetPrefetch`] as soon as `Scene::build` returns: it decodes on the
//! worker pool's background lane (foreground startup work keeps priority) while the device is
//! joined and the renderer initializes, and the batch build adopts the results.
//!
//! Textures are read speculatively for every texture a material samples. Pass selection later
//! picks the ones that are uploaded; unused bytes are dropped once the batches are built.
//!
//! The batch build only needs the decode after it has loaded models and grouped draw items, so it
//! waits for it there ([`SceneAssetPrefetch::take`]) rather than before it starts. The VFX Apricot
//! packages, needed later still by `VfxRenderer::new`, are parsed after the scene decode is handed
//! over and collected separately ([`SceneAssetPrefetch::take_apricot`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{self, Receiver};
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
}

/// Parsed Apricot (VFX) packages by path.
pub(crate) type PrefetchedApricot = HashMap<String, ShpkPackage>;

/// Background decode started right after `Scene::build` (see module docs).
pub struct SceneAssetPrefetch {
    /// Scene decode, sent by the decode thread before it parses the Apricot packages.
    scene: Mutex<Option<Receiver<PrefetchedSceneAssets>>>,
    /// The decode thread; its result is the Apricot packages (empty for scenes without VFX).
    apricot: Mutex<Option<JoinHandle<PrefetchedApricot>>>,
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

fn decode_scene(fast: &Arc<FastSqPack>, mtrl_paths: Vec<String>) -> PrefetchedSceneAssets {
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
            // Apricot jobs are only queued by `decode_apricot`.
            Decoded::Apricot(..) => {}
        }
    }
    out
}

fn decode_apricot(fast: &Arc<FastSqPack>) -> PrefetchedApricot {
    let jobs: Vec<(String, DecodeJob)> = ALL_APRICOT_PATHS
        .iter()
        .map(|&p| (p.to_owned(), DecodeJob::Apricot(p.to_owned())))
        .collect();
    let jobs = located(fast, jobs);
    let fast = Arc::clone(fast);
    let decoded = global_worker_pool().map_chunks_background(jobs, move |chunk, pool| {
        chunk
            .into_iter()
            .filter_map(|(job, _, loc)| run_decode_job(&fast, job, loc?, pool))
            .collect()
    });
    decoded
        .into_iter()
        .filter_map(|item| match item {
            Decoded::Apricot(path, pkg) => Some((path, *pkg)),
            Decoded::Shpk(_) | Decoded::Texture(..) => None,
        })
        .collect()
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
        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("mirage-scene-prefetch".to_owned())
            .spawn(move || {
                // A dropped receiver only means the batch build no longer wants the decode.
                let _ = tx.send(decode_scene(&fast, mtrl_paths));
                if with_apricot {
                    decode_apricot(&fast)
                } else {
                    PrefetchedApricot::new()
                }
            });
        let (scene, apricot) = match handle {
            Ok(handle) => (Some(rx), Some(handle)),
            Err(error) => {
                tracing::debug!(target: "mirage_prism::renderer::load", operation = "scene_prefetch", %error, "Scene prefetch thread unavailable; batches read inline");
                (None, None)
            }
        };
        Self {
            scene: Mutex::new(scene),
            apricot: Mutex::new(apricot),
        }
    }

    /// Waits for the scene decode once; later calls (or a failed decode thread) return `None`.
    pub(crate) fn take(&self) -> Option<PrefetchedSceneAssets> {
        let rx = self.scene.lock().ok()?.take()?;
        // The sender is dropped without sending only when the decode thread panicked.
        let assets = rx.recv().ok();
        if assets.is_none() {
            tracing::warn!(target: "mirage_prism::renderer::load", operation = "scene_prefetch", "Scene prefetch thread panicked; batches read inline");
        }
        assets
    }

    /// Waits for the Apricot packages once; later calls (or a failed decode thread) return `None`.
    pub(crate) fn take_apricot(&self) -> Option<PrefetchedApricot> {
        let handle = self.apricot.lock().ok()?.take()?;
        match handle.join() {
            Ok(apricot) => Some(apricot),
            Err(_) => {
                tracing::warn!(target: "mirage_prism::renderer::load", operation = "scene_prefetch", "Apricot prefetch panicked; VFX shaders load inline");
                None
            }
        }
    }
}
