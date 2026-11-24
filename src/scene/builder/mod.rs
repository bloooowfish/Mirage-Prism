mod animation;
mod context;
mod objects;
mod shared_group;
use crate::assets::env::{WeatherCatalog, ZoneEnvironment};
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path};
use crate::db::{FurnitureRow, StoredHouseInterior};
use crate::scene::lighting::{
    classify_interior_layer, extract_light_post_color_flags, is_chandelier_layer,
};
use crate::scene::sgb::{
    SgbTimelineData, evaluate_layout_timelines, extract_sgb_default_stain,
    extract_shared_group_overrides,
};
use crate::scene::{DrawItem, MdlQuickMeta, Scene, SceneLight, VfxInstance};
use anyhow::{Context, Result, anyhow};
use context::{
    ClientPathCollection, LayerContext, MemberOverrideMap, collect_client_paths_from_layer,
};
pub(super) use context::{InheritanceContext, ItemCustomContext, LayerAction};
use glam::{Mat4, Vec3, Vec4};
use physis::layer::{Layer, LayerEntryData};
use physis::lgb::Lgb;
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct CachedSgb {
    sgb: Sgb,
    common_behavior: Option<String>,
    default_stain_id: u8,
    receives_room_brightness: bool,
    post_color_flags: HashMap<u32, [u8; 4]>,
    timelines: SgbTimelineData,
    member_overrides: HashMap<u32, MemberOverrideMap>,
}

pub(super) struct SceneBuilder<'a> {
    pub assets: &'a mut GameAssets,
    pub draw_items: Vec<DrawItem>,
    pub point_lights: Vec<SceneLight>,
    vfx_instances: Vec<VfxInstance>,
    behavior_cache: crate::scene::obsb::BehaviorCache,
    mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    mdl_mesh_materials: HashMap<String, Vec<u16>>,
    sgb_cache: HashMap<(String, u8, bool), CachedSgb>,
    bounds_min: Vec3,
    bounds_max: Vec3,
    invisible_bg_parts: usize,
    light_clips: crate::assets::light_clip::LightClipTable,
}

impl<'a> SceneBuilder<'a> {
    pub(super) fn new(assets: &'a mut GameAssets) -> Self {
        Self {
            assets,
            draw_items: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            behavior_cache: Default::default(),
            mdl_meta_cache: HashMap::new(),
            mdl_mesh_materials: HashMap::new(),
            sgb_cache: HashMap::new(),
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            invisible_bg_parts: 0,
            light_clips: Default::default(),
        }
    }

    pub(super) fn finish(
        self,
        territory_id: u16,
        default_light_level: u8,
        default_enable_ssao: bool,
        env: ZoneEnvironment,
        summary: String,
    ) -> Scene {
        let (bounds_min, bounds_max) = if self.bounds_min.x.is_finite() {
            (self.bounds_min, self.bounds_max)
        } else {
            (Vec3::splat(-10.0), Vec3::splat(10.0))
        };
        let scene_diag = (bounds_max - bounds_min).length();
        let weather_catalog = WeatherCatalog::from_env_and_names(&env, &self.assets.weather_names);
        let mut unique_mdls = BTreeSet::new();
        let mut batch_flags: BTreeMap<(String, String, usize), [bool; 3]> = BTreeMap::new();
        for item in &self.draw_items {
            unique_mdls.insert(item.mdl_path.clone());
            let Some(mesh_mats) = self.mdl_mesh_materials.get(&item.mdl_path) else {
                continue;
            };
            let meta = self.mdl_meta_cache.get(&item.mdl_path);
            let item_any_clip = item.clip_distance >= 1.0;
            let item_bounded_dither = item_any_clip && {
                let fade_band = (item.clip_distance * 0.15).clamp(0.5, 3.0);
                item.clip_distance - fade_band <= scene_diag + 4.0
            };
            let item_movable = !item.anim_chain.is_empty();
            for (mi, &mat_idx) in mesh_mats.iter().enumerate() {
                let slot = usize::from(mat_idx);
                let resolved = item
                    .material_overrides
                    .get(&slot)
                    .or_else(|| meta.and_then(|m| m.material_paths.get(slot)));
                let Some(mtrl_path) = resolved else {
                    continue;
                };
                if mtrl_path.is_empty() {
                    continue;
                }
                let entry = batch_flags
                    .entry((mtrl_path.clone(), item.mdl_path.clone(), mi))
                    .or_insert([false; 3]);
                entry[0] |= item_any_clip;
                entry[1] |= item_bounded_dither;
                entry[2] |= item_movable;
            }
        }
        let mut unique_mtrl_variants = BTreeSet::new();
        for ((mtrl_path, _, _), [any_clip, bounded_dither, movable]) in batch_flags {
            unique_mtrl_variants.insert(crate::assets::SceneMtrlManifestEntry {
                path: mtrl_path,
                any_clip,
                bounded_dither,
                movable,
            });
        }
        self.assets.set_scene_prefetch_manifest(
            unique_mdls.into_iter().collect(),
            unique_mtrl_variants.into_iter().collect(),
        );
        Scene {
            draw_items: self.draw_items,
            point_lights: self.point_lights,
            vfx_instances: self.vfx_instances,
            env,
            weather_catalog,
            bounds_min,
            bounds_max,
            territory_id,
            default_light_level,
            default_enable_ssao,
            invisible_bg_parts: self.invisible_bg_parts,
            summary,
            mdl_meta_cache: self.mdl_meta_cache,
        }
    }

