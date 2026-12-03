use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::layer::{InstanceObject, Layer, LayerEntryData};
use physis::sgb::Sgb;
use physis::{Platform, ReadableFile};

use super::super::FixtureMount;
use super::super::ids::{ExteriorFixtureKind, FixtureSlot, SceneOwner};
use super::sgb_parts::{HouseSgbPartTable, parse_house_sgb_part_table};
use crate::assets::sgb_directory::{layer_offsets, member_offsets};
use crate::assets::{GameAssets, normalize_path, read_f32, read_u32};
use crate::housing_assets::HousingAssetTables;
use crate::model::StoredHouseExterior;
use crate::scene::OwnerTag;
use crate::scene::builder::{InheritanceContext, NoopBuildHook, SceneBuilder};
use crate::scene::sgb::{extract_shared_group_overrides, find_scn1_chunk};

#[derive(Clone, Copy, Debug, Default)]
struct ExteriorMarkerMounts {
    signboard_world: Option<Mat4>,
    roof_decor_world: Option<Mat4>,
}

fn option_marker(bytes: &[u8], object: usize) -> Option<Mat4> {
    let record = bytes.get(object..)?.get(..48)?;
    if read_u32(record, 0).ok()? != 68 {
        return None;
    }
    let vec3 = |at: usize| -> Option<Vec3> {
        let v = Vec3::from_array([
            read_f32(record, at).ok()?,
            read_f32(record, at + 4).ok()?,
            read_f32(record, at + 8).ok()?,
        ]);
        v.is_finite().then_some(v)
    };
    let translation = vec3(12)?;
    let rotation = vec3(24)?;
    let scale = vec3(36)?;
    let matrix = Mat4::from_scale_rotation_translation(
        scale,
        Quat::from_euler(EulerRot::XYZ, rotation.x, rotation.y, rotation.z),
        translation,
    );
    matrix.is_finite().then_some(matrix)
}

/// First finite retail TargetMarker (type 68) on the selected wall or roof.
pub fn extract_sgb_option_marker_transform(bytes: &[u8]) -> Option<Mat4> {
    let scn = find_scn1_chunk(bytes)?;
    layer_offsets(bytes, scn, 64, 256)
        .flat_map(|layer| member_offsets(bytes, layer, 4096))
        .find_map(|obj| option_marker(bytes, obj))
}

fn resolve_parent_fixture_markers(
    assets: &mut GameAssets,
    housing: &HousingAssetTables,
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
                        housing
                            .exterior_part_sgb(assets, fixture_id, kind, &raw_sgb)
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
                    if !world.is_finite() {
                        continue;
                    }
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
    housing: &'a HousingAssetTables,
    part_table: &'a HouseSgbPartTable,
    member_overrides: &'a HashMap<u32, HashMap<u32, bool>>,
    exterior: &'a StoredHouseExterior,
    markers: ExteriorMarkerMounts,
}

pub(super) fn load_plot_house_sgb(
    builder: &mut SceneBuilder<'_>,
    housing: &HousingAssetTables,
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
    let markers =
        resolve_parent_fixture_markers(builder.assets, housing, &parsed, &part_table, exterior);
    let plot_ctx = ExteriorPlotContext {
        housing,
        part_table: &part_table,
        member_overrides: &member_overrides,
        exterior,
        markers,
    };

    let mut hook = NoopBuildHook::default();
    for section in &parsed.sections {
        for lg in &section.layer_groups {
            for layer in &lg.layers {
                process_plot_layer(builder, layer, &plot_ctx, &mut hook)?;
            }
        }
    }
    Ok(())
}

fn process_plot_layer(
    builder: &mut SceneBuilder<'_>,
    layer: &Layer,
    plot_ctx: &ExteriorPlotContext<'_>,
    hook: &mut NoopBuildHook,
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
                    plot_ctx,
                    hook,
                );
                continue;
            }
        }
        builder.process_standalone_instance(obj, layer_name, OwnerTag::WORLD, false, hook)?;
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
    plot_ctx: &ExteriorPlotContext<'_>,
    hook: &mut NoopBuildHook,
) {
    let exterior = plot_ctx.exterior;
    let markers = plot_ctx.markers;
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
    builder.mounts.push(
        FixtureMount {
            slot,
            world,
            default_sgb: spec.raw_sgb.clone(),
            is_chandelier: false,
            is_door_back: false,
            layer_name: spec.layer_name.to_owned(),
            layout_instance_id: Some(spec.obj.instance_id),
            member_overrides: spec.overrides.clone(),
        }
        .to_scene_mount(),
    );

    let fixture_id = exterior.part_id(spec.ext_kind);
    let target_sgb = if fixture_id > 0 {
        plot_ctx
            .housing
            .exterior_part_sgb(builder.assets, fixture_id, spec.ext_kind, &spec.raw_sgb)
            .unwrap_or(spec.raw_sgb)
    } else {
        spec.raw_sgb
    };
    let stain = exterior.part_stain(spec.ext_kind);
    let eff_stain = if stain == u8::MAX { 0 } else { stain };
    let inherited = InheritanceContext::mounted_child(
        world,
        eff_stain,
        SceneOwner::Fixture(slot).to_owner_tag(),
        false,
        spec.layer_name,
    );
    if builder
        .instantiate_sgb(&target_sgb, inherited, spec.overrides.as_ref(), hook)
        .is_err()
    {
        builder.skipped_groups += 1;
    }
}
