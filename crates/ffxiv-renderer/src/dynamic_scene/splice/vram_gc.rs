use std::collections::HashSet;

use crate::renderer::Renderer;

pub(in crate::dynamic_scene) fn gc_gpu_cache_if_needed(
    renderer: &mut Renderer,
    max_tex_bytes: usize,
) {
    let Some(rt) = renderer.scene_gpu.dynamic_scene.as_ref() else {
        return;
    };
    if rt.gpu.total_tex_bytes <= max_tex_bytes {
        return;
    }

    let mut active_mdls: HashSet<String> = HashSet::new();
    let mut active_mtrls: HashSet<(String, bool, bool)> = HashSet::new();
    let mut active_texs: HashSet<String> = HashSet::new();

    for (bi, batch) in renderer.scene_gpu.batches.iter().enumerate() {
        if batch.instances.is_empty() {
            continue;
        }
        if let Some(Some(meta)) = rt.index.batch_meta.get(bi) {
            active_mdls.insert(meta.key.mdl_path.clone());
            active_mtrls.insert((
                meta.key.mtrl_path.clone(),
                meta.key.enable_dither,
                meta.key.movable,
            ));
            for tex in &meta.texture_paths {
                active_texs.insert(tex.clone());
            }
        }
    }
    for (li, light) in renderer.scene_gpu.scene_lights.iter().enumerate() {
        if renderer
            .scene_gpu
            .light_alive
            .get(li)
            .copied()
            .unwrap_or(true)
            && let Some(path) = &light.texture_path
        {
            active_texs.insert(path.clone());
        }
    }
    renderer.vfx.collect_active_texture_paths(&mut active_texs);
    if let Some(chara) = renderer.scene_gpu.characters.as_ref() {
        chara.collect_pinned_asset_paths(&mut active_mdls, &mut active_mtrls, &mut active_texs);
    }

    let mdl_refs: HashSet<&str> = active_mdls.iter().map(String::as_str).collect();
    let mtrl_refs: HashSet<(&str, bool, bool)> = active_mtrls
        .iter()
        .map(|(p, d, m)| (p.as_str(), *d, *m))
        .collect();
    let tex_refs: HashSet<&str> = active_texs.iter().map(String::as_str).collect();

    if let Some(rt) = renderer.scene_gpu.dynamic_scene.as_mut() {
        rt.gpu
            .gc_unreferenced(&mdl_refs, &mtrl_refs, &tex_refs, max_tex_bytes);
    }
}
