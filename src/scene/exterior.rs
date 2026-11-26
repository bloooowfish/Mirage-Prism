use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{InstanceObject, Layer, LayerEntryData, ModelCollisionType, Transformation};
use physis::sgb::Sgb;
use physis::string_heap::HeapString;

use crate::assets::env::{ZoneEnvironment, load_zone_environment};
use crate::assets::{GameAssets, normalize_path, read_i32, read_u32};
use crate::db::StoredHouseExterior;
use crate::editor::scene_adapter::SceneInput;
use crate::scene::builder::{InheritanceContext, ItemCustomContext, SceneBuilder};
use crate::scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, HouseSize,
    HousingDistrict, SceneOwner, ZoneScope,
};
use crate::scene::sgb::{extract_shared_group_overrides, find_scn1_chunk};
use crate::scene::ward_terrain::{
    DiscoveredWardPlot, extract_ward_plots_from_lgb, load_plot_map_range,
    load_representative_plot_map_range, load_ward_surroundings, resolve_target_plot,
};
use crate::scene::{DrawItem, FixtureMount, MdlQuickMeta, Scene, load_territory_lgb_bytes};

#[derive(Debug, Default)]
pub(crate) struct HouseSgbPartTable {
    pub active_parts: HashMap<u32, ExteriorFixtureKind>,
    pub suppressed_ids: HashSet<u32>,
}

/// Parses the `SCN1` `f[11]` housing state member table in a `*_house.sgb` buffer.
/// Keeps instances belonging to `gid == 3` (fences) or `gid == target_size` (`0`=S, `1`=M, `2`=L),
/// and records all other house-size group instances in `suppressed_ids`.
pub(crate) fn parse_house_sgb_part_table(
    bytes: &[u8],
    target_size: u8,
) -> Option<HouseSgbPartTable> {
    let scn = find_scn1_chunk(bytes)?;
    let f11 = read_i32(bytes, scn + 8 + 44).ok()?;
    if f11 <= 0 {
        return None;
    }
    let base11 = (scn + 8).checked_add(f11 as usize)?;
    let tbl_rel = read_i32(bytes, base11 + 32).ok()?;
    let tbl_cnt = usize::try_from(read_u32(bytes, base11 + 36).ok()?).ok()?;
    if tbl_rel <= 0 || tbl_cnt == 0 || tbl_cnt > 16 {
        return None;
    }
    let tbl_off = base11.checked_add(tbl_rel as usize)?;
    let target_gid = u32::from(target_size);

    let mut table = HouseSgbPartTable::default();
    for i in 0..tbl_cnt {
        let row_base = tbl_off.checked_add(i.checked_mul(40)?)?;
        let gid = read_u32(bytes, row_base).ok()?;
        let eoff = usize::try_from(read_u32(bytes, row_base + 32).ok()?).ok()?;
        let ecnt = usize::try_from(read_u32(bytes, row_base + 36).ok()?).ok()?;
        let entries_base = row_base.checked_add(eoff)?;
        let active = gid == 3 || gid == target_gid;
        for j in 0..ecnt {
            let item_off = entries_base.checked_add(j.checked_mul(16)?)?;
            let inst_id = read_u32(bytes, item_off).ok()?;
            let part_idx = read_u32(bytes, item_off + 4).ok()?;
            if active {
                if let Some(kind) = ExteriorFixtureKind::from_sgb_part_index(part_idx) {
                    table.active_parts.insert(inst_id, kind);
                }
            } else {
                table.suppressed_ids.insert(inst_id);
            }
        }
    }
    Some(table)
}

