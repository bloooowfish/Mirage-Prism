use std::collections::HashMap;

use anyhow::{Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};

use super::super::ids::{
    ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope,
};
use super::super::input::SceneInput;
use super::super::ward_terrain::{
    DiscoveredWardPlot, extract_ward_plots_from_lgb, load_plot_map_range,
    load_representative_plot_map_range, load_ward_surroundings, resolve_target_plot,
};
use super::fixtures::load_plot_house_sgb;
use crate::assets::GameAssets;
use crate::assets::env::{ZoneEnvironment, load_zone_environment};
use crate::housing_assets::HousingAssetTables;
use crate::scene::builder::SceneBuilder;
use crate::scene::{DrawItem, MdlQuickMeta, Scene, load_territory_lgb_bytes};

pub(in crate::housing_scene) fn build_exterior_studio_scene(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
    mdl_meta_cache: Option<&mut HashMap<String, MdlQuickMeta>>,
) -> Result<Scene> {
    match input.exterior_surroundings {
        ExteriorSurroundings::MeadowStudio => {
            build_meadow_studio_scene(assets, housing, input, mdl_meta_cache)
        }
        ExteriorSurroundings::FlatStudio => {
            build_flat_studio_scene(assets, housing, input, mdl_meta_cache)
        }
        ExteriorSurroundings::Ward {
            district,
            plot_number,
        } => build_ward_exterior_scene(
            assets,
            housing,
            input,
            district,
            plot_number,
            mdl_meta_cache,
        ),
    }
}

fn build_flat_studio_scene(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
    mdl_meta_cache: Option<&mut HashMap<String, MdlQuickMeta>>,
) -> Result<Scene> {
    let target_size = ExteriorEntrance::plot_size_index(input.size)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no plot size index", input.size))?;
    let plot_sgb_path =
        resolve_exterior_house_sgb(assets, input.size, input.exterior_entrance, None)?;

    let (bg_name, _, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, input.territory_id)?;
    let mut env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
    env.is_indoor_housing = false;
    // Ignore distant finite ward EnvSpace boxes that do not cover the FlatStudio origin.
    env.env_spaces
        .retain(|sp| !sp.is_finite_volume() || sp.containment_weight(Vec3::ZERO) > 0.0);
    ensure_studio_precipitation_weathers(assets, &mut env);

    let mut builder = match mdl_meta_cache {
        Some(cache) => SceneBuilder::with_mdl_meta_cache(assets, cache),
        None => SceneBuilder::new(assets),
    };
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(
        &mut builder,
        housing,
        &plot_sgb_path,
        target_size,
        &input.exterior,
    )?;
    if let Some((rigid, ext)) = load_representative_plot_map_range(builder.assets, &plot_sgb_path) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    super::super::load_input_objects(&mut builder, housing, ZoneScope::Exterior, &input.objects)?;

    let summary = format!(
        "exterior studio ({:?} {:?}) | plot+fixtures+items={} draws, objects={}, lights={}",
        input.size,
        input.exterior_entrance,
        builder.draw_items.len(),
        input.objects.len(),
        builder.point_lights.len(),
    );
    Ok(builder.finish(
        input.territory_id,
        input.light_level.min(5),
        input.enable_ssao,
        env,
        summary,
    ))
}

