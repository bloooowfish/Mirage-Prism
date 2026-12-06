//! Parallel read-ahead of SGB trees and their BG models before a serial traversal.
//!
//! `instantiate_sgb` meets every SGB and `.mdl` one at a time, and each model-meta cache miss
//! reads and inflates a whole MDL on the build thread. Placed furniture (hundreds of SGBs) spends
//! most of its scene-build time there. `SceneBuilder::prefetch_sgb_trees` walks the referenced
//! SGB trees level by level on the worker pool, caches the SGB bytes, then reads every referenced
//! BG model in parallel into `GameAssets`' MDL staging. The traversal itself is unchanged: it
//! finds the bytes cached (SGB) or staged (MDL), and the GPU model upload later takes the same
//! staged MDL bytes.
//!
//! The walk follows raw `SharedGroup` paths; hooks may redirect a few groups during the real
//! traversal, which then simply reads those on demand.

use std::collections::HashSet;
use std::sync::Arc;

use physis::layer::{Layer, LayerEntryData};
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};

use super::SceneBuilder;
use crate::assets::{SqPackReaderPool, global_worker_pool, normalize_path};

/// Deepest SGB nesting `instantiate_sgb` traverses (it returns early once `depth > 8`).
pub const MAX_SGB_DEPTH: usize = 8;

/// BG model and child SGB paths referenced directly by one SGB.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SgbRefs {
    pub mdls: Vec<String>,
    pub child_sgbs: Vec<String>,
}

/// Collects normalized BG model and shared-group paths from every layer of `sgb`.
#[must_use]
pub fn collect_sgb_refs(sgb: &Sgb) -> SgbRefs {
    let mut refs = SgbRefs::default();
    for section in &sgb.sections {
        for group in &section.layer_groups {
            collect_layer_refs(&group.layers, &mut refs);
        }
    }
    refs
}

/// Appends the normalized BG model and shared-group paths referenced by `layers` to `refs`,
/// skipping paths already listed and keeping first-seen order. A territory LGB references a few
/// hundred unique paths from tens of thousands of objects, so repeats are filtered by raw path
/// before normalizing and by a set rather than a scan of the list.
pub fn collect_layer_refs(layers: &[Layer], refs: &mut SgbRefs) {
    let mut raw_mdls: HashSet<&str> = HashSet::new();
    let mut raw_sgbs: HashSet<&str> = HashSet::new();
    let mut seen_mdls: HashSet<String> = refs.mdls.iter().cloned().collect();
    let mut seen_sgbs: HashSet<String> = refs.child_sgbs.iter().cloned().collect();
    for layer in layers {
        for obj in &layer.objects {
            let (raw, raw_seen, out, seen) = match &obj.data {
                LayerEntryData::BgPart(bg) => (
                    bg.asset_path.value.as_str(),
                    &mut raw_mdls,
                    &mut refs.mdls,
                    &mut seen_mdls,
                ),
                LayerEntryData::SharedGroup(sg) => (
                    sg.asset_path.value.as_str(),
                    &mut raw_sgbs,
                    &mut refs.child_sgbs,
                    &mut seen_sgbs,
                ),
                _ => continue,
            };
            if !raw_seen.insert(raw) {
                continue;
            }
            let path = normalize_path(raw);
            if !path.is_empty() && seen.insert(path.clone()) {
                out.push(path);
            }
        }
    }
}

/// Breadth-first walk over SGB references. `fetch` resolves one whole level (so it can run in
/// parallel) and returns the refs of every SGB it could read. Each SGB is fetched once, levels
/// stop after `max_depth`, and the result lists unique model paths in discovery order.
pub fn walk_sgb_tree<F>(roots: &[String], max_depth: usize, mut fetch: F) -> Vec<String>
where
    F: FnMut(Vec<String>) -> Vec<SgbRefs>,
{
    let mut seen_sgbs: HashSet<String> = HashSet::new();
    let mut seen_mdls: HashSet<String> = HashSet::new();
    let mut mdls = Vec::new();
    let mut level: Vec<String> = Vec::new();
    for root in roots {
        let root = normalize_path(root);
        if !root.is_empty() && seen_sgbs.insert(root.clone()) {
            level.push(root);
        }
    }
    for _ in 0..=max_depth {
        if level.is_empty() {
            break;
        }
        let mut next = Vec::new();
        for refs in fetch(std::mem::take(&mut level)) {
            for mdl in refs.mdls {
                if seen_mdls.insert(mdl.clone()) {
                    mdls.push(mdl);
                }
            }
            for child in refs.child_sgbs {
                if seen_sgbs.insert(child.clone()) {
                    next.push(child);
                }
            }
        }
        level = next;
    }
    mdls
}

