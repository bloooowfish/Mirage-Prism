use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::Vec3;

use crate::scene::builder::manifest::{ManifestItem, ManifestSources, build_prefetch_manifest};
use crate::scene::{MdlQuickMeta, SceneMtrlManifestEntry, ScenePrefetchManifest};

struct Item {
    mdl: &'static str,
    overrides: HashMap<usize, String>,
    clip: f32,
    movable: bool,
}

fn meta(paths: &[&str]) -> MdlQuickMeta {
    MdlQuickMeta {
        bg_change_material_index: 0,
        mdl_flags1: 0,
        model_clip_distance: 0.0,
        material_count: paths.len(),
        material_paths: paths.iter().map(|p| (*p).to_string()).collect(),
        bounds_min: Vec3::ZERO,
        bounds_max: Vec3::ONE,
    }
}

/// The previous owned-key implementation, kept as the reference.
fn reference(
    items: &[Item],
    mesh_materials: &HashMap<String, Vec<u16>>,
    metas: &HashMap<String, MdlQuickMeta>,
    procedural: &[&str],
    scene_diag: f32,
) -> ScenePrefetchManifest {
    let mut unique_mdls = BTreeSet::new();
    let mut batch_flags: BTreeMap<(String, String, usize), [bool; 3]> = BTreeMap::new();
    for item in items {
        if !procedural.contains(&item.mdl) {
            unique_mdls.insert(item.mdl.to_string());
        }
        let Some(mesh_mats) = mesh_materials.get(item.mdl) else {
            continue;
        };
        let meta = metas.get(item.mdl);
        let any_clip = item.clip >= 1.0;
        let dither = any_clip && {
            let band = (item.clip * 0.15).clamp(0.5, 3.0);
            item.clip - band <= scene_diag + 4.0
        };
        for (mi, &mat_idx) in mesh_mats.iter().enumerate() {
            let slot = usize::from(mat_idx);
            let resolved = item
                .overrides
                .get(&slot)
                .or_else(|| meta.and_then(|m| m.material_paths.get(slot)));
            let Some(path) = resolved else { continue };
            if path.is_empty() {
                continue;
            }
            let entry = batch_flags
                .entry((path.clone(), item.mdl.to_string(), mi))
                .or_insert([false; 3]);
            entry[0] |= any_clip;
            entry[1] |= dither;
            entry[2] |= item.movable;
        }
    }
    let mut variants = BTreeSet::new();
    for ((path, _, _), [any_clip, bounded_dither, movable]) in batch_flags {
        variants.insert(SceneMtrlManifestEntry {
            path,
            any_clip,
            bounded_dither,
            movable,
        });
    }
    ScenePrefetchManifest {
        mdls: unique_mdls.into_iter().collect(),
        mtrls: variants.into_iter().collect(),
    }
}

#[test]
fn prefetch_manifest_matches_owned_key_reference() {
    let mesh_materials = HashMap::from([
        ("a.mdl".to_string(), vec![0, 1, 0]),
        ("b.mdl".to_string(), vec![1, 2]),
        ("proc.mdl".to_string(), vec![0]),
        ("nometa.mdl".to_string(), vec![0]),
    ]);
    let metas = HashMap::from([
        ("a.mdl".to_string(), meta(&["m/a0.mtrl", "m/a1.mtrl"])),
        ("b.mdl".to_string(), meta(&["m/b0.mtrl", "", "m/a0.mtrl"])),
        ("proc.mdl".to_string(), meta(&["m/p.mtrl"])),
    ]);
    let mut items = Vec::new();
    for i in 0..60u32 {
        let mdl = ["a.mdl", "b.mdl", "proc.mdl", "nometa.mdl", "nomesh.mdl"][(i % 5) as usize];
        let mut overrides = HashMap::new();
        match i % 7 {
            0 => {
                overrides.insert(1, "m/override.mtrl".to_string());
            }
            // An empty override hides the slot instead of falling back to the model's material.
            1 => {
                overrides.insert(0, String::new());
            }
            _ => {}
        }
        items.push(Item {
            mdl,
            overrides,
            clip: [0.0, 0.5, 5.0, 40.0, 400.0][(i % 4) as usize],
            movable: i % 9 == 0,
        });
    }
    let procedural = ["proc.mdl"];
    for scene_diag in [0.0, 30.0, 1000.0] {
        let got = build_prefetch_manifest(
            items.iter().map(|item| ManifestItem {
                mdl_path: item.mdl,
                material_overrides: &item.overrides,
                clip_distance: item.clip,
                movable: item.movable,
            }),
            ManifestSources {
                mesh_materials: &mesh_materials,
                meta: &metas,
            },
            |path| procedural.contains(&path),
            scene_diag,
        );
        let want = reference(&items, &mesh_materials, &metas, &procedural, scene_diag);
        assert_eq!(got.mdls, want.mdls);
        assert_eq!(got.mtrls, want.mtrls);
    }
}
