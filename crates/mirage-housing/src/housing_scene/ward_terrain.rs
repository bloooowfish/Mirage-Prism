//! Residential ward terrain and neighborhood (`bg.lgb` + `terrain.tera`) loader.

use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use physis::layer::{
    BgPartInstanceObject, InstanceObject, Layer, LayerEntryData, ModelCollisionType, Transformation,
};
use physis::lgb::Lgb;
use physis::string_heap::HeapString;
use physis::{Platform, ReadableFile};

use super::ids::{HouseSize, HousingDistrict, WardPlotMeta};
use crate::assets::tera::{
    TerrainTera, bgplate_dir_from_territory_bg, terrain_tera_path_from_territory_bg,
};
use crate::assets::{GameAssets, normalize_path};
use crate::scene::OwnerTag;
use crate::scene::builder::{InheritanceContext, NoopBuildHook, SceneBuilder};
use crate::scene::load_territory_lgb_bytes;
use crate::scene::sgb::extract_shared_group_overrides;

/// Full discovered housing plot entry extracted from a residential ward `bg.lgb`.
#[derive(Clone, Debug)]
pub struct DiscoveredWardPlot {
    pub plot_number: u8,
    pub size: HouseSize,
    pub sgb_path: String,
    pub world: Mat4,
}

/// Summary metrics returned after loading a ward's terrain and neighborhood surroundings.
#[derive(Clone, Copy, Debug)]
pub(super) struct WardSurroundingsStats {
    pub terrain_plates_loaded: usize,
    pub skipped_house_instances: usize,
    pub empty_neighbor_plots_loaded: usize,
}

/// Discovers the housing plots (`1..=60`) and their sizes in the given residential ward.
pub fn discover_ward_plots(
    assets: &mut GameAssets,
    district: HousingDistrict,
) -> Result<Vec<WardPlotMeta>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    type WardPlotCacheMap = HashMap<(usize, u16), Vec<WardPlotMeta>>;
    static WARD_PLOT_CACHE: OnceLock<Mutex<WardPlotCacheMap>> = OnceLock::new();
    let tid = district.ward_territory_id();
    let key = (Arc::as_ptr(&assets.fast_sqpack()) as usize, tid);
    let cache = WARD_PLOT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return Ok(cached.clone());
    }

    let (_, _, _, lgb) = load_territory_lgb_bytes(assets, tid)?;
    let plots: Vec<WardPlotMeta> = extract_ward_plots_from_lgb(&lgb)
        .into_iter()
        .map(|p| WardPlotMeta {
            plot_number: p.plot_number,
            size: p.size,
        })
        .collect();
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 32 {
            guard.clear();
        }
        guard.insert(key, plots.clone());
    }
    Ok(plots)
}

/// Returns `true` if `path` refers to a residential ward house plot SGB (`*_house.sgb` or `/hou/dyna/house/`).
pub(crate) fn is_ward_house_sgb_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with("_house.sgb") || lower.contains("/hou/dyna/house/")
}

/// Parses `(plot_number, HouseSize)` from a retail house plot SGB path such as
/// `bg/ffxiv/sea_s1/hou/dyna/house/s1h0_01_m_house.sgb`.
fn parse_house_sgb_meta(path: &str) -> Option<(u8, HouseSize)> {
    let file_name = path.rsplit('/').next()?;
    let stem = file_name
        .strip_suffix("_house.sgb")
        .or_else(|| file_name.strip_suffix("_HOUSE.SGB"))?;
    let mut parts = stem.rsplit('_');
    let size_token = parts.next()?;
    let num_token = parts.next()?;
    let size = match size_token.to_ascii_lowercase().as_str() {
        "s" => HouseSize::Small,
        "m" => HouseSize::Medium,
        "l" => HouseSize::Large,
        _ => return None,
    };
    let plot_number: u8 = num_token.parse().ok()?;
    if !(1..=60).contains(&plot_number) {
        return None;
    }
    Some((plot_number, size))
}

