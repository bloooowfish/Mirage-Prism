use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use glam::{Affine3A, Mat4, Vec3, Vec4};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{InstanceObject, Layer, LayerEntryData, ShadowMode};
use physis::lgb::Lgb;
use physis::sgb::Sgb;

use super::lighting::{
    classify_interior_layer, convert_light, extract_light_post_color_flags, is_chandelier_layer,
};
use super::sgb_timeline::{
    SgbInitialState, evaluate_sgb_initial_state, extract_shared_group_overrides,
};
use super::{DrawItem, MdlQuickMeta, Scene, SceneLight, VfxInstance};
use crate::assets::env::ZoneEnvironment;
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path};
use crate::db::{FurnitureRow, StoredHouseInterior};

pub(super) enum LayerAction {
    None,
    OverrideBgChangeMtrl(String),
    ReplaceChandelierSgb(String),
    CustomFurnitureMtrl(u16),
}

type MemberOverrideMap = HashMap<u32, bool>;

struct CachedSgb {
    sgb: Sgb,
    post_color_flags: HashMap<u32, [u8; 4]>,
    initial_state: SgbInitialState,
    member_overrides: HashMap<u32, MemberOverrideMap>,
}

pub(super) struct SceneBuilder<'a> {
    pub assets: &'a mut GameAssets,
    pub draw_items: Vec<DrawItem>,
    pub point_lights: Vec<SceneLight>,
    vfx_instances: Vec<VfxInstance>,
    mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    sgb_cache: HashMap<String, CachedSgb>,
    bounds_min: Vec3,
    bounds_max: Vec3,
    invisible_bg_parts: usize,
}

