use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use glam::{Affine3A, Mat4, Vec3, Vec4};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{
    ColourState, InstanceObject, Layer, LayerEntryData, RotationState, ShadowMode, TransformState,
};
use physis::lgb::Lgb;
use physis::sgb::Sgb;

use super::lighting::{
    InteriorOverrides, classify_interior_bgpart_path, classify_interior_layer, convert_light,
    extract_light_post_color_flags, is_chandelier_layer,
};
use super::sgb_timeline::{
    MovePathTrack, SgbTimelineData, evaluate_sgb_timelines, extract_sgb_default_stain,
    extract_shared_group_overrides,
};
use super::{
    AnimChainStep, AnimEvalContext, DrawItem, MdlQuickMeta, Scene, SceneLight, TableCustomOptions,
    VfxInstance, eval_anim_chain,
};
use crate::assets::env::ZoneEnvironment;
use crate::assets::mdl::RawMdl;
use crate::assets::{GameAssets, normalize_path};
use crate::db::{FurnitureRow, StoredHouseExterior, StoredHouseInterior};

pub(super) enum LayerAction {
    None,
    OverrideBgChangeMtrl(String),
    ReplaceChandelierSgb(String),
}

pub(super) struct ResolvedInteriorFixtures {
    pub interior: StoredHouseInterior,
    pub window_style: u16,
    pub window_stain: u8,
    pub door_style: u16,
    pub door_stain: u8,
}