/// Parses `SCN1` `f[11]` in a `*_house.sgb` and collects every housing-structure and fence
/// `instance_id` across all house sizes so neighboring plots render only their empty flat plot ground.
pub(crate) fn parse_house_sgb_all_building_ids(bytes: &[u8]) -> HashSet<u32> {
    let mut ids = HashSet::new();
    let Some(scn) = find_scn1_chunk(bytes) else {
        return ids;
    };
    let Ok(f11) = read_i32(bytes, scn + 8 + 44) else {
        return ids;
    };
    if f11 <= 0 {
        return ids;
    }
    let Some(base11) = (scn + 8).checked_add(f11 as usize) else {
        return ids;
    };
    let (Ok(tbl_rel), Ok(tbl_cnt_raw)) =
        (read_i32(bytes, base11 + 32), read_u32(bytes, base11 + 36))
    else {
        return ids;
    };
    let Ok(tbl_cnt) = usize::try_from(tbl_cnt_raw) else {
        return ids;
    };
    if tbl_rel <= 0 || tbl_cnt == 0 || tbl_cnt > 16 {
        return ids;
    }
    let Some(tbl_off) = base11.checked_add(tbl_rel as usize) else {
        return ids;
    };
    for i in 0..tbl_cnt {
        let Some(row_base) = tbl_off.checked_add(i * 40) else {
            break;
        };
        let (Ok(eoff_raw), Ok(ecnt_raw)) = (
            read_u32(bytes, row_base + 32),
            read_u32(bytes, row_base + 36),
        ) else {
            break;
        };
        let (Ok(eoff), Ok(ecnt)) = (usize::try_from(eoff_raw), usize::try_from(ecnt_raw)) else {
            break;
        };
        let Some(entries_base) = row_base.checked_add(eoff) else {
            break;
        };
        for j in 0..ecnt {
            let Some(item_off) = entries_base.checked_add(j * 16) else {
                break;
            };
            if let Ok(inst_id) = read_u32(bytes, item_off) {
                ids.insert(inst_id);
            }
        }
    }
    ids
}