fn transform_to_mat4(tf: &Transformation) -> Mat4 {
    let rot = Quat::from_euler(
        EulerRot::XYZ,
        tf.rotation[0],
        tf.rotation[1],
        tf.rotation[2],
    );
    Mat4::from_scale_rotation_translation(Vec3::from(tf.scale), rot, Vec3::from(tf.translation))
}

/// Rigid world-to-plot frame (`plot_world.inverse()`) and active subdivision partition.
#[derive(Clone, Copy, Debug)]
struct WardFrame {
    plot_inv: Mat4,
    inv_rot: Quat,
    inv_trans: Vec3,
    active_center: Vec2,
    inactive_center: Option<Vec2>,
}

impl WardFrame {
    fn new(plots: &[DiscoveredWardPlot], target_plot: &DiscoveredWardPlot) -> Self {
        let plot_inv = target_plot.world.inverse();
        let (_, inv_rot, inv_trans) = plot_inv.to_scale_rotation_translation();
        let (active_center, inactive_center) = subdivision_centers(plots, target_plot.plot_number);
        Self {
            plot_inv,
            inv_rot,
            inv_trans,
            active_center,
            inactive_center,
        }
    }

    fn includes_xz(&self, x: f32, z: f32) -> bool {
        let Some(other) = self.inactive_center else {
            return true;
        };
        let p = Vec2::new(x, z);
        p.distance_squared(self.active_center) <= p.distance_squared(other)
    }

    fn transform_rigid(&self, tf: &Transformation) -> Transformation {
        let old_pos = Vec3::from(tf.translation);
        let old_rot = Quat::from_euler(
            EulerRot::XYZ,
            tf.rotation[0],
            tf.rotation[1],
            tf.rotation[2],
        );
        let new_pos = self.inv_rot * old_pos + self.inv_trans;
        let (rx, ry, rz) = (self.inv_rot * old_rot).normalize().to_euler(EulerRot::XYZ);
        Transformation {
            translation: new_pos.to_array(),
            rotation: [rx, ry, rz],
            scale: tf.scale,
        }
    }
}

/// Computes the XZ centroids for Subdivision 1 (`1..=30`) and Subdivision 2 (`31..=60`).
fn subdivision_centers(
    plots: &[DiscoveredWardPlot],
    target_plot_number: u8,
) -> (Vec2, Option<Vec2>) {
    let mut sub1_sum = Vec2::ZERO;
    let mut sub1_cnt = 0u32;
    let mut sub2_sum = Vec2::ZERO;
    let mut sub2_cnt = 0u32;
    for p in plots {
        let pos = p.world.w_axis.truncate();
        let xz = Vec2::new(pos.x, pos.z);
        if p.plot_number <= 30 {
            sub1_sum += xz;
            sub1_cnt += 1;
        } else {
            sub2_sum += xz;
            sub2_cnt += 1;
        }
    }
    let sub1 = (sub1_cnt > 0).then(|| sub1_sum / sub1_cnt as f32);
    let sub2 = (sub2_cnt > 0).then(|| sub2_sum / sub2_cnt as f32);
    if target_plot_number <= 30 {
        (
            sub1.or(sub2).unwrap_or(Vec2::ZERO),
            sub2.filter(|_| sub1.is_some()),
        )
    } else {
        (
            sub2.or(sub1).unwrap_or(Vec2::ZERO),
            sub1.filter(|_| sub2.is_some()),
        )
    }
}