impl ResolvedInteriorFixtures {
    pub(super) fn resolve(
        interior: &StoredHouseInterior,
        exterior: &StoredHouseExterior,
        overrides: &InteriorOverrides,
    ) -> Self {
        let pick_u16 = |ov: Option<u16>, inter: u16, ext: u16| -> u16 {
            ov.unwrap_or(if inter > 0 { inter } else { ext })
        };
        let pick_u8 = |ov: Option<u8>, inter: u8, ext: u8| -> u8 {
            ov.unwrap_or(if inter > 0 { inter } else { ext })
        };
        Self {
            interior: interior.clone(),
            window_style: pick_u16(
                overrides.window_style,
                interior.window_style,
                exterior.windows_id,
            ),
            window_stain: pick_u8(
                overrides.window_stain,
                interior.window_stain,
                exterior.windows_stain,
            ),
            door_style: pick_u16(overrides.door_style, interior.door_style, exterior.door_id),
            door_stain: pick_u8(
                overrides.door_stain,
                interior.door_stain,
                exterior.door_stain,
            ),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct AquariumResolved {
    pub trim_id: u8,
    pub water_id: u8,
    pub fish_ids: Vec<u32>,
    pub fish_cursor: usize,
    pub fish_markers: Vec<Vec3>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ItemCustomContext {
    pub material_item_key: u16,
    pub aquarium: Option<AquariumResolved>,
    pub sgb_state: u8,
}

impl ItemCustomContext {
    pub(super) fn from_table_options(assets: &GameAssets, custom: &TableCustomOptions) -> Self {
        let has_aquarium = custom.aquarium_trim > 0
            || custom.aquarium_water > 0
            || !custom.aquarium_fish.is_empty();
        let aquarium = if has_aquarium {
            let water_id = if custom.aquarium_water > 0 {
                custom.aquarium_water
            } else {
                default_water_for_fish(assets, &custom.aquarium_fish)
            };
            Some(AquariumResolved {
                trim_id: custom.aquarium_trim,
                water_id,
                fish_ids: custom.aquarium_fish.clone(),
                fish_cursor: 0,
                fish_markers: Vec::new(),
            })
        } else {
            None
        };
        Self {
            material_item_key: custom.material_key,
            aquarium,
            sgb_state: custom.sgb_state,
        }
    }

    pub(super) fn from_furniture_row(
        assets: &GameAssets,
        row: &FurnitureRow,
        sgb_state: u8,
    ) -> Self {
        let aquarium = row.object_data.aquarium.as_ref().map(|aq| {
            let trim_id = if aq.trim_item_id > 0 && aq.trim_item_id < 100 {
                aq.trim_item_id as u8
            } else if aq.trim_item_id > 0 {
                1
            } else {
                0
            };
            let fish_ids: Vec<u32> = aq.fish_item_ids.to_vec();
            let water_id = if aq.water_param > 0 {
                aq.water_param as u8
            } else {
                default_water_for_fish(assets, &fish_ids)
            };
            AquariumResolved {
                trim_id,
                water_id,
                fish_ids,
                fish_cursor: 0,
                fish_markers: Vec::new(),
            }
        });
        Self {
            material_item_key: row.material_item_key,
            aquarium,
            sgb_state,
        }
    }
}

fn default_water_for_fish(assets: &GameAssets, fish_ids: &[u32]) -> u8 {
    for &fid in fish_ids {
        if fid == 0 {
            continue;
        }
        if let Some(entry) = assets
            .aquarium_fish
            .get(&fid)
            .or_else(|| assets.aquarium_fish.values().find(|e| e.item_id == fid))
        {
            return entry.water_kind.max(1);
        }
    }
    if fish_ids.iter().any(|&id| id > 0) {
        1
    } else {
        0
    }
}

type MemberOverrideMap = HashMap<u32, bool>;

#[derive(Clone, Copy, Debug)]
pub(super) struct ChildControllerMask {
    pub allow_rotation: bool,
    pub allow_transform: bool,
    pub allow_color: bool,
}

impl Default for ChildControllerMask {
    fn default() -> Self {
        Self {
            allow_rotation: true,
            allow_transform: true,
            allow_color: true,
        }
    }
}

#[derive(Default)]
struct ClientPathCollection {
    by_id: HashMap<u32, Vec<Vec3>>,
    multi_point: Vec<Vec<Vec3>>,
}

fn path_total_len(pts: &[Vec3]) -> f32 {
    if pts.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for w in pts.windows(2) {
        sum += w[0].distance(w[1]);
    }
    sum
}

fn collect_client_paths_from_layer(layer: &Layer, out: &mut ClientPathCollection) {
    for obj in &layer.objects {
        if let LayerEntryData::ClientPath(cp) = &obj.data {
            let cp_mat = Mat4::from(Affine3A::from(obj.transform));
            let pts: Vec<Vec3> = cp
                .parent_data
                .control_points
                .iter()
                .map(|pt| cp_mat.transform_point3(Vec3::from(pt.position)))
                .collect();
            if !pts.is_empty() {
                if path_total_len(&pts) > 1e-3 {
                    out.multi_point.push(pts.clone());
                }
                out.by_id.insert(obj.instance_id, pts);
            }
        }
    }
}

struct CachedSgb {
    sgb: Sgb,
    default_stain_id: u8,
    post_color_flags: HashMap<u32, [u8; 4]>,
    timelines: SgbTimelineData,
    member_overrides: HashMap<u32, MemberOverrideMap>,
}

pub(super) struct SceneBuilder<'a> {
    pub assets: &'a mut GameAssets,
    pub draw_items: Vec<DrawItem>,
    pub point_lights: Vec<SceneLight>,
    vfx_instances: Vec<VfxInstance>,
    mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    sgb_cache: HashMap<(String, u8), CachedSgb>,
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
        fixtures: &ResolvedInteriorFixtures,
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
                    Mat4::IDENTITY,
                    0,
                    [1.0, 1.0, 1.0],
                    &layer_action,
                    Some(fixtures),
                    &mut custom,
                    &post_color_flags,
                    None,
                    &sg_overrides,
                    None,
                    &client_paths,
                    ChildControllerMask::default(),
                    None,
                    &[],
                    false,
                    None,
                    is_chandelier,
                    layer_name,
                    0,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn load_furniture(&mut self, rows: &[FurnitureRow], sgb_state: u8) -> Result<()> {
        for (idx, row) in rows.iter().enumerate() {
            let Some(sgb_path) = self.assets.furniture_sgb_path(row.catalog_id) else {
                eprintln!(
                    "[scene] warning: furniture slot={} item={} catalog={} has no SGB path",
                    row.slot, row.item_id, row.catalog_id
                );
                continue;
            };
            let world = Mat4::from_translation(Vec3::from_array(row.pos))
                * Mat4::from_rotation_y(row.rotation);
            let mut custom = ItemCustomContext::from_furniture_row(self.assets, row, sgb_state);

            if let Err(err) = self.instantiate_sgb(
                &sgb_path,
                world,
                row.stain,
                &mut custom,
                true,
                Some(idx as u32),
                false,
                &format!("furn:{}:{}", row.slot, row.item_id),
                0,
                None,
                &[],
                None,
                ChildControllerMask::default(),
            ) {
                eprintln!(
                    "[scene] warning: failed furniture {} ({sgb_path}): {err:#}",
                    row.item_id
                );
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: layer traversal still forwards the inherited SGB context"
    )]
    fn process_layer(
        &mut self,
        layer: &Layer,
        parent_world: Mat4,
        stain_id: u8,
        stain_linear: [f32; 3],
        action: &LayerAction,
        fixtures: Option<&ResolvedInteriorFixtures>,
        custom: &mut ItemCustomContext,
        post_color_flags: &HashMap<u32, [u8; 4]>,
        timelines: Option<&SgbTimelineData>,
        child_sg_overrides: &HashMap<u32, MemberOverrideMap>,
        member_overrides: Option<&MemberOverrideMap>,
        client_paths: &ClientPathCollection,
        ctrl_mask: ChildControllerMask,
        parent_root_world: Option<Mat4>,
        parent_anim_chain: &[AnimChainStep],
        is_furniture: bool,
        owner_furniture_id: Option<u32>,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
    ) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        for obj in &layer.objects {
            self.process_instance(
                obj,
                parent_world,
                stain_id,
                stain_linear,
                action,
                fixtures,
                custom,
                post_color_flags,
                timelines,
                child_sg_overrides,
                member_overrides,
                client_paths,
                ctrl_mask,
                parent_root_world,
                parent_anim_chain,
                is_furniture,
                owner_furniture_id,
                is_chandelier,
                tag_prefix,
                depth,
            )?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::cognitive_complexity,
        reason = "remediation: split instance dispatch and inherited animation context in C16"
    )]
    fn process_instance(
        &mut self,
        obj: &InstanceObject,
        parent_world: Mat4,
        stain_id: u8,
        stain_linear: [f32; 3],
        action: &LayerAction,
        fixtures: Option<&ResolvedInteriorFixtures>,
        custom: &mut ItemCustomContext,
        post_color_flags: &HashMap<u32, [u8; 4]>,
        timelines: Option<&SgbTimelineData>,
        child_sg_overrides: &HashMap<u32, MemberOverrideMap>,
        member_overrides: Option<&MemberOverrideMap>,
        client_paths: &ClientPathCollection,
        ctrl_mask: ChildControllerMask,
        parent_root_world: Option<Mat4>,
        parent_anim_chain: &[AnimChainStep],
        is_furniture: bool,
        owner_furniture_id: Option<u32>,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
    ) -> Result<()> {
        let local = Mat4::from(Affine3A::from(obj.transform));
        let static_world = parent_world * local;
        let sgb_initial = timelines.map(|t| &t.initial);
        let vis_override = sgb_initial
            .and_then(|s| s.visibility.get(&obj.instance_id).copied())
            .or_else(|| member_overrides.and_then(|m| m.get(&obj.instance_id).copied()));
        let node_track = timelines.and_then(|t| t.tracks.get(&obj.instance_id));

        let step_base_vis = match &obj.data {
            LayerEntryData::BgPart(bg) => vis_override.unwrap_or(bg.visible),
            _ => vis_override != Some(false),
        };
        let anim_seed = ((u64::from(owner_furniture_id.unwrap_or(0))) << 32)
            ^ u64::from(obj.instance_id)
            ^ ((depth as u64).wrapping_mul(0x9E37_79B9));

        let node_tmfc_tracks = node_track
            .map(|nt| nt.tmfc_tracks.clone())
            .unwrap_or_default();
        let filtered_xform_ctrl = if ctrl_mask.allow_transform {
            node_track.and_then(|nt| nt.transform_ctrl)
        } else {
            None
        };
        let filtered_rot_ctrl = if ctrl_mask.allow_rotation {
            node_track.and_then(|nt| nt.rotation_ctrl)
        } else {
            None
        };
        let node_clock = node_track.and_then(|nt| nt.clock_hand);
        let filtered_color_ctrl = if ctrl_mask.allow_color {
            node_track.and_then(|nt| nt.color_ctrl)
        } else {
            None
        };
        let node_emissive = node_track.and_then(|nt| nt.emissive.clone());
        let node_light_active = node_track.and_then(|nt| nt.light_active.clone());
        let node_visibility = node_track.and_then(|nt| nt.visibility.clone());
        let node_vfx_active = node_track.and_then(|nt| nt.vfx_active.clone());

        let node_move_path = if let LayerEntryData::SharedGroup(sg) = &obj.data {
            let mp = &sg.move_path_settings;
            if mp.mode as i32 == 1 && mp.auto_play && sg.bound_client_path_instance_id != 0 {
                let raw_sgb_lower = normalize_path(&sg.asset_path.value);
                let direct_pts = client_paths.by_id.get(&sg.bound_client_path_instance_id);
                let resolved_pts = if let Some(pts) = direct_pts
                    && path_total_len(pts) > 1e-3
                {
                    Some(pts.clone())
                } else if depth == 0
                    && raw_sgb_lower.contains("/gyo/")
                    && let Some(aq) = custom.aquarium.as_ref()
                    && let Some(fallback_pts) = client_paths.multi_point.get(aq.fish_cursor)
                {
                    Some(fallback_pts.clone())
                } else {
                    None
                };
                resolved_pts.map(|points| MovePathTrack {
                    points,
                    duration_sec: f32::from(mp.time).max(1.0),
                    loop_anim: mp.loop_animation,
                    reverse: mp.reverse,
                    rotation_mode: (mp.rotation as i32).clamp(0, 2) as u8,
                    vertical_swing_range: mp.vertical_swing_range,
                    horizontal_swing_range: mp.horizontal_swing_range,
                    swing_move_speed_range: mp.swing_move_speed_range,
                    swing_rotation: mp.swing_rotation,
                    swing_rotation_speed_range: mp.swing_rotation_speed_range,
                })
            } else {
                None
            }
        } else {
            None
        };

        let step_has_anim = !node_tmfc_tracks.is_empty()
            || filtered_xform_ctrl.is_some()
            || filtered_rot_ctrl.is_some()
            || node_clock.is_some()
            || filtered_color_ctrl.is_some()
            || node_move_path.is_some()
            || node_emissive.is_some()
            || node_light_active.is_some()
            || node_visibility.is_some()
            || node_vfx_active.is_some();

        let in_chain = !parent_anim_chain.is_empty() || step_has_anim;
        let has_move_path = node_move_path.is_some();
        let (eff_root_world, mut child_chain_owned): (Option<Mat4>, Vec<AnimChainStep>) =
            if in_chain {
                let root = parent_root_world.unwrap_or(parent_world);
                let mut chain = parent_anim_chain.to_vec();
                chain.push(AnimChainStep {
                    base_pos: obj.transform.translation,
                    base_rot: obj.transform.rotation,
                    base_scale: obj.transform.scale,
                    base_visible: step_base_vis,
                    tmfc_tracks: node_tmfc_tracks,
                    transform_ctrl: filtered_xform_ctrl,
                    rotation_ctrl: filtered_rot_ctrl,
                    clock_hand: node_clock,
                    color_ctrl: filtered_color_ctrl,
                    move_path: node_move_path,
                    emissive: node_emissive,
                    light_active: node_light_active,
                    visibility: node_visibility,
                    vfx_active: node_vfx_active,
                });
                (Some(root), chain)
            } else {
                (None, Vec::new())
            };
        let has_vis_track = child_chain_owned.iter().any(|s| s.visibility.is_some());
        let has_light_track = child_chain_owned.iter().any(|s| s.light_active.is_some());
        let has_vfx_track = child_chain_owned.iter().any(|s| s.vfx_active.is_some());
        let init_ctx = AnimEvalContext {
            time_sec: 0.0,
            eorzea_hour: 12.0,
            seed: anim_seed,
        };

        match &obj.data {
            LayerEntryData::BgPart(bg) => {
                let raw_path = bg.asset_path.value.as_str();
                if raw_path.is_empty() || raw_path.contains("env_room") {
                    return Ok(());
                }
                let mdl_path = normalize_path(raw_path);
                if custom
                    .aquarium
                    .as_ref()
                    .is_some_and(|aq| aq.trim_id > 0 && mdl_path.contains("_bas00.mdl"))
                {
                    return Ok(());
                }

                let default_emissive =
                    !sgb_initial.is_some_and(|s| s.emissive_off.contains(&obj.instance_id));
                let (eval_world, eval_emissive, eval_vis, eval_color_override) = if in_chain {
                    let ev = eval_anim_chain(
                        eff_root_world.unwrap_or(parent_world),
                        &child_chain_owned,
                        init_ctx,
                        default_emissive,
                        true,
                        true,
                    );
                    (
                        ev.world,
                        ev.emissive,
                        ev.visible,
                        ev.color_override.unwrap_or([0.0; 4]),
                    )
                } else {
                    (static_world, default_emissive, step_base_vis, [0.0; 4])
                };

                if !eval_vis && !has_vis_track {
                    self.invisible_bg_parts += 1;
                    return Ok(());
                }

                let Some(meta) = self.ensure_mdl_meta(&mdl_path)? else {
                    eprintln!("[scene] warning: missing MDL {mdl_path}");
                    return Ok(());
                };

                let path_action = if depth == 0
                    && let Some(fix) = fixtures
                {
                    classify_interior_bgpart_path(self.assets, &mdl_path, &fix.interior)
                } else {
                    None
                };
                let eff_action = path_action.as_ref().unwrap_or(action);

                let mut material_overrides = HashMap::new();
                match eff_action {
                    LayerAction::OverrideBgChangeMtrl(mtrl_path) => {
                        let slot = meta.bg_change_material_index as usize;
                        if slot < meta.material_count {
                            material_overrides.insert(slot, mtrl_path.clone());
                        }
                    }
                    LayerAction::None | LayerAction::ReplaceChandelierSgb(_) => {}
                }

                if custom.material_item_key != 0 && material_overrides.is_empty() {
                    let slot = meta.bg_change_material_index as usize;
                    if let Some(default_mtrl) = meta.material_paths.get(slot)
                        && let Some(resolved) = self
                            .assets
                            .resolve_custom_material(default_mtrl, custom.material_item_key)
                    {
                        material_overrides.insert(slot, resolved);
                    } else {
                        for (idx, default_mtrl) in meta.material_paths.iter().enumerate() {
                            if let Some(resolved) = self
                                .assets
                                .resolve_custom_material(default_mtrl, custom.material_item_key)
                            {
                                material_overrides.insert(idx, resolved);
                                break;
                            }
                        }
                    }
                }

                let cast_dir_shadow = bg.world_light_shadow_mode != ShadowMode::ForceOff
                    && (meta.mdl_flags1 & 0x01) == 0;
                let cast_omni_shadow = bg.object_light_shadow_mode != ShadowMode::ForceOff
                    && (meta.mdl_flags1 & 0x02) == 0;
                let clip_distance = if bg.fade_out_distance.is_finite()
                    && bg.fade_out_distance >= 1.0
                {
                    bg.fade_out_distance
                } else if meta.model_clip_distance.is_finite() && meta.model_clip_distance >= 1.0 {
                    meta.model_clip_distance
                } else {
                    0.0
                };

                self.expand_bounds(eval_world, meta.bounds_min, meta.bounds_max);
                let tag = if obj.name.value.is_empty() {
                    tag_prefix.to_string()
                } else {
                    format!("{}:{}", tag_prefix, obj.name.value)
                };
                self.draw_items.push(DrawItem {
                    mdl_path,
                    material_overrides,
                    world: eval_world,
                    root_world: eff_root_world.unwrap_or(eval_world),
                    stain_linear,
                    is_furniture,
                    owner_furniture_id,
                    is_chandelier,
                    cast_dir_shadow,
                    cast_omni_shadow,
                    clip_distance,
                    emissive_enabled: eval_emissive,
                    emissive_override: eval_color_override,
                    base_visible: step_base_vis,
                    visible: eval_vis,
                    anim_seed,
                    anim_chain: child_chain_owned,
                    tag,
                });
            }
            LayerEntryData::SharedGroup(sg) => {
                if !step_base_vis && !has_vis_track {
                    return Ok(());
                }
                let raw_sgb = normalize_path(&sg.asset_path.value);
                let mut sg_world = static_world;
                let mut sg_stain_id = stain_id;
                let mut target_sgb = match action {
                    LayerAction::ReplaceChandelierSgb(ov) if depth == 0 => ov.clone(),
                    _ => raw_sgb.clone(),
                };

                if depth == 0
                    && let Some(fix) = fixtures
                {
                    if raw_sgb.contains("_ci_wid") {
                        if fix.window_style > 0
                            && let Some(rep) =
                                self.assets.interior_window_sgb(fix.window_style.into())
                        {
                            target_sgb = rep;
                        }
                        if fix.window_stain > 0 {
                            sg_stain_id = fix.window_stain;
                        }
                    } else if raw_sgb.contains("_ci_dor") {
                        if fix.door_style > 0
                            && let Some(rep) = self.assets.interior_door_sgb(fix.door_style.into())
                        {
                            target_sgb = rep;
                        }
                        if fix.door_stain > 0 {
                            sg_stain_id = fix.door_stain;
                        }
                    } else if raw_sgb.contains("_cb_dor") {
                        if fix.door_style > 0
                            && let Some(rep) =
                                self.assets.interior_door_back_sgb(fix.door_style.into())
                        {
                            target_sgb = rep;
                        }
                        if fix.door_stain > 0 {
                            sg_stain_id = fix.door_stain;
                        }
                    }
                }

                if depth == 0
                    && let Some(aq) = &mut custom.aquarium
                {
                    if target_sgb.contains("/aqa/") && aq.trim_id > 0 {
                        if let Some(rep) = self
                            .assets
                            .resolve_aquarium_trim_sgb(&target_sgb, aq.trim_id)
                        {
                            target_sgb = rep;
                        }
                    } else if target_sgb.contains("/wat/") && aq.water_id > 0 {
                        if let Some(rep) = self
                            .assets
                            .resolve_aquarium_water_sgb(&target_sgb, aq.water_id)
                        {
                            target_sgb = rep;
                        }
                    } else if target_sgb.contains("/gyo/") && !aq.fish_ids.is_empty() {
                        let slot_idx = aq.fish_cursor;
                        aq.fish_cursor += 1;
                        let fish_id = aq.fish_ids.get(slot_idx).copied().unwrap_or(0);
                        if fish_id == 0 {
                            return Ok(());
                        }
                        let Some(rep) = self.assets.resolve_aquarium_fish_sgb(fish_id) else {
                            return Ok(());
                        };
                        let local_pos = Vec3::from(obj.transform.translation);
                        if !has_move_path && local_pos.length_squared() < 1e-6 {
                            let marker_offset = aq
                                .fish_markers
                                .get(slot_idx)
                                .copied()
                                .unwrap_or_else(|| fallback_fish_offset(&target_sgb, slot_idx));
                            if marker_offset.length_squared() > 1e-6 {
                                sg_world *= Mat4::from_translation(marker_offset);
                                if let Some(last) = child_chain_owned.last_mut() {
                                    last.base_pos =
                                        (Vec3::from(last.base_pos) + marker_offset).to_array();
                                }
                            }
                        }
                        target_sgb = rep;
                    }
                } else if custom.material_item_key != 0
                    && target_sgb.contains("0000")
                    && let Some(rep) = self
                        .assets
                        .resolve_custom_sgb(&target_sgb, custom.material_item_key)
                {
                    target_sgb = rep;
                }

                if target_sgb.is_empty() {
                    return Ok(());
                }
                let child_tag = if obj.name.value.is_empty() {
                    tag_prefix.to_string()
                } else {
                    format!("{}:{}", tag_prefix, obj.name.value)
                };
                let nested_overrides = child_sg_overrides.get(&obj.instance_id).cloned();
                let child_ctrl_mask = ChildControllerMask {
                    allow_rotation: sg.initial_rotation_state != RotationState::Stopped,
                    allow_transform: sg.initial_transform_state != TransformState::Stop,
                    allow_color: sg.initial_color_state != ColourState::Stop,
                };
                if let Err(err) = self.instantiate_sgb(
                    &target_sgb,
                    sg_world,
                    sg_stain_id,
                    custom,
                    is_furniture,
                    owner_furniture_id,
                    is_chandelier,
                    &child_tag,
                    depth + 1,
                    nested_overrides.as_ref(),
                    &child_chain_owned,
                    eff_root_world,
                    child_ctrl_mask,
                ) {
                    eprintln!("[scene] warning: missing/bad child SGB {target_sgb}: {err:#}");
                }
            }
            LayerEntryData::Light(light) => {
                let base_light_active = sgb_initial
                    .and_then(|s| s.light_active.get(&obj.instance_id).copied())
                    .unwrap_or(true);
                if (!step_base_vis && !has_vis_track) || (!base_light_active && !has_light_track) {
                    return Ok(());
                }
                let (eval_world, eval_light, eval_vis, eval_color_ov, eval_scalar, eval_is_scalar) =
                    if in_chain {
                        let ev = eval_anim_chain(
                            eff_root_world.unwrap_or(parent_world),
                            &child_chain_owned,
                            init_ctx,
                            true,
                            base_light_active,
                            true,
                        );
                        (
                            ev.world,
                            ev.light_active,
                            ev.visible,
                            ev.light_color_override,
                            ev.light_color_scalar_mul,
                            ev.light_color_is_scalar,
                        )
                    } else {
                        (
                            static_world,
                            base_light_active,
                            step_base_vis,
                            None,
                            1.0,
                            false,
                        )
                    };
                let post_color = post_color_flags
                    .get(&obj.instance_id)
                    .copied()
                    .unwrap_or([0; 4]);
                if let Some(mut sl) = convert_light(
                    light,
                    eval_world,
                    is_furniture,
                    owner_furniture_id,
                    is_chandelier,
                    post_color,
                ) {
                    sl.base_visible = step_base_vis;
                    sl.base_light_active = base_light_active;
                    sl.visible = eval_light && eval_vis;
                    sl.anim_seed = anim_seed;
                    sl.root_world = eff_root_world.unwrap_or(eval_world);
                    sl.anim_chain = child_chain_owned;
                    if let Some(ov) = eval_color_ov
                        && ov[3] > 0.0
                    {
                        if eval_is_scalar {
                            sl.color_linear = [
                                sl.base_color_linear[0] * eval_scalar,
                                sl.base_color_linear[1] * eval_scalar,
                                sl.base_color_linear[2] * eval_scalar,
                            ];
                        } else {
                            sl.color_linear = [ov[0], ov[1], ov[2]];
                        }
                    }
                    self.point_lights.push(sl);
                }
            }
            LayerEntryData::Vfx(vfx) => {
                let base_vfx_active = sgb_initial
                    .and_then(|s| s.vfx_active.get(&obj.instance_id).copied())
                    .unwrap_or(true);
                if (!step_base_vis && !has_vis_track) || (!base_vfx_active && !has_vfx_track) {
                    return Ok(());
                }
                let (eval_world, eval_vis, eval_vfx_active) = if in_chain {
                    let ev = eval_anim_chain(
                        eff_root_world.unwrap_or(parent_world),
                        &child_chain_owned,
                        init_ctx,
                        true,
                        true,
                        base_vfx_active,
                    );
                    (ev.world, ev.visible, ev.vfx_active)
                } else {
                    (static_world, step_base_vis, base_vfx_active)
                };
                let eval_active = eval_vis && eval_vfx_active;
                if !eval_active && !has_vis_track && !has_vfx_track {
                    return Ok(());
                }
                let raw_path = vfx.asset_path.value.as_str();
                if !raw_path.is_empty() {
                    let pos = (eval_world * Vec4::W).truncate();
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
                            world: eval_world,
                            root_world: eff_root_world.unwrap_or(eval_world),
                            position: pos,
                            tint,
                            from_furniture: is_furniture,
                            is_chandelier,
                            base_visible: step_base_vis,
                            base_vfx_active,
                            visible: eval_active,
                            anim_seed,
                            anim_chain: child_chain_owned,
                        });
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: recursive SGB loading still takes separate placement and controller context"
    )]
    pub(super) fn instantiate_sgb(
        &mut self,
        sgb_path: &str,
        world: Mat4,
        stain_id: u8,
        custom: &mut ItemCustomContext,
        is_furniture: bool,
        owner_furniture_id: Option<u32>,
        is_chandelier: bool,
        tag_prefix: &str,
        depth: usize,
        parent_member_overrides: Option<&MemberOverrideMap>,
        parent_anim_chain: &[AnimChainStep],
        parent_root_world: Option<Mat4>,
        ctrl_mask: ChildControllerMask,
    ) -> Result<()> {
        if depth > 8 {
            return Ok(());
        }
        let sgb_path = normalize_path(sgb_path);
        // Apply global `--sgb-state` only at the root SGB so nested child SGBs keep auto-play timelines.
        let eff_sgb_state = if depth == 0 { custom.sgb_state } else { 0 };
        let cache_key = (sgb_path.clone(), eff_sgb_state);
        if !self.sgb_cache.contains_key(&cache_key) {
            let bytes = self
                .assets
                .read_bytes(&sgb_path)
                .with_context(|| format!("Failed reading SGB {sgb_path}"))?;
            let parsed = Sgb::from_existing(Platform::Win32, &bytes)
                .map_err(|e| anyhow!("Failed parsing SGB {sgb_path}: {e:?}"))?;
            let default_stain_id = extract_sgb_default_stain(&bytes);
            let flags = extract_light_post_color_flags(&bytes);
            let timelines = evaluate_sgb_timelines(&bytes, eff_sgb_state);
            let member_overrides = extract_shared_group_overrides(&bytes);
            self.sgb_cache.insert(
                cache_key.clone(),
                CachedSgb {
                    sgb: parsed,
                    default_stain_id,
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
                            world,
                            eff_stain_id,
                            eff_stain_linear,
                            &LayerAction::None,
                            None,
                            custom,
                            &cached.post_color_flags,
                            Some(&cached.timelines),
                            &cached.member_overrides,
                            parent_member_overrides,
                            &client_paths,
                            ctrl_mask,
                            parent_root_world,
                            parent_anim_chain,
                            is_furniture,
                            owner_furniture_id,
                            is_chandelier,
                            &sub_tag,
                            depth,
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
