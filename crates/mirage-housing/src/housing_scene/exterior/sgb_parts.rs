use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow};
use glam::{EulerRot, Mat4, Quat, Vec3};
use physis::layer::{InstanceObject, LayerEntryData, ModelCollisionType, Transformation};
use physis::sgb::Sgb;
use physis::string_heap::HeapString;
use physis::{Platform, ReadableFile};

use super::super::ids::ExteriorFixtureKind;
use crate::assets::{normalize_path, read_i32, read_u32};
use crate::scene::OwnerTag;
use crate::scene::builder::{InheritanceContext, NoopBuildHook, SceneBuilder};
use crate::scene::sgb::{extract_shared_group_overrides, find_scn1_chunk};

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
pub(in crate::housing_scene) fn load_empty_plot_ground(
    builder: &mut SceneBuilder<'_>,
    plot_sgb_path: &str,
    plot_world_local: Mat4,
    layer_name: &str,
    hook: &mut NoopBuildHook,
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
                            builder.process_standalone_instance(
                                &transformed,
                                eff_layer,
                                OwnerTag::WORLD,
                                false,
                                hook,
                            )?;
                        }
                        LayerEntryData::SharedGroup(sg) => {
                            let raw_sgb = normalize_path(&sg.asset_path.value);
                            if raw_sgb.is_empty() || raw_sgb.contains("_blank.sgb") {
                                continue;
                            }
                            let mut inherited = InheritanceContext::mounted_child(
                                combined,
                                0,
                                OwnerTag::WORLD,
                                false,
                                eff_layer,
                            );
                            inherited.collect_collision = false;
                            if builder
                                .instantiate_sgb(
                                    &raw_sgb,
                                    inherited,
                                    member_overrides.get(&obj.instance_id),
                                    hook,
                                )
                                .is_err()
                            {
                                builder.skipped_groups += 1;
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