fn build_meadow_studio_scene(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
    mdl_meta_cache: Option<&mut HashMap<String, MdlQuickMeta>>,
) -> Result<Scene> {
    let target_size = ExteriorEntrance::plot_size_index(input.size)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no plot size index", input.size))?;
    let plot_sgb_path =
        resolve_exterior_house_sgb(assets, input.size, input.exterior_entrance, None)?;

    let (bg_name, _, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, input.territory_id)?;
    let mut env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
    env.is_indoor_housing = false;
    // Ignore distant finite ward EnvSpace boxes that do not cover the MeadowStudio origin.
    env.env_spaces
        .retain(|sp| !sp.is_finite_volume() || sp.containment_weight(Vec3::ZERO) > 0.0);
    ensure_studio_precipitation_weathers(assets, &mut env);

    let mut builder = match mdl_meta_cache {
        Some(cache) => SceneBuilder::with_mdl_meta_cache(assets, cache),
        None => SceneBuilder::new(assets),
    };
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(
        &mut builder,
        housing,
        &plot_sgb_path,
        target_size,
        &input.exterior,
    )?;
    if let Some((rigid, ext)) = load_representative_plot_map_range(builder.assets, &plot_sgb_path) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    super::super::load_input_objects(&mut builder, housing, ZoneScope::Exterior, &input.objects)?;
    let plot_draw_count = builder.draw_items.len();

    super::super::meadow::load_meadow_surroundings(&mut builder, input.size)?;

    let summary = format!(
        "exterior meadow ({:?} {:?}) | plot={}, total={} draws, objects={}, lights={}",
        input.size,
        input.exterior_entrance,
        plot_draw_count,
        builder.draw_items.len(),
        input.objects.len(),
        builder.point_lights.len(),
    );
    let mut scene = builder.finish(
        input.territory_id,
        input.light_level.min(5),
        input.enable_ssao,
        env,
        summary,
    );
    if let Some((bmin, bmax)) =
        compute_draw_slice_bounds(&scene.draw_items[..plot_draw_count], &scene.mdl_meta_cache)
    {
        scene.bounds_min = bmin;
        scene.bounds_max = bmax;
    }
    Ok(scene)
}

fn build_ward_exterior_scene(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
    input: &SceneInput,
    district: HousingDistrict,
    plot_number: u8,
    mdl_meta_cache: Option<&mut HashMap<String, MdlQuickMeta>>,
) -> Result<Scene> {
    let target_size = ExteriorEntrance::plot_size_index(input.size)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no plot size index", input.size))?;
    let territory_id = district.ward_territory_id();
    let (bg_name, _, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, territory_id)?;
    let plots = extract_ward_plots_from_lgb(&lgb);
    let target_plot = resolve_target_plot(&plots, plot_number)?.clone();
    let plot_inv = target_plot.world.inverse();

    let mut env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
    env.is_indoor_housing = false;
    transform_env_spaces(&mut env, plot_inv);

    let plot_sgb_path = resolve_exterior_house_sgb(
        assets,
        input.size,
        input.exterior_entrance,
        Some(&target_plot),
    )?;

    let mut builder = match mdl_meta_cache {
        Some(cache) => SceneBuilder::with_mdl_meta_cache(assets, cache),
        None => SceneBuilder::new(assets),
    };
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(
        &mut builder,
        housing,
        &plot_sgb_path,
        target_size,
        &input.exterior,
    )?;
    if let Some((rigid, ext)) = load_plot_map_range(
        builder.assets,
        territory_id,
        target_plot.plot_number,
        target_plot.world,
    ) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    super::super::load_input_objects(&mut builder, housing, ZoneScope::Exterior, &input.objects)?;
    let plot_draw_count = builder.draw_items.len();

    let stats = load_ward_surroundings(
        &mut builder,
        &plots,
        &target_plot,
        &bg_name,
        &lgb,
        &lgb_bytes,
    )?;

    let summary = format!(
        "exterior ward ({district:?} plot #{} {:?}) | total={} draws (plot={}, plates={}, empty_plots={}, skipped_houses={}), objects={}, lights={}",
        target_plot.plot_number,
        input.size,
        builder.draw_items.len(),
        plot_draw_count,
        stats.terrain_plates_loaded,
        stats.empty_neighbor_plots_loaded,
        stats.skipped_house_instances,
        input.objects.len(),
        builder.point_lights.len(),
    );
    let mut scene = builder.finish(
        territory_id,
        input.light_level.min(5),
        input.enable_ssao,
        env,
        summary,
    );
    if let Some((bmin, bmax)) =
        compute_draw_slice_bounds(&scene.draw_items[..plot_draw_count], &scene.mdl_meta_cache)
    {
        scene.bounds_min = bmin;
        scene.bounds_max = bmax;
    }
    Ok(scene)
}

