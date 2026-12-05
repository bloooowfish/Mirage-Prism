//! Model and material prefetch manifest built at the end of a scene build.
//!
//! An outdoor territory has about 74k draw items over a few hundred models, so the per-item work
//! keys on borrowed paths and only the unique results are copied into the owned, sorted manifest.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::{MdlQuickMeta, SceneMtrlManifestEntry, ScenePrefetchManifest};

/// The parts of a draw item the manifest reads.
#[derive(Clone, Copy)]
pub struct ManifestItem<'a> {
    pub mdl_path: &'a str,
    pub material_overrides: &'a HashMap<usize, String>,
    pub clip_distance: f32,
    pub movable: bool,
}

/// Per-model tables the manifest resolves materials from.
#[derive(Clone, Copy)]
pub struct ManifestSources<'a> {
    pub mesh_materials: &'a HashMap<String, Vec<u16>>,
    pub meta: &'a HashMap<String, MdlQuickMeta>,
}

/// Unique non-procedural models (sorted) and unique material variants (sorted), where a variant
/// ORs the clip, bounded-dither and movable flags of every `(material, model, mesh)` use.
pub fn build_prefetch_manifest<'a>(
    items: impl IntoIterator<Item = ManifestItem<'a>>,
    sources: ManifestSources<'a>,
    is_procedural: impl Fn(&str) -> bool,
    scene_diag: f32,
) -> ScenePrefetchManifest {
    let mut unique_mdls: HashSet<&'a str> = HashSet::new();
    let mut batch_flags: HashMap<(&'a str, &'a str, usize), [bool; 3]> = HashMap::new();
    for item in items {
        if !is_procedural(item.mdl_path) {
            unique_mdls.insert(item.mdl_path);
        }
        let Some(mesh_mats) = sources.mesh_materials.get(item.mdl_path) else {
            continue;
        };
        let meta = sources.meta.get(item.mdl_path);
        let any_clip = item.clip_distance >= 1.0;
        let bounded_dither = any_clip && {
            let fade_band = (item.clip_distance * 0.15).clamp(0.5, 3.0);
            item.clip_distance - fade_band <= scene_diag + 4.0
        };
        for (mesh, &mat_idx) in mesh_mats.iter().enumerate() {
            let slot = usize::from(mat_idx);
            let resolved = item
                .material_overrides
                .get(&slot)
                .or_else(|| meta.and_then(|m| m.material_paths.get(slot)));
            let Some(mtrl_path) = resolved.filter(|p| !p.is_empty()) else {
                continue;
            };
            let entry = batch_flags
                .entry((mtrl_path.as_str(), item.mdl_path, mesh))
                .or_insert([false; 3]);
            entry[0] |= any_clip;
            entry[1] |= bounded_dither;
            entry[2] |= item.movable;
        }
    }
    let mdls: BTreeSet<&str> = unique_mdls.into_iter().collect();
    let mtrls: BTreeSet<SceneMtrlManifestEntry> = batch_flags
        .into_iter()
        .map(
            |((path, _, _), [any_clip, bounded_dither, movable])| SceneMtrlManifestEntry {
                path: path.to_owned(),
                any_clip,
                bounded_dither,
                movable,
            },
        )
        .collect();
    ScenePrefetchManifest {
        mdls: mdls.into_iter().map(str::to_owned).collect(),
        mtrls: mtrls.into_iter().collect(),
    }
}