/// Extracts all discovered housing plots (`1..=60`) with their world transforms from a ward `bg.lgb`.
pub fn extract_ward_plots_from_lgb(lgb: &Lgb) -> Vec<DiscoveredWardPlot> {
    let mut by_plot: BTreeMap<u8, DiscoveredWardPlot> = BTreeMap::new();
    for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            if layer.header.festival_id != 0 || layer.header.festival_phase_id != 0 {
                continue;
            }
            for obj in &layer.objects {
                let LayerEntryData::SharedGroup(sg) = &obj.data else {
                    continue;
                };
                let sgb_path = normalize_path(&sg.asset_path.value);
                if !is_ward_house_sgb_path(&sgb_path) {
                    continue;
                }
                let Some((plot_number, size)) = parse_house_sgb_meta(&sgb_path) else {
                    continue;
                };
                by_plot
                    .entry(plot_number)
                    .or_insert_with(|| DiscoveredWardPlot {
                        plot_number,
                        size,
                        sgb_path,
                        world: transform_to_mat4(&obj.transform),
                    });
            }
        }
    }
    by_plot.into_values().collect()
}

/// Resolves the requested 1-based `plot_number` from `plots`, falling back to plot 1 if missing.
pub(super) fn resolve_target_plot(
    plots: &[DiscoveredWardPlot],
    plot_number: u8,
) -> Result<&DiscoveredWardPlot> {
    let clamped = plot_number.clamp(1, 60);
    plots
        .iter()
        .find(|p| p.plot_number == clamped)
        .or_else(|| plots.first())
        .ok_or_else(|| anyhow!("No housing plots discovered in residential ward bg.lgb"))
}

fn should_skip_ward_layer(layer: &Layer) -> bool {
    if layer.header.festival_id != 0 || layer.header.festival_phase_id != 0 {
        return true;
    }
    let name = layer.header.name.value.as_str();
    name.eq_ignore_ascii_case("bg_2dmap_mask")
}

/// Loads residential ward `terrain.tera` plates and non-house `bg.lgb` surroundings transformed
/// into the selected plot's local coordinate space (`plot_world.inverse()`).
pub(super) fn load_ward_surroundings(
    builder: &mut SceneBuilder<'_>,
    plots: &[DiscoveredWardPlot],
    target_plot: &DiscoveredWardPlot,
    bg_name: &str,
    lgb: &Lgb,
    lgb_bytes: &[u8],
) -> Result<WardSurroundingsStats> {
    let frame = WardFrame::new(plots, target_plot);
    let mut hook = NoopBuildHook::default();

    let terrain_plates_loaded = load_terrain_plates(builder, bg_name, &frame, &mut hook)?;
    let (skipped_house_instances, empty_neighbor_plots_loaded) = load_ward_lgb_props(
        builder,
        target_plot.plot_number,
        lgb,
        lgb_bytes,
        &frame,
        &mut hook,
    )?;

    Ok(WardSurroundingsStats {
        terrain_plates_loaded,
        skipped_house_instances,
        empty_neighbor_plots_loaded,
    })
}

fn load_terrain_plates(
    builder: &mut SceneBuilder<'_>,
    bg_name: &str,
    frame: &WardFrame,
    hook: &mut NoopBuildHook,
) -> Result<usize> {
    let bgplate_dir = bgplate_dir_from_territory_bg(bg_name);
    let tera_path = terrain_tera_path_from_territory_bg(bg_name);
    let tera_bytes = builder
        .assets
        .read_bytes(&tera_path)
        .with_context(|| format!("Failed reading terrain.tera at {tera_path}"))?;
    let tera = TerrainTera::parse(&tera_bytes)
        .with_context(|| format!("Failed parsing terrain.tera at {tera_path}"))?;

    let mut loaded = 0usize;
    for &plate in &tera.plates {
        let world_pos = tera.plate_translation(plate);
        if !frame.includes_xz(world_pos.x, world_pos.z) {
            continue;
        }
        let mdl_path = TerrainTera::plate_mdl_path(&bgplate_dir, plate);
        if !builder.assets.exists(&mdl_path) {
            continue;
        }
        let plate_tf = Transformation {
            translation: world_pos.to_array(),
            rotation: [0.0; 3],
            scale: [1.0; 3],
        };
        let plate_name = format!("plate_{:04}", plate.index);
        let inst = InstanceObject {
            instance_id: plate.index as u32,
            name: HeapString::from(plate_name.as_str()),
            transform: frame.transform_rigid(&plate_tf),
            data: LayerEntryData::BgPart(BgPartInstanceObject {
                asset_path: HeapString::from(mdl_path.as_str()),
                collision_type: ModelCollisionType::None,
                visible: true,
                ..BgPartInstanceObject::default()
            }),
        };
        builder.process_standalone_instance(&inst, "ward_terrain", OwnerTag::WORLD, false, hook)?;
        loaded += 1;
    }
    Ok(loaded)
}