fn resolve_exterior_house_sgb(
    assets: &GameAssets,
    size: HouseSize,
    entrance: ExteriorEntrance,
    ward_plot: Option<&DiscoveredWardPlot>,
) -> Result<String> {
    if let Some(plot) = ward_plot
        && plot.size == size
        && assets.exists(&plot.sgb_path)
    {
        return Ok(plot.sgb_path.clone());
    }
    entrance
        .representative_plot_sgb(size)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no outdoor plot", size))
}

fn transform_env_spaces(env: &mut ZoneEnvironment, plot_inv: Mat4) {
    let (_, inv_rot, inv_trans) = plot_inv.to_scale_rotation_translation();
    for sp in &mut env.env_spaces {
        if !sp.is_finite_volume() {
            continue;
        }
        sp.center = inv_rot * sp.center + inv_trans;
        let old_rot = Quat::from_euler(
            EulerRot::XYZ,
            sp.rotation[0],
            sp.rotation[1],
            sp.rotation[2],
        );
        let (rx, ry, rz) = (inv_rot * old_rot).normalize().to_euler(EulerRot::XYZ);
        sp.rotation = [rx, ry, rz];
    }
}

fn compute_draw_slice_bounds(
    items: &[DrawItem],
    mdl_meta_cache: &HashMap<String, MdlQuickMeta>,
) -> Option<(Vec3, Vec3)> {
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    for item in items {
        let Some(meta) = mdl_meta_cache.get(&item.mdl_path) else {
            continue;
        };
        if !meta.bounds_min.is_finite() || !meta.bounds_max.is_finite() {
            continue;
        }
        for ix in 0..2 {
            for iy in 0..2 {
                for iz in 0..2 {
                    let c = Vec4::new(
                        if ix == 0 {
                            meta.bounds_min.x
                        } else {
                            meta.bounds_max.x
                        },
                        if iy == 0 {
                            meta.bounds_min.y
                        } else {
                            meta.bounds_max.y
                        },
                        if iz == 0 {
                            meta.bounds_min.z
                        } else {
                            meta.bounds_max.z
                        },
                        1.0,
                    );
                    let w = (item.world * c).truncate();
                    bmin = bmin.min(w);
                    bmax = bmax.max(w);
                }
            }
        }
    }
    (bmin.is_finite() && bmax.is_finite()).then_some((bmin, bmax))
}

/// Ensures studio surroundings offer Rain (`7`) and Snow (`15`) in the Weather selector
/// even when a housing ward's own LVB omits Snow (all 4 ARR/SB districts) or Rain.
fn ensure_studio_precipitation_weathers(assets: &mut GameAssets, env: &mut ZoneEnvironment) {
    let donor_weathers = [
        (7u16, HousingDistrict::LavenderBeds),
        (15u16, HousingDistrict::Empyreum),
    ];
    for (weather_id, donor_district) in donor_weathers {
        if env
            .weather_presets
            .iter()
            .any(|p| p.weather_id == weather_id)
        {
            continue;
        }
        let donor_tid = donor_district.ward_territory_id();
        if let Some(cached) = assets.cached_studio_precip(donor_tid, weather_id) {
            if let Some(preset) = cached {
                env.weather_presets.push(preset.clone());
            }
            continue;
        }
        let Ok((bg_name, _, lgb_bytes, lgb)) = load_territory_lgb_bytes(assets, donor_tid) else {
            assets.insert_studio_precip_cache(donor_tid, weather_id, None);
            continue;
        };
        let donor_env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
        let found = donor_env
            .weather_presets
            .into_iter()
            .find(|p| p.weather_id == weather_id);
        assets.insert_studio_precip_cache(donor_tid, weather_id, found.clone());
        if let Some(preset) = found {
            env.weather_presets.push(preset);
        }
    }
}
