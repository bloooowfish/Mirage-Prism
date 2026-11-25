use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::Platform;
use physis::ReadableFile;
use physis::layer::{InstanceObject, Layer, LayerEntryData};
use physis::sgb::Sgb;

use crate::assets::env::load_zone_environment;
use crate::assets::{GameAssets, normalize_path, read_i32, read_u32};
use crate::db::StoredHouseExterior;
use crate::editor::scene_adapter::SceneInput;
use crate::scene::builder::{InheritanceContext, ItemCustomContext, SceneBuilder};
use crate::scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, FixtureSlot, SceneOwner, ZoneScope,
};
use crate::scene::sgb::{extract_shared_group_overrides, find_scn1_chunk};
use crate::scene::{FixtureMount, Scene, load_territory_lgb_bytes};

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

pub(super) fn build_exterior_studio_scene(
    assets: &mut GameAssets,
    input: &SceneInput,
) -> Result<Scene> {
    let plot_sgb_path = input
        .exterior_entrance
        .representative_plot_sgb(input.size)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no outdoor plot", input.size))?;
    let target_size = ExteriorEntrance::plot_size_index(input.size)
        .ok_or_else(|| anyhow!("HouseSize {:?} has no plot size index", input.size))?;

    let (bg_name, _, lgb_bytes, lgb) = load_territory_lgb_bytes(assets, input.territory_id)?;
    let mut env = load_zone_environment(assets, &bg_name, &lgb, &lgb_bytes);
    env.is_indoor_housing = false;

    let mut builder = SceneBuilder::new(assets);
    builder.load_light_clips(env.light_clip_path.as_deref(), false);

    load_plot_house_sgb(&mut builder, plot_sgb_path, target_size, &input.exterior)?;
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

    let mut custom = ItemCustomContext::default();
    for section in &parsed.sections {
        for lg in &section.layer_groups {
            for layer in &lg.layers {
                process_plot_layer(
                    builder,
                    layer,
                    &part_table,
                    &member_overrides,
                    exterior,
                    &mut custom,
                )?;
            }
        }
    }
    Ok(())
}

fn process_plot_layer(
    builder: &mut SceneBuilder<'_>,
    layer: &Layer,
    part_table: &HouseSgbPartTable,
    member_overrides: &HashMap<u32, HashMap<u32, bool>>,
    exterior: &StoredHouseExterior,
    custom: &mut ItemCustomContext,
) -> Result<()> {
    let layer_name = layer.header.name.value.as_str();
    for obj in &layer.objects {
        if part_table.suppressed_ids.contains(&obj.instance_id) {
            continue;
        }
        if let LayerEntryData::SharedGroup(sg) = &obj.data {
            let raw_sgb = normalize_path(&sg.asset_path.value);
            if raw_sgb.is_empty() || raw_sgb.contains("_blank.sgb") {
                continue;
            }
            if let Some(&ext_kind) = part_table.active_parts.get(&obj.instance_id) {
                instantiate_exterior_part(
                    builder,
                    PlotPartSpec {
                        obj,
                        layer_name,
                        ext_kind,
                        raw_sgb,
                        overrides: member_overrides.get(&obj.instance_id).cloned(),
                    },
                    exterior,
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
    custom: &mut ItemCustomContext,
) {
    let tf = &spec.obj.transform;
    let rot = Quat::from_euler(
        EulerRot::XYZ,
        tf.rotation[0],
        tf.rotation[1],
        tf.rotation[2],
    );
    let world = Mat4::from_scale_rotation_translation(
        Vec3::from(tf.scale),
        rot,
        Vec3::from(tf.translation),
    );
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