fn load_ward_lgb_props(
    builder: &mut SceneBuilder<'_>,
    target_plot_number: u8,
    lgb: &Lgb,
    lgb_bytes: &[u8],
    frame: &WardFrame,
    hook: &mut NoopBuildHook,
) -> Result<(usize, usize)> {
    let sg_overrides = extract_shared_group_overrides(lgb_bytes);
    let mut skipped_houses = 0usize;
    let mut empty_neighbor_plots_loaded = 0usize;

    for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            if should_skip_ward_layer(layer) {
                continue;
            }
            let layer_name = layer.header.name.value.as_str();
            for obj in &layer.objects {
                if let LayerEntryData::SharedGroup(sg) = &obj.data {
                    let raw_sgb = normalize_path(&sg.asset_path.value);
                    if raw_sgb.is_empty() {
                        continue;
                    }
                    let pos = obj.transform.translation;
                    if is_ward_house_sgb_path(&raw_sgb) {
                        skipped_houses += 1;
                        if let Some((plot_num, _)) = parse_house_sgb_meta(&raw_sgb)
                            && plot_num != target_plot_number
                            && frame.includes_xz(pos[0], pos[2])
                        {
                            let plot_world_local =
                                frame.plot_inv * transform_to_mat4(&obj.transform);
                            match super::exterior::load_empty_plot_ground(
                                builder,
                                &raw_sgb,
                                plot_world_local,
                                layer_name,
                                hook,
                            ) {
                                Ok(draws) if draws > 0 => empty_neighbor_plots_loaded += 1,
                                Ok(_) => {}
                                Err(_) => builder.skipped_groups += 1,
                            }
                        }
                        continue;
                    }
                    if !frame.includes_xz(pos[0], pos[2]) {
                        continue;
                    }
                    let world = frame.plot_inv * transform_to_mat4(&obj.transform);
                    let mut inherited = InheritanceContext::mounted_child(
                        world,
                        0,
                        OwnerTag::WORLD,
                        false,
                        layer_name,
                    );
                    inherited.collect_collision = false;
                    if builder
                        .instantiate_sgb(
                            &raw_sgb,
                            inherited,
                            sg_overrides.get(&obj.instance_id),
                            hook,
                        )
                        .is_err()
                    {
                        builder.skipped_groups += 1;
                    }
                    continue;
                }

                let pos = obj.transform.translation;
                if !frame.includes_xz(pos[0], pos[2]) {
                    continue;
                }
                load_ward_non_sg_instance(builder, obj, layer_name, frame, hook)?;
            }
        }
    }
    Ok((skipped_houses, empty_neighbor_plots_loaded))
}