impl<'a> SceneBuilder<'a> {
    pub(super) fn new(assets: &'a mut GameAssets) -> Self {
        Self {
            assets,
            draw_items: Vec::new(),
            point_lights: Vec::new(),
            vfx_instances: Vec::new(),
            mdl_meta_cache: HashMap::new(),
            sgb_cache: HashMap::new(),
            bounds_min: Vec3::splat(f32::INFINITY),
            bounds_max: Vec3::splat(f32::NEG_INFINITY),
            invisible_bg_parts: 0,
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
        Scene {
            draw_items: self.draw_items,
            point_lights: self.point_lights,
            vfx_instances: self.vfx_instances,
            env,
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

    pub(super) fn load_territory_lgb(
        &mut self,
        lgb: &Lgb,
        lgb_bytes: &[u8],
        interior: &StoredHouseInterior,
    ) -> Result<()> {
        let post_color_flags = extract_light_post_color_flags(lgb_bytes);
        let sg_overrides = extract_shared_group_overrides(lgb_bytes);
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
                    Mat4::IDENTITY,
                    [1.0, 1.0, 1.0],
                    &layer_action,
                    &post_color_flags,
                    None,
                    &sg_overrides,
                    None,
                    false,
                    is_chandelier,
                    layer_name,
                    0,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn load_furniture(&mut self, rows: &[FurnitureRow]) -> Result<()> {
        for row in rows {
            let Some(sgb_path) = self.assets.furniture_sgb_path(row.catalog_id) else {
                eprintln!(
                    "[scene] warning: furniture slot={} item={} catalog={} has no SGB path",
                    row.slot, row.item_id, row.catalog_id
                );
                continue;
            };
            let world = Mat4::from_translation(Vec3::from_array(row.pos))
                * Mat4::from_rotation_y(row.rotation);
            let stain_linear = self.assets.stain_rgb(row.stain);
            let custom_mat_key = if row.material_item_key != 0 {
                Some(row.material_item_key)
            } else {
                None
            };

            if let Err(err) = self.instantiate_sgb(
                &sgb_path,
                world,
                stain_linear,
                custom_mat_key,
                true,
                false,
                &format!("furn:{}:{}", row.slot, row.item_id),
                0,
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

    #[allow(clippy::too_many_arguments)]
    fn process_layer(
        &mut self,
        layer: &Layer,
        parent_world: Mat4,
        stain_linear: [f32; 3],
        action: &LayerAction,
        post_color_flags: &HashMap<u32, [u8; 4]>,
        sgb_state: Option<&SgbInitialState>,
        child_sg_overrides: &HashMap<u32, MemberOverrideMap>,
        member_overrides: Option<&MemberOverrideMap>,
        is_furniture: bool,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
    ) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        for obj in &layer.objects {
            let local = Mat4::from(Affine3A::from(obj.transform));
            let world = parent_world * local;
            self.process_instance(
                obj,
                world,
                stain_linear,
                action,
                post_color_flags,
                sgb_state,
                child_sg_overrides,
                member_overrides,
                is_furniture,
                is_chandelier,
                tag_prefix,
                depth,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn process_instance(
        &mut self,
        obj: &InstanceObject,
        world: Mat4,
        stain_linear: [f32; 3],
        action: &LayerAction,
        post_color_flags: &HashMap<u32, [u8; 4]>,
        sgb_state: Option<&SgbInitialState>,
        child_sg_overrides: &HashMap<u32, MemberOverrideMap>,
        member_overrides: Option<&MemberOverrideMap>,
        is_furniture: bool,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
    ) -> Result<()> {
        let vis_override = sgb_state
            .and_then(|s| s.visibility.get(&obj.instance_id).copied())
            .or_else(|| member_overrides.and_then(|m| m.get(&obj.instance_id).copied()));

        match &obj.data {
            LayerEntryData::BgPart(bg) => {
                let effective_vis = vis_override.unwrap_or(bg.visible);
                if !effective_vis {
                    self.invisible_bg_parts += 1;
                    return Ok(());
                }
                let raw_path = bg.asset_path.value.as_str();
                if raw_path.is_empty() || raw_path.contains("env_room") {
                    return Ok(());
                }
                let mdl_path = normalize_path(raw_path);
                let Some(meta) = self.ensure_mdl_meta(&mdl_path)? else {
                    eprintln!("[scene] warning: missing MDL {mdl_path}");
                    return Ok(());
                };

                let mut material_overrides = HashMap::new();
                match action {
                    LayerAction::OverrideBgChangeMtrl(mtrl_path) => {
                        let slot = meta.bg_change_material_index as usize;
                        if slot < meta.material_count {
                            material_overrides.insert(slot, mtrl_path.clone());
                        }
                    }
                    LayerAction::CustomFurnitureMtrl(mat_item_key) => {
                        let slot = meta.bg_change_material_index as usize;
                        if let Some(default_mtrl) = meta.material_paths.get(slot)
                            && let Some(resolved) =
                                self.assets.resolve_custom_material(default_mtrl, *mat_item_key)
                        {
                            material_overrides.insert(slot, resolved);
                        }
                    }
                    LayerAction::None | LayerAction::ReplaceChandelierSgb(_) => {}
                }

                let cast_dir_shadow = bg.world_light_shadow_mode != ShadowMode::ForceOff
                    && (meta.mdl_flags1 & 0x01) == 0;
                let cast_omni_shadow = bg.object_light_shadow_mode != ShadowMode::ForceOff
                    && (meta.mdl_flags1 & 0x02) == 0;
                let clip_distance = if bg.fade_out_distance.is_finite() && bg.fade_out_distance >= 1.0 {
                    bg.fade_out_distance
                } else if meta.model_clip_distance.is_finite() && meta.model_clip_distance >= 1.0 {
                    meta.model_clip_distance
                } else {
                    0.0
                };
                let emissive_enabled =
                    !sgb_state.is_some_and(|s| s.emissive_off.contains(&obj.instance_id));

                self.expand_bounds(world, meta.bounds_min, meta.bounds_max);
                let tag = if obj.name.value.is_empty() {
                    tag_prefix.to_string()
                } else {
                    format!("{}:{}", tag_prefix, obj.name.value)
                };
                self.draw_items.push(DrawItem {
                    mdl_path,
                    material_overrides,
                    world,
                    stain_linear,
                    is_furniture,
                    is_chandelier,
                    cast_dir_shadow,
                    cast_omni_shadow,
                    clip_distance,
                    emissive_enabled,
                    tag,
                });
            }
            LayerEntryData::SharedGroup(sg) => {
                if vis_override == Some(false) {
                    return Ok(());
                }
                let target_sgb = match action {
                    LayerAction::ReplaceChandelierSgb(ov) if depth == 0 => ov.clone(),
                    _ => normalize_path(&sg.asset_path.value),
                };
                if target_sgb.is_empty() {
                    return Ok(());
                }
                let child_tag = if obj.name.value.is_empty() {
                    tag_prefix.to_string()
                } else {
                    format!("{}:{}", tag_prefix, obj.name.value)
                };
                let nested_overrides = child_sg_overrides.get(&obj.instance_id).cloned();
                if let Err(err) = self.instantiate_sgb(
                    &target_sgb,
                    world,
                    stain_linear,
                    match action {
                        LayerAction::CustomFurnitureMtrl(k) => Some(*k),
                        _ => None,
                    },
                    is_furniture,
                    is_chandelier,
                    &child_tag,
                    depth + 1,
                    nested_overrides.as_ref(),
                ) {
                    eprintln!("[scene] warning: missing/bad child SGB {target_sgb}: {err:#}");
                }
            }
            LayerEntryData::Light(light) => {
                if vis_override == Some(false)
                    || sgb_state
                        .and_then(|s| s.light_active.get(&obj.instance_id).copied())
                        == Some(false)
                {
                    return Ok(());
                }
                let post_color = post_color_flags
                    .get(&obj.instance_id)
                    .copied()
                    .unwrap_or([0; 4]);
                if let Some(sl) =
                    convert_light(light, world, is_furniture, is_chandelier, post_color)
                {
                    self.point_lights.push(sl);
                }
            }
            LayerEntryData::Vfx(vfx) => {
                if vis_override == Some(false)
                    || sgb_state
                        .and_then(|s| s.vfx_active.get(&obj.instance_id).copied())
                        == Some(false)
                {
                    return Ok(());
                }
                let raw_path = vfx.asset_path.value.as_str();
                if !raw_path.is_empty() {
                    let pos = (world * Vec4::W).truncate();
                    if pos.y >= -12.0 {
                        let tint = if vfx.color.red == 0
                            && vfx.color.green == 0
                            && vfx.color.blue == 0
                            && vfx.color.alpha == 0
                        {
                            [1.0, 1.0, 1.0, 1.0]
                        } else {
                            // Keep sqrt (gamma-2) authoring space to match retail apricot_* inputs.
                            [
                                f32::from(vfx.color.red) / 255.0,
                                f32::from(vfx.color.green) / 255.0,
                                f32::from(vfx.color.blue) / 255.0,
                                (f32::from(vfx.color.alpha) / 255.0).clamp(0.25, 1.0),
                            ]
                        };
                        self.vfx_instances.push(VfxInstance {
                            asset_path: normalize_path(raw_path),
                            world,
                            position: pos,
                            tint,
                            from_furniture: is_furniture,
                            is_chandelier,
                        });
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn instantiate_sgb(
        &mut self,
        sgb_path: &str,
        world: Mat4,
        stain_linear: [f32; 3],
        custom_mat_key: Option<u16>,
        is_furniture: bool,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
        parent_member_overrides: Option<&MemberOverrideMap>,
    ) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        let sgb_path = normalize_path(sgb_path);
        if !self.sgb_cache.contains_key(&sgb_path) {
            let bytes = self
                .assets
                .read_bytes(&sgb_path)
                .with_context(|| format!("Failed reading SGB {sgb_path}"))?;
            let parsed = Sgb::from_existing(Platform::Win32, &bytes)
                .map_err(|e| anyhow!("Failed parsing SGB {sgb_path}: {e:?}"))?;
            let flags = extract_light_post_color_flags(&bytes);
            let initial_state = evaluate_sgb_initial_state(&bytes);
            let member_overrides = extract_shared_group_overrides(&bytes);
            self.sgb_cache.insert(
                sgb_path.clone(),
                CachedSgb {
                    sgb: parsed,
                    post_color_flags: flags,
                    initial_state,
                    member_overrides,
                },
            );
        }

        // Remove briefly to satisfy borrow checker while recursing
        let cached = self.sgb_cache.remove(&sgb_path).unwrap();
        let res = (|| -> Result<()> {
            for section in &cached.sgb.sections {
                for lg in &section.layer_groups {
                    for layer in &lg.layers {
                        let full_action = match custom_mat_key {
                            Some(k) => LayerAction::CustomFurnitureMtrl(k),
                            None => LayerAction::None,
                        };
                        let sub_tag = if layer.header.name.value.is_empty() {
                            tag_prefix.to_string()
                        } else {
                            format!("{tag_prefix}/{}", layer.header.name.value)
                        };
                        self.process_layer(
                            layer,
                            world,
                            stain_linear,
                            &full_action,
                            &cached.post_color_flags,
                            Some(&cached.initial_state),
                            &cached.member_overrides,
                            parent_member_overrides,
                            is_furniture,
                            is_chandelier,
                            &sub_tag,
                            depth,
                        )?;
                    }
                }
            }
            Ok(())
        })();
        self.sgb_cache.insert(sgb_path, cached);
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
        let Some(bytes) = self.assets.try_read_bytes(mdl_path) else {
            return Ok(None);
        };
        let raw = RawMdl::parse(&bytes).with_context(|| format!("Parsing MDL {mdl_path}"))?;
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

pub fn resolve_mdl_material_path(assets: &mut GameAssets, mdl_path: &str, mat_name: &str) -> String {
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
            if assets.try_read_bytes(&candidate).is_some() {
                return candidate;
            }
        }
        let sibling = format!("{mdl_dir}/material{suffix}");
        if assets.try_read_bytes(&sibling).is_some() {
            return sibling;
        }
        return format!(
            "{}/material{suffix}",
            mdl_dir.rsplit_once('/').map(|(p, _)| p).unwrap_or(mdl_dir)
        );
    }
    suffix.trim_start_matches('/').to_string()
}