    pub(super) fn load_light_clips(&mut self, path: Option<&str>, housing: bool) {
        self.light_clips =
            crate::assets::light_clip::LightClipTable::load(self.assets, path, housing);
    }

    pub(super) fn load_territory_lgb(
        &mut self,
        lgb: &Lgb,
        lgb_bytes: &[u8],
        interior: &StoredHouseInterior,
        sgb_state: u8,
    ) -> Result<()> {
        let post_color_flags = extract_light_post_color_flags(lgb_bytes);
        let sg_overrides = extract_shared_group_overrides(lgb_bytes);
        let mut client_paths = ClientPathCollection::default();
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                collect_client_paths_from_layer(layer, &mut client_paths);
            }
        }
        let mut custom = ItemCustomContext {
            material_item_key: 0,
            aquarium: None,
            sgb_state,
        };
        for chunk in &lgb.chunks {
            for layer in &chunk.layers {
                let layer_name = layer.header.name.value.as_str();
                // BG_018 in h1i3 is the hidden env_room cubemap capture room at y = -15
                if layer_name == "BG_018" {
                    continue;
                }
                let layer_action = classify_interior_layer(self.assets, layer_name, interior);
                let is_chandelier = is_chandelier_layer(layer_name);
                self.process_layer(
                    layer,
                    &LayerContext {
                        inherited: InheritanceContext {
                            is_chandelier,
                            ..InheritanceContext::root(Mat4::IDENTITY, 0, None, layer_name)
                        },
                        stain_linear: [1.0; 3],
                        action: &layer_action,
                        fixtures: Some(interior),
                        common_behavior: None,
                        post_color_flags: &post_color_flags,
                        timelines: None,
                        child_sg_overrides: &sg_overrides,
                        member_overrides: None,
                        client_paths: &client_paths,
                    },
                    &mut custom,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn load_furniture(&mut self, rows: &[FurnitureRow], sgb_state: u8) -> Result<()> {
        for (idx, row) in rows.iter().enumerate() {
            let Some(entry) = self.assets.furniture.get(&row.catalog_id) else {
                eprintln!(
                    "[scene] warning: furniture slot={} item={} catalog={} has no SGB path",
                    row.slot, row.item_id, row.catalog_id
                );
                continue;
            };
            // The permit SGB is a placement proxy. Its employment NPC is a separate actor.
            if entry.employment_npc_list_id().is_some() {
                continue;
            }
            let sgb_path = entry.sgb_path();
            let world = Mat4::from_translation(Vec3::from_array(row.pos))
                * Mat4::from_rotation_y(row.rotation);
            let mut custom = ItemCustomContext::from_furniture_row(self.assets, row, sgb_state);

            if let Err(err) = self.instantiate_sgb(
                &sgb_path,
                &mut custom,
                InheritanceContext::root(
                    world,
                    row.stain,
                    Some(idx as u32),
                    &format!("furn:{}:{}", row.slot, row.item_id),
                ),
                None,
            ) {
                eprintln!(
                    "[scene] warning: failed furniture {} ({sgb_path}): {err:#}",
                    row.item_id
                );
            }
        }
        Ok(())
    }

    fn process_layer(
        &mut self,
        layer: &Layer,
        ctx: &LayerContext<'_>,
        custom: &mut ItemCustomContext,
    ) -> Result<()> {
        if ctx.inherited.depth <= 8 {
            let bindings =
                self.behavior_cache
                    .background_parts(self.assets, layer, ctx.common_behavior);
            let mut local_meshes = Vec::new();
            let mut local_lights = Vec::new();
            for obj in &layer.objects {
                let draw_index = self.draw_items.len();
                let light_index = self.point_lights.len();
                self.process_instance(obj, ctx, custom, bindings.get(&obj.instance_id))?;
                // Nested SGBs resolve their own siblings during recursive traversal.
                if ctx.timelines.is_some() {
                    match &obj.data {
                        LayerEntryData::BgPart(_) if self.draw_items.len() > draw_index => {
                            local_meshes.push(draw_index)
                        }
                        LayerEntryData::Light(_)
                            if self
                                .point_lights
                                .get(light_index)
                                .is_some_and(|l| l.follows_directional_light) =>
                        {
                            local_lights.push(light_index)
                        }
                        _ => {}
                    }
                }
            }
            if let [light] = local_lights.as_slice() {
                for mesh in local_meshes {
                    self.draw_items[mesh].shaft_light = Some(*light);
                }
            }
        }
        Ok(())
    }

    pub(in crate::scene) fn instantiate_sgb(
        &mut self,
        sgb_path: &str,
        custom: &mut ItemCustomContext,
        inherited: InheritanceContext<'_>,
        parent_member_overrides: Option<&MemberOverrideMap>,
    ) -> Result<()> {
        let InheritanceContext {
            stain_id,
            depth,
            tag_prefix,
            ..
        } = inherited;
        if depth > 8 {
            return Ok(());
        }
        let sgb_path = normalize_path(sgb_path);
        // Apply global `--sgb-state` only at the root SGB so nested child SGBs keep auto-play timelines.
        let eff_sgb_state = if depth == 0 { custom.sgb_state } else { 0 };
        let placed_root = depth == 0 && inherited.is_furniture;
        let cache_key = (sgb_path.clone(), eff_sgb_state, placed_root);
        if !self.sgb_cache.contains_key(&cache_key) {
            let bytes = self
                .assets
                .read_bytes(&sgb_path)
                .with_context(|| format!("Failed reading SGB {sgb_path}"))?;
            let parsed = Sgb::from_existing(Platform::Win32, &bytes)
                .map_err(|e| anyhow!("Failed parsing SGB {sgb_path}: {e:?}"))?;
            let default_stain_id = extract_sgb_default_stain(&bytes);
            let flags = extract_light_post_color_flags(&bytes);
            let timelines = evaluate_layout_timelines(&bytes, eff_sgb_state, placed_root);
            let member_overrides = extract_shared_group_overrides(&bytes);
            self.sgb_cache.insert(
                cache_key.clone(),
                CachedSgb {
                    sgb: parsed,
                    common_behavior: crate::scene::obsb::common_path(&bytes).map(str::to_owned),
                    default_stain_id,
                    receives_room_brightness: crate::scene::sgb::sgb_receives_room_brightness(
                        &bytes,
                    ),
                    post_color_flags: flags,
                    timelines,
                    member_overrides,
                },
            );
        }

        // Remove briefly to satisfy borrow checker while recursing
        let cached = self.sgb_cache.remove(&cache_key).unwrap();
        let eff_stain_id = if stain_id != 0 {
            stain_id
        } else {
            cached.default_stain_id
        };
        let eff_stain_linear = self.assets.stain_rgb(eff_stain_id);
        // BrightDisp updates direct layout BG parts. For placed groups the root's
        // housing flag gates the whole BG/SG child traversal (0x1406F94C0, 0x140702E90).
        let receives_room_brightness = if placed_root {
            cached.receives_room_brightness
        } else {
            inherited.receives_room_brightness
        };
        let mut client_paths = ClientPathCollection::default();
        for section in &cached.sgb.sections {
            for lg in &section.layer_groups {
                for layer in &lg.layers {
                    collect_client_paths_from_layer(layer, &mut client_paths);
                }
            }
        }
        if depth == 0
            && let Some(aq) = &mut custom.aquarium
            && aq.fish_markers.is_empty()
        {
            for section in &cached.sgb.sections {
                for lg in &section.layer_groups {
                    for layer in &lg.layers {
                        for obj in &layer.objects {
                            if matches!(obj.data, LayerEntryData::PositionMarker(_)) {
                                aq.fish_markers.push(Vec3::from(obj.transform.translation));
                            }
                        }
                    }
                }
            }
        }

        let res = (|| -> Result<()> {
            for section in &cached.sgb.sections {
                for lg in &section.layer_groups {
                    for layer in &lg.layers {
                        let sub_tag = if layer.header.name.value.is_empty() {
                            tag_prefix.to_string()
                        } else {
                            format!("{tag_prefix}/{}", layer.header.name.value)
                        };
                        self.process_layer(
                            layer,
                            &LayerContext {
                                inherited: InheritanceContext {
                                    stain_id: eff_stain_id,
                                    receives_room_brightness,
                                    tag_prefix: &sub_tag,
                                    ..inherited
                                },
                                stain_linear: eff_stain_linear,
                                action: &LayerAction::None,
                                fixtures: None,
                                common_behavior: cached.common_behavior.as_deref(),
                                post_color_flags: &cached.post_color_flags,
                                timelines: Some(&cached.timelines),
                                child_sg_overrides: &cached.member_overrides,
                                member_overrides: parent_member_overrides,
                                client_paths: &client_paths,
                            },
                            custom,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        self.sgb_cache.insert(cache_key, cached);
        res
    }

    fn ensure_mdl_meta(&mut self, mdl_path: &str) -> Result<Option<MdlQuickMeta>> {
        if let Some(m) = self.mdl_meta_cache.get(mdl_path) {
            return Ok(Some(MdlQuickMeta {
                bg_change_material_index: m.bg_change_material_index,
                mdl_flags1: m.mdl_flags1,
                model_clip_distance: m.model_clip_distance,
                material_count: m.material_count,
                material_paths: m.material_paths.clone(),
                bounds_min: m.bounds_min,
                bounds_max: m.bounds_max,
            }));
        }
        let Some(bytes) = self.assets.try_read_uncached(mdl_path) else {
            return Ok(None);
        };
        let raw =
            RawMdl::parse_meta_only(&bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
        let mut resolved_mats = Vec::with_capacity(raw.material_names.len());
        for name in &raw.material_names {
            resolved_mats.push(resolve_mdl_material_path(self.assets, mdl_path, name));
        }
        let meta = MdlQuickMeta {
            bg_change_material_index: raw.bg_change_material_index,
            mdl_flags1: raw.flags1,
            model_clip_distance: raw.model_clip_distance,
            material_count: raw.material_names.len(),
            material_paths: resolved_mats,
            bounds_min: raw.bounds_min,
            bounds_max: raw.bounds_max,
        };
        self.mdl_mesh_materials
            .insert(mdl_path.to_string(), raw.mesh_material_indices);
        self.mdl_meta_cache.insert(
            mdl_path.to_string(),
            MdlQuickMeta {
                bg_change_material_index: meta.bg_change_material_index,
                mdl_flags1: meta.mdl_flags1,
                model_clip_distance: meta.model_clip_distance,
                material_count: meta.material_count,
                material_paths: meta.material_paths.clone(),
                bounds_min: meta.bounds_min,
                bounds_max: meta.bounds_max,
            },
        );
        Ok(Some(meta))
    }

    fn expand_bounds(&mut self, world: Mat4, bmin: Vec3, bmax: Vec3) {
        if !bmin.is_finite() || !bmax.is_finite() {
            return;
        }
        for ix in 0..2 {
            for iy in 0..2 {
                for iz in 0..2 {
                    let c = Vec4::new(
                        if ix == 0 { bmin.x } else { bmax.x },
                        if iy == 0 { bmin.y } else { bmax.y },
                        if iz == 0 { bmin.z } else { bmax.z },
                        1.0,
                    );
                    let w = (world * c).truncate();
                    self.bounds_min = self.bounds_min.min(w);
                    self.bounds_max = self.bounds_max.max(w);
                }
            }
        }
    }
}

fn fallback_fish_offset(target_sgb: &str, slot_idx: usize) -> Vec3 {
    if target_sgb.contains("/ll/") {
        const LL_OFFSETS: [Vec3; 4] = [
            Vec3::new(-2.04, 2.25, 0.0),
            Vec3::new(0.0, 1.94, -0.63),
            Vec3::new(-0.10, 1.13, 0.58),
            Vec3::new(1.87, 1.02, 0.07),
        ];
        LL_OFFSETS[slot_idx % LL_OFFSETS.len()]
    } else if target_sgb.contains("/la/") {
        Vec3::new(0.0, 1.15, 0.0)
    } else if target_sgb.contains("/mi/") {
        Vec3::new(0.0, 0.75, 0.0)
    } else {
        Vec3::new(0.0, 0.45, 0.0)
    }
}

pub fn resolve_mdl_material_path(
    assets: &mut GameAssets,
    mdl_path: &str,
    mat_name: &str,
) -> String {
    let trimmed = mat_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.contains('/') && !trimmed.starts_with('/') {
        return normalize_path(trimmed);
    }
    let suffix = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let norm_mdl = normalize_path(mdl_path);
    if let Some((mdl_dir, _)) = norm_mdl.rsplit_once('/') {
        if let Some((parent_dir, _leaf_dir)) = mdl_dir.rsplit_once('/') {
            let candidate = format!("{parent_dir}/material{suffix}");
            if assets.exists(&candidate) {
                return candidate;
            }
        }
        let sibling = format!("{mdl_dir}/material{suffix}");
        if assets.exists(&sibling) {
            return sibling;
        }
        return format!(
            "{}/material{suffix}",
            mdl_dir.rsplit_once('/').map(|(p, _)| p).unwrap_or(mdl_dir)
        );
    }
    suffix.trim_start_matches('/').to_string()
}