fn load_ward_non_sg_instance(
    builder: &mut SceneBuilder<'_>,
    obj: &InstanceObject,
    layer_name: &str,
    frame: &WardFrame,
    hook: &mut NoopBuildHook,
) -> Result<()> {
    match &obj.data {
        LayerEntryData::BgPart(bg) => {
            if !bg.visible || bg.asset_path.value.is_empty() {
                return Ok(());
            }
            let mut stripped = bg.clone();
            stripped.collision_type = ModelCollisionType::None;
            stripped.collision_asset_path = HeapString::default();
            let transformed = InstanceObject {
                instance_id: obj.instance_id,
                name: obj.name.clone(),
                transform: frame.transform_rigid(&obj.transform),
                data: LayerEntryData::BgPart(stripped),
            };
            builder.process_standalone_instance(
                &transformed,
                layer_name,
                OwnerTag::WORLD,
                false,
                hook,
            )
        }
        LayerEntryData::Light(_) | LayerEntryData::Vfx(_) => {
            let mut transformed = obj.clone();
            transformed.transform = frame.transform_rigid(&obj.transform);
            builder.process_standalone_instance(
                &transformed,
                layer_name,
                OwnerTag::WORLD,
                false,
                hook,
            )
        }
        _ => Ok(()),
    }
}

/// Resolves the plot-local rigid transform and half-extents of the retail housing plot
/// containment box (`MapRange` in `planmap.lgb`, matching `sub_14072D9B0`).
pub fn load_plot_map_range(
    assets: &mut GameAssets,
    territory_id: u16,
    plot_number: u8,
    plot_world: Mat4,
) -> Option<(Mat4, Vec3)> {
    let bg_name = assets.territory_bg.get(&territory_id)?.clone();
    let level_dir = bg_name
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or(bg_name.as_str());
    let planmap_path = format!("bg/{level_dir}/planmap.lgb");
    let bytes = assets.read_bytes(&planmap_path).ok()?;
    let lgb = Lgb::from_existing(Platform::Win32, &bytes).ok()?;
    let target_block_id = plot_number.saturating_sub(1);
    let (_, plot_rot, plot_trans) = plot_world.to_scale_rotation_translation();
    let plot_rigid_inv = Mat4::from_rotation_translation(plot_rot, plot_trans).inverse();

    for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            for obj in &layer.objects {
                if let LayerEntryData::MapRange(mr) = &obj.data
                    && mr.housing_enabled
                    && mr.housing_subdivision == 0
                    && mr.housing_block_id == target_block_id
                {
                    let mr_rot = Quat::from_euler(
                        EulerRot::XYZ,
                        obj.transform.rotation[0],
                        obj.transform.rotation[1],
                        obj.transform.rotation[2],
                    );
                    let mr_rigid = Mat4::from_rotation_translation(
                        mr_rot,
                        Vec3::from(obj.transform.translation),
                    );
                    return Some((
                        plot_rigid_inv * mr_rigid,
                        Vec3::from(obj.transform.scale).abs(),
                    ));
                }
            }
        }
    }
    None
}

/// Resolves the `planmap.lgb` housing plot `MapRange` for a studio representative `*_house.sgb`.
pub(super) fn load_representative_plot_map_range(
    assets: &mut GameAssets,
    plot_sgb_path: &str,
) -> Option<(Mat4, Vec3)> {
    let (plot_number, _) = parse_house_sgb_meta(plot_sgb_path)?;
    let file_name = plot_sgb_path.rsplit('/').next()?.to_ascii_lowercase();
    let district = if file_name.starts_with("s1h0_") {
        HousingDistrict::Mist
    } else if file_name.starts_with("f1h0_") {
        HousingDistrict::LavenderBeds
    } else if file_name.starts_with("w1h0_") {
        HousingDistrict::Goblet
    } else if file_name.starts_with("e1h0_") {
        HousingDistrict::Shirogane
    } else if file_name.starts_with("r1h0_") {
        HousingDistrict::Empyreum
    } else {
        return None;
    };
    let territory_id = district.ward_territory_id();
    let (_, _, _, lgb) = load_territory_lgb_bytes(assets, territory_id).ok()?;
    let plots = extract_ward_plots_from_lgb(&lgb);
    let plot = plots.into_iter().find(|p| p.plot_number == plot_number)?;
    load_plot_map_range(assets, territory_id, plot.plot_number, plot.world)
}