/// Loads only the empty flat plot ground pad (`*_toti*.mdl` and non-building pad geometry)
/// from an unoccupied neighbor's `*_house.sgb`, omitting all houses, fences, and `_blank.sgb` VFX.
pub(in crate::scene) fn load_empty_plot_ground(
    builder: &mut SceneBuilder<'_>,
    plot_sgb_path: &str,
    plot_world_local: Mat4,
    layer_name: &str,
    custom: &mut ItemCustomContext,
) -> Result<usize> {
    let bytes = builder
        .assets
        .read_bytes(plot_sgb_path)
        .with_context(|| format!("Failed reading empty plot SGB {plot_sgb_path}"))?;
    let parsed = Sgb::from_existing(Platform::Win32, &bytes)
        .map_err(|e| anyhow!("Failed parsing empty plot SGB {plot_sgb_path}: {e:?}"))?;
    let suppressed = parse_house_sgb_all_building_ids(&bytes);
    let member_overrides = extract_shared_group_overrides(&bytes);

    let draws_before = builder.draw_items.len();
    for section in &parsed.sections {
        for lg in &section.layer_groups {
            for layer in &lg.layers {
                let eff_layer = if layer.header.name.value.is_empty() {
                    layer_name
                } else {
                    layer.header.name.value.as_str()
                };
                for obj in &layer.objects {
                    if suppressed.contains(&obj.instance_id) {
                        continue;
                    }
                    let obj_rot = Quat::from_euler(
                        EulerRot::XYZ,
                        obj.transform.rotation[0],
                        obj.transform.rotation[1],
                        obj.transform.rotation[2],
                    );
                    let obj_local = Mat4::from_scale_rotation_translation(
                        Vec3::from(obj.transform.scale),
                        obj_rot,
                        Vec3::from(obj.transform.translation),
                    );
                    let combined = plot_world_local * obj_local;
                    match &obj.data {
                        LayerEntryData::BgPart(bg) => {
                            if !bg.visible || bg.asset_path.value.is_empty() {
                                continue;
                            }
                            let (scale, rot, translation) =
                                combined.to_scale_rotation_translation();
                            let (rx, ry, rz) = rot.normalize().to_euler(EulerRot::XYZ);
                            let mut stripped = bg.clone();
                            stripped.collision_type = ModelCollisionType::None;
                            stripped.collision_asset_path = HeapString::default();
                            let transformed = InstanceObject {
                                instance_id: obj.instance_id,
                                name: obj.name.clone(),
                                transform: Transformation {
                                    translation: translation.to_array(),
                                    rotation: [rx, ry, rz],
                                    scale: scale.to_array(),
                                },
                                data: LayerEntryData::BgPart(stripped),
                            };
                            builder.process_plot_shell_instance(&transformed, eff_layer, custom)?;
                        }
                        LayerEntryData::SharedGroup(sg) => {
                            let raw_sgb = normalize_path(&sg.asset_path.value);
                            if raw_sgb.is_empty() || raw_sgb.contains("_blank.sgb") {
                                continue;
                            }
                            let mut inherited = InheritanceContext::exterior_part(
                                combined,
                                0,
                                SceneOwner::Shell,
                                eff_layer,
                            );
                            inherited.collect_collision = false;
                            if let Err(err) = builder.instantiate_sgb(
                                &raw_sgb,
                                custom,
                                inherited,
                                member_overrides.get(&obj.instance_id),
                            ) {
                                eprintln!(
                                    "[ward] warning: empty plot shared group {raw_sgb}: {err:#}"
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(builder.draw_items.len().saturating_sub(draws_before))
}

pub(super) fn build_exterior_studio_scene(
    assets: &mut GameAssets,
    input: &SceneInput,
) -> Result<Scene> {
    match input.exterior_surroundings {
        ExteriorSurroundings::MeadowStudio => build_meadow_studio_scene(assets, input),
        ExteriorSurroundings::FlatStudio => build_flat_studio_scene(assets, input),
        ExteriorSurroundings::Ward {
            district,
            plot_number,
        } => build_ward_exterior_scene(assets, input, district, plot_number),
    }
}

fn build_flat_studio_scene(assets: &mut GameAssets, input: &SceneInput) -> Result<Scene> {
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

    let mut builder = SceneBuilder::new(assets);
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(&mut builder, &plot_sgb_path, target_size, &input.exterior)?;
    if let Some((rigid, ext)) = load_representative_plot_map_range(builder.assets, &plot_sgb_path) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    builder.load_input_objects(ZoneScope::Exterior, &input.objects)?;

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

fn build_meadow_studio_scene(assets: &mut GameAssets, input: &SceneInput) -> Result<Scene> {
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

    let mut builder = SceneBuilder::new(assets);
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(&mut builder, &plot_sgb_path, target_size, &input.exterior)?;
    if let Some((rigid, ext)) = load_representative_plot_map_range(builder.assets, &plot_sgb_path) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    builder.load_input_objects(ZoneScope::Exterior, &input.objects)?;
    let plot_draw_count = builder.draw_items.len();

    crate::scene::meadow::load_meadow_surroundings(&mut builder, input.size)?;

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
    input: &SceneInput,
    district: HousingDistrict,
    plot_number: u8,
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

    let mut builder = SceneBuilder::new(assets);
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(&mut builder, &plot_sgb_path, target_size, &input.exterior)?;
    if let Some((rigid, ext)) = load_plot_map_range(
        builder.assets,
        territory_id,
        target_plot.plot_number,
        target_plot.world,
    ) {
        builder.shell_collision.add_plot_range(rigid, ext);
    }
    builder.load_input_objects(ZoneScope::Exterior, &input.objects)?;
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

#[derive(Clone, Copy, Debug, Default)]
struct ExteriorMarkerMounts {
    signboard_world: Option<Mat4>,
    roof_decor_world: Option<Mat4>,
}

fn read_f32(bytes: &[u8], off: usize) -> Option<f32> {
    let slice: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(slice))
}

fn checked_rel(base: usize, rel: i32) -> Option<usize> {
    base.checked_add_signed(rel as isize)
}

fn scan_layer_option_marker(bytes: &[u8], io_base: usize, io_cnt: usize) -> Option<Mat4> {
    for oi in 0..io_cnt {
        let o_rel = read_i32(bytes, io_base.checked_add(oi * 4)?).ok()?;
        let Some(ob) = checked_rel(io_base, o_rel) else {
            continue;
        };
        if read_u32(bytes, ob).ok()? != 68 {
            continue;
        }
        let tx = read_f32(bytes, ob + 12)?;
        let ty = read_f32(bytes, ob + 16)?;
        let tz = read_f32(bytes, ob + 20)?;
        let rx = read_f32(bytes, ob + 24)?;
        let ry = read_f32(bytes, ob + 28)?;
        let rz = read_f32(bytes, ob + 32)?;
        let sx = read_f32(bytes, ob + 36)?;
        let sy = read_f32(bytes, ob + 40)?;
        let sz = read_f32(bytes, ob + 44)?;
        let rot = Quat::from_euler(EulerRot::XYZ, rx, ry, rz);
        return Some(Mat4::from_scale_rotation_translation(
            Vec3::new(sx, sy, sz),
            rot,
            Vec3::new(tx, ty, tz),
        ));
    }
    None
}

/// Extracts the local transform of the first retail `PositionMarker` (`asset_type == 68`)
/// embedded in a wall or roof `.sgb` asset, used to position `Signboard` (`opt_sg`) and
/// `RoofDecor` (`opt_rf`) fixtures relative to the active exterior structure.
pub(crate) fn extract_sgb_option_marker_transform(bytes: &[u8]) -> Option<Mat4> {
    let scn = find_scn1_chunk(bytes)?;
    let body = scn + 8;
    let lg_rel = read_i32(bytes, body).ok()?;
    let lg_cnt = usize::try_from(read_u32(bytes, body + 4).ok()?)
        .ok()?
        .min(64);
    let lg_base = checked_rel(body, lg_rel)?;

    for gi in 0..lg_cnt {
        let gb = lg_base.checked_add(gi * 24)?;
        let lo_rel = read_i32(bytes, gb + 8).ok()?;
        let l_cnt = usize::try_from(read_u32(bytes, gb + 12).ok()?)
            .ok()?
            .min(256);
        let Some(lo_base) = checked_rel(gb, lo_rel) else {
            continue;
        };
        for li in 0..l_cnt {
            let l_rel = read_i32(bytes, lo_base.checked_add(li * 4)?).ok()?;
            let Some(lb) = checked_rel(lo_base, l_rel) else {
                continue;
            };
            let io_rel = read_i32(bytes, lb + 8).ok()?;
            let io_cnt = usize::try_from(read_u32(bytes, lb + 12).ok()?)
                .ok()?
                .min(4096);
            let Some(io_base) = checked_rel(lb, io_rel) else {
                continue;
            };
            if let Some(marker) = scan_layer_option_marker(bytes, io_base, io_cnt) {
                return Some(marker);
            }
        }
    }
    None
}

fn resolve_parent_fixture_markers(
    assets: &mut GameAssets,
    parsed: &Sgb,
    part_table: &HouseSgbPartTable,
    exterior: &StoredHouseExterior,
) -> ExteriorMarkerMounts {
    let mut markers = ExteriorMarkerMounts::default();
    for section in &parsed.sections {
        for lg in &section.layer_groups {
            for layer in &lg.layers {
                for obj in &layer.objects {
                    if part_table.suppressed_ids.contains(&obj.instance_id) {
                        continue;
                    }
                    let Some(&kind) = part_table.active_parts.get(&obj.instance_id) else {
                        continue;
                    };
                    if !matches!(kind, ExteriorFixtureKind::Wall | ExteriorFixtureKind::Roof) {
                        continue;
                    }
                    let LayerEntryData::SharedGroup(sg) = &obj.data else {
                        continue;
                    };
                    let raw_sgb = normalize_path(&sg.asset_path.value);
                    if raw_sgb.is_empty() || raw_sgb.contains("_blank.sgb") {
                        continue;
                    }
                    let fixture_id = exterior.part_id(kind);
                    let target_sgb = if fixture_id > 0 {
                        assets
                            .exterior_part_sgb(fixture_id, kind, &raw_sgb)
                            .unwrap_or(raw_sgb)
                    } else {
                        raw_sgb
                    };
                    let Ok(bytes) = assets.read_bytes(&target_sgb) else {
                        continue;
                    };
                    let Some(marker_local) = extract_sgb_option_marker_transform(&bytes) else {
                        continue;
                    };
                    let tf = &obj.transform;
                    let rot = Quat::from_euler(
                        EulerRot::XYZ,
                        tf.rotation[0],
                        tf.rotation[1],
                        tf.rotation[2],
                    );
                    let parent_world = Mat4::from_scale_rotation_translation(
                        Vec3::from(tf.scale),
                        rot,
                        Vec3::from(tf.translation),
                    );
                    let world = parent_world * marker_local;
                    match kind {
                        ExteriorFixtureKind::Wall => markers.signboard_world = Some(world),
                        ExteriorFixtureKind::Roof => markers.roof_decor_world = Some(world),
                        _ => {}
                    }
                }
            }
        }
    }
    markers
}

struct ExteriorPlotContext<'a> {
    part_table: &'a HouseSgbPartTable,
    member_overrides: &'a HashMap<u32, HashMap<u32, bool>>,
    exterior: &'a StoredHouseExterior,
    markers: ExteriorMarkerMounts,
}

fn load_plot_house_sgb(
    builder: &mut SceneBuilder<'_>,
    plot_sgb_path: &str,
    target_size: u8,
    exterior: &StoredHouseExterior,
) -> Result<()> {
    let bytes = builder
        .assets
        .read_bytes(plot_sgb_path)
        .with_context(|| format!("Failed reading plot SGB {plot_sgb_path}"))?;
    let parsed = Sgb::from_existing(Platform::Win32, &bytes)
        .map_err(|e| anyhow!("Failed parsing plot SGB {plot_sgb_path}: {e:?}"))?;
    let part_table = parse_house_sgb_part_table(&bytes, target_size)
        .ok_or_else(|| anyhow!("Plot SGB {plot_sgb_path} missing housing part table"))?;
    let member_overrides = extract_shared_group_overrides(&bytes);
    let markers = resolve_parent_fixture_markers(builder.assets, &parsed, &part_table, exterior);
    let plot_ctx = ExteriorPlotContext {
        part_table: &part_table,
        member_overrides: &member_overrides,
        exterior,
        markers,
    };

    let mut custom = ItemCustomContext::default();
    for section in &parsed.sections {
        for lg in &section.layer_groups {
            for layer in &lg.layers {
                process_plot_layer(builder, layer, &plot_ctx, &mut custom)?;
            }
        }
    }
    Ok(())
}

fn process_plot_layer(
    builder: &mut SceneBuilder<'_>,
    layer: &Layer,
    plot_ctx: &ExteriorPlotContext<'_>,
    custom: &mut ItemCustomContext,
) -> Result<()> {
    let layer_name = layer.header.name.value.as_str();
    for obj in &layer.objects {
        if plot_ctx
            .part_table
            .suppressed_ids
            .contains(&obj.instance_id)
        {
            continue;
        }
        if let LayerEntryData::SharedGroup(sg) = &obj.data {
            let raw_sgb = normalize_path(&sg.asset_path.value);
            if raw_sgb.is_empty() || raw_sgb.contains("_blank.sgb") {
                continue;
            }
            if let Some(&ext_kind) = plot_ctx.part_table.active_parts.get(&obj.instance_id) {
                instantiate_exterior_part(
                    builder,
                    PlotPartSpec {
                        obj,
                        layer_name,
                        ext_kind,
                        raw_sgb,
                        overrides: plot_ctx.member_overrides.get(&obj.instance_id).cloned(),
                    },
                    plot_ctx.exterior,
                    plot_ctx.markers,
                    custom,
                );
                continue;
            }
        }
        builder.process_plot_shell_instance(obj, layer_name, custom)?;
    }
    Ok(())
}

struct PlotPartSpec<'a> {
    obj: &'a InstanceObject,
    layer_name: &'a str,
    ext_kind: ExteriorFixtureKind,
    raw_sgb: String,
    overrides: Option<HashMap<u32, bool>>,
}

fn instantiate_exterior_part(
    builder: &mut SceneBuilder<'_>,
    spec: PlotPartSpec<'_>,
    exterior: &StoredHouseExterior,
    markers: ExteriorMarkerMounts,
    custom: &mut ItemCustomContext,
) {
    let tf = &spec.obj.transform;
    let rot = Quat::from_euler(
        EulerRot::XYZ,
        tf.rotation[0],
        tf.rotation[1],
        tf.rotation[2],
    );
    let base_world = Mat4::from_scale_rotation_translation(
        Vec3::from(tf.scale),
        rot,
        Vec3::from(tf.translation),
    );
    let world = match spec.ext_kind {
        ExteriorFixtureKind::Signboard => markers.signboard_world.unwrap_or(base_world),
        ExteriorFixtureKind::RoofDecor => markers.roof_decor_world.unwrap_or(base_world),
        _ => base_world,
    };
    let slot = FixtureSlot::Exterior(spec.ext_kind);
    builder.fixture_mounts.push(FixtureMount {
        slot,
        world,
        default_sgb: spec.raw_sgb.clone(),
        is_chandelier: false,
        is_door_back: false,
        layer_name: spec.layer_name.to_owned(),
        layout_instance_id: Some(spec.obj.instance_id),
        member_overrides: spec.overrides.clone(),
    });

    let fixture_id = exterior.part_id(spec.ext_kind);
    let target_sgb = if fixture_id > 0 {
        builder
            .assets
            .exterior_part_sgb(fixture_id, spec.ext_kind, &spec.raw_sgb)
            .unwrap_or(spec.raw_sgb)
    } else {
        spec.raw_sgb
    };
    let stain = exterior.part_stain(spec.ext_kind);
    let eff_stain = if stain == u8::MAX { 0 } else { stain };
    let inherited = InheritanceContext::exterior_part(
        world,
        eff_stain,
        SceneOwner::Fixture(slot),
        spec.layer_name,
    );
    if let Err(err) =
        builder.instantiate_sgb(&target_sgb, custom, inherited, spec.overrides.as_ref())
    {
        eprintln!("[scene] warning: exterior part {target_sgb}: {err:#}");
    }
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
        let Ok((bg_name, _, lgb_bytes, lgb)) = load_territory_lgb_bytes(assets, donor_tid) else {
            continue;
        };
        let donor_env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
        if let Some(preset) = donor_env
            .weather_presets
            .into_iter()
            .find(|p| p.weather_id == weather_id)
        {
            env.weather_presets.push(preset);
        }
    }
}