/// One SGB read on the pool: `None` bytes mean it was already raw-cached on the build thread.
struct FetchedSgb {
    path: String,
    read_bytes: Option<Arc<[u8]>>,
    refs: SgbRefs,
}

impl SceneBuilder<'_> {
    /// Reads the SGB trees under `roots` and all of their BG models on the worker pool, caching
    /// SGB bytes and staging MDL bytes for the serial traversal. Read failures are ignored here;
    /// the traversal repeats them and reports as usual.
    pub fn prefetch_sgb_trees(&mut self, roots: &[String]) {
        self.prefetch_refs(SgbRefs {
            mdls: Vec::new(),
            child_sgbs: roots.to_vec(),
        });
    }

    /// Like `prefetch_sgb_trees`, starting from layers that reference models and SGBs directly
    /// (a territory LGB).
    pub fn prefetch_layer_trees(&mut self, layers: &[&[Layer]]) {
        let mut refs = SgbRefs::default();
        for group in layers {
            collect_layer_refs(group, &mut refs);
        }
        self.prefetch_refs(refs);
    }

    fn prefetch_refs(&mut self, direct: SgbRefs) {
        let roots = direct.child_sgbs;
        let fast = self.assets.fast_sqpack();
        let mut fetched_sgbs: Vec<(String, Arc<[u8]>)> = Vec::new();
        let nested = walk_sgb_tree(&roots, MAX_SGB_DEPTH, |level| {
            let tasks: Vec<_> = level
                .into_iter()
                .map(|path| {
                    let cached = self.assets.raw_cached(&path);
                    let fast = Arc::clone(&fast);
                    move |pool: &mut SqPackReaderPool| -> Option<FetchedSgb> {
                        let (bytes, read_bytes) = match cached {
                            Some(bytes) => (bytes, None),
                            None => {
                                let bytes: Arc<[u8]> =
                                    fast.read_with_pool(&path, pool).ok()?.into();
                                (Arc::clone(&bytes), Some(bytes))
                            }
                        };
                        let sgb = Sgb::from_existing(Platform::Win32, &bytes).ok()?;
                        let refs = collect_sgb_refs(&sgb);
                        Some(FetchedSgb {
                            path,
                            read_bytes,
                            refs,
                        })
                    }
                })
                .collect();
            global_worker_pool()
                .run_all(tasks)
                .into_iter()
                .flatten()
                .map(|fetched| {
                    if let Some(bytes) = fetched.read_bytes {
                        fetched_sgbs.push((fetched.path, bytes));
                    }
                    fetched.refs
                })
                .collect()
        });
        for (path, bytes) in fetched_sgbs {
            self.assets.cache_raw_bytes(&path, bytes);
        }
        let mut mdls = direct.mdls;
        let mut seen: HashSet<String> = mdls.iter().cloned().collect();
        for mdl in nested {
            if seen.insert(mdl.clone()) {
                mdls.push(mdl);
            }
        }
        self.stage_models(mdls);
    }

    /// Reads models that are neither meta-cached nor staged yet and stages their bytes.
    fn stage_models(&mut self, mdls: Vec<String>) {
        let todo: Vec<String> = mdls
            .into_iter()
            .filter(|m| {
                !self.mdl_meta_cache.as_ref().contains_key(m) && !self.assets.is_mdl_staged(m)
            })
            .collect();
        if todo.is_empty() {
            return;
        }
        let fast = self.assets.fast_sqpack();
        let read = global_worker_pool().map_chunks(todo, move |chunk, pool| {
            chunk
                .into_iter()
                .filter_map(|path| {
                    let bytes: Arc<[u8]> = fast.read_with_pool(&path, pool).ok()?.into();
                    Some((path, bytes))
                })
                .collect()
        });
        for (path, bytes) in read {
            // Past the staging budget the remaining models are read on demand as before.
            self.assets.stage_mdl_bytes(&path, bytes);
        }
    }
}
