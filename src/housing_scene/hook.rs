use std::collections::HashMap;

use glam::Vec3;
use physis::layer::LayerEntryData;
use physis::sgb::Sgb;

use super::ids::{FixtureSlot, SceneOwner};
use super::lighting::{
    InteriorLayerAction, classify_interior_bgpart_path, classify_interior_bgpart_slot,
    classify_interior_layer_policy,
};
use super::{FixtureMount, TableCustomOptions};
use crate::assets::GameAssets;
use crate::db::{FurnitureObjectData, FurnitureRow, StoredHouseInterior};
use crate::housing_assets::HousingAssetTables;
use crate::scene::{
    BgPartHookInput, LayerPolicy, OwnerTag, SgbBuildHook, SharedGroupDecision, SharedGroupHookInput,
};

/// `SgbBuildHook` for housing interior territory LGB traversal (wall/floor material swaps,
/// chandelier/window/door SGB swaps, and replaceable `FixtureMount` capture).
pub struct InteriorTerritoryHook<'a> {
    pub housing: &'a HousingAssetTables,
    pub interior: &'a StoredHouseInterior,
    pub sgb_state: u8,
}

impl InteriorTerritoryHook<'_> {
    fn resolve_interior_fixture_sgb(
        &self,
        assets: &GameAssets,
        raw_sgb: &str,
        selected: String,
        stain: u8,
    ) -> (String, u8, Option<(FixtureSlot, bool)>) {
        let fix = self.interior;
        let (replacement, fixture_stain, slot_info) = if raw_sgb.contains("_ci_wid") {
            let model = (fix.window_style > 0)
                .then(|| {
                    self.housing
                        .interior_window_sgb(assets, fix.window_style.into())
                })
                .flatten();
            (
                model,
                fix.window_stain,
                (FixtureSlot::InteriorWindow, false),
            )
        } else if raw_sgb.contains("_ci_dor") {
            let model = (fix.door_style > 0)
                .then(|| {
                    self.housing
                        .interior_door_sgb(assets, fix.door_style.into())
                })
                .flatten();
            (model, fix.door_stain, (FixtureSlot::InteriorDoor, false))
        } else if raw_sgb.contains("_cb_dor") {
            let model = (fix.door_style > 0)
                .then(|| {
                    self.housing
                        .interior_door_back_sgb(assets, fix.door_style.into())
                })
                .flatten();
            (model, fix.door_stain, (FixtureSlot::InteriorDoor, true))
        } else {
            return (selected, stain, None);
        };
        (
            replacement.unwrap_or(selected),
            // 0 clears the override, revealing the SGB default; 0xff leaves the dye unchanged.
            if fixture_stain == u8::MAX {
                stain
            } else {
                fixture_stain
            },
            Some(slot_info),
        )
    }
}

impl SgbBuildHook for InteriorTerritoryHook<'_> {
    fn root_sgb_state(&self) -> u8 {
        self.sgb_state
    }

    fn classify_territory_layer(&self, layer_name: &str) -> LayerPolicy {
        classify_interior_layer_policy(self.housing, layer_name, self.interior)
    }

    fn resolve_bg_part_override(
        &self,
        _assets: &GameAssets,
        input: &BgPartHookInput<'_>,
    ) -> (OwnerTag, HashMap<usize, String>) {
        let mut overrides = HashMap::new();
        let path_action = if input.depth == 0 {
            classify_interior_bgpart_path(self.housing, input.mdl_path, self.interior)
        } else {
            None
        };
        let eff_mtrl = match &path_action {
            Some(InteriorLayerAction::OverrideBgChangeMtrl(mtrl)) => Some(mtrl.as_str()),
            Some(InteriorLayerAction::None | InteriorLayerAction::ReplaceChandelierSgb(_)) => None,
            None => input.layer_bg_change_mtrl,
        };
        if let Some(mtrl) = eff_mtrl {
            let slot = input.meta.bg_change_material_index as usize;
            if slot < input.meta.material_count {
                overrides.insert(slot, mtrl.to_owned());
            }
        }
        let owner = if input.depth == 0 {
            classify_interior_bgpart_slot(input.mdl_path).map_or(input.inherited_owner, |slot| {
                SceneOwner::Fixture(slot).to_owner_tag()
            })
        } else {
            input.inherited_owner
        };
        (owner, overrides)
    }

    fn resolve_shared_group(
        &mut self,
        assets: &GameAssets,
        input: SharedGroupHookInput<'_>,
    ) -> Option<SharedGroupDecision> {
        let mut owner = input.inherited_owner;
        let mut default_stain_id = input.inherited_default_stain_id;
        if input.depth != 0 {
            return Some(SharedGroupDecision {
                target_sgb: input.initial_sgb,
                stain_id: input.inherited_stain_id,
                default_stain_id,
                owner,
                local_offset: None,
                record_mount: None,
            });
        }

        let (target_sgb, sg_stain_id, fixture_kind) = self.resolve_interior_fixture_sgb(
            assets,
            input.raw_sgb,
            input.initial_sgb,
            input.inherited_stain_id,
        );
        let mount_info = if let Some((slot, is_door_back)) = fixture_kind {
            Some((slot, false, is_door_back))
        } else if input.is_chandelier
            && let Some(SceneOwner::Fixture(slot)) = SceneOwner::from_owner_tag(owner)
        {
            Some((slot, true, false))
        } else {
            None
        };

        let mut record_mount = None;
        if let Some((slot, is_chandelier, is_door_back)) = mount_info {
            owner = SceneOwner::Fixture(slot).to_owner_tag();
            default_stain_id = 0;
            if !input.raw_sgb.is_empty() {
                record_mount = Some(
                    FixtureMount {
                        slot,
                        world: input.world,
                        default_sgb: input.raw_sgb.to_owned(),
                        is_chandelier,
                        is_door_back,
                        layer_name: input.tag_prefix.to_owned(),
                        layout_instance_id: Some(input.obj.instance_id),
                        member_overrides: input
                            .child_sg_overrides
                            .get(&input.obj.instance_id)
                            .cloned(),
                    }
                    .to_scene_mount(),
                );
            }
        }
        Some(SharedGroupDecision {
            target_sgb,
            stain_id: sg_stain_id,
            default_stain_id,
            owner,
            local_offset: None,
            record_mount,
        })
    }
}

#[derive(Clone, Debug, Default)]
struct AquariumResolved {
    trim_id: u8,
    water_id: u8,
    fish_ids: Vec<u32>,
    fish_cursor: usize,
    fish_markers: Vec<Vec3>,
}

/// `SgbBuildHook` for placed housing furniture/yard items (aquarium trim/water/fish & vase/painting
/// material/SGB overrides).
pub struct HousingItemHook<'a> {
    housing: &'a HousingAssetTables,
    material_item_key: u16,
    aquarium: Option<AquariumResolved>,
    sgb_state: u8,
}

impl<'a> HousingItemHook<'a> {
    pub fn from_table_options(
        housing: &'a HousingAssetTables,
        custom: &TableCustomOptions,
    ) -> Self {
        let has_aquarium = custom.aquarium_trim > 0
            || custom.aquarium_water > 0
            || !custom.aquarium_fish.is_empty();
        let aquarium = if has_aquarium {
            let water_id = if custom.aquarium_water > 0 {
                custom.aquarium_water
            } else {
                default_water_for_fish(housing, &custom.aquarium_fish)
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
            housing,
            material_item_key: custom.material_key,
            aquarium,
            sgb_state: custom.sgb_state,
        }
    }

    pub fn from_object_data(
        housing: &'a HousingAssetTables,
        material_item_key: u16,
        object_data: &FurnitureObjectData,
        sgb_state: u8,
    ) -> Self {
        let aquarium = object_data.aquarium.as_ref().map(|aq| {
            let trim_id = resolve_aquarium_trim_id(aq.trim_item_id);
            let fish_ids: Vec<u32> = aq.fish_item_ids.to_vec();
            let water_id = if aq.water_param > 0 {
                aq.water_param as u8
            } else {
                default_water_for_fish(housing, &fish_ids)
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
            housing,
            material_item_key,
            aquarium,
            sgb_state,
        }
    }

    pub fn from_furniture_row(
        housing: &'a HousingAssetTables,
        row: &FurnitureRow,
        sgb_state: u8,
    ) -> Self {
        Self::from_object_data(housing, row.material_item_key, &row.object_data, sgb_state)
    }
}

impl SgbBuildHook for HousingItemHook<'_> {
    fn root_sgb_state(&self) -> u8 {
        self.sgb_state
    }

    fn on_root_sgb_loaded(&mut self, sgb: &Sgb) {
        if let Some(aq) = &mut self.aquarium
            && aq.fish_markers.is_empty()
        {
            for section in &sgb.sections {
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
    }

    fn fallback_move_path_index(&self, depth: usize, raw_sgb: &str) -> Option<usize> {
        if depth == 0
            && raw_sgb.contains("/gyo/")
            && let Some(aq) = self.aquarium.as_ref()
        {
            Some(aq.fish_cursor)
        } else {
            None
        }
    }

    fn should_skip_bg_part(&self, mdl_path: &str) -> bool {
        self.aquarium
            .as_ref()
            .is_some_and(|aq| aq.trim_id > 0 && mdl_path.contains("_bas00.mdl"))
    }

    fn resolve_bg_part_override(
        &self,
        assets: &GameAssets,
        input: &BgPartHookInput<'_>,
    ) -> (OwnerTag, HashMap<usize, String>) {
        let mut overrides = HashMap::new();
        if self.material_item_key != 0 {
            let slot = input.meta.bg_change_material_index as usize;
            if let Some(default_mtrl) = input.meta.material_paths.get(slot)
                && let Some(resolved) = self.housing.resolve_custom_material(
                    assets,
                    default_mtrl,
                    self.material_item_key,
                )
            {
                overrides.insert(slot, resolved);
            } else {
                for (idx, default_mtrl) in input.meta.material_paths.iter().enumerate() {
                    if let Some(resolved) = self.housing.resolve_custom_material(
                        assets,
                        default_mtrl,
                        self.material_item_key,
                    ) {
                        overrides.insert(idx, resolved);
                        break;
                    }
                }
            }
        }
        (input.inherited_owner, overrides)
    }

    fn resolve_shared_group(
        &mut self,
        assets: &GameAssets,
        input: SharedGroupHookInput<'_>,
    ) -> Option<SharedGroupDecision> {
        let mut target_sgb = input.initial_sgb;
        let mut local_offset = None;

        if input.depth == 0
            && let Some(aq) = &mut self.aquarium
        {
            if target_sgb.contains("/aqa/") && aq.trim_id > 0 {
                if let Some(rep) =
                    self.housing
                        .resolve_aquarium_trim_sgb(assets, &target_sgb, aq.trim_id)
                {
                    target_sgb = rep;
                }
            } else if target_sgb.contains("/wat/") && aq.water_id > 0 {
                if let Some(rep) =
                    self.housing
                        .resolve_aquarium_water_sgb(assets, &target_sgb, aq.water_id)
                {
                    target_sgb = rep;
                }
            } else if target_sgb.contains("/gyo/") && !aq.fish_ids.is_empty() {
                let slot_idx = aq.fish_cursor;
                aq.fish_cursor += 1;
                let fish_id = aq.fish_ids.get(slot_idx).copied().unwrap_or(0);
                if fish_id == 0 {
                    return None;
                }
                let rep = self.housing.resolve_aquarium_fish_sgb(assets, fish_id)?;
                let local_pos = Vec3::from(input.obj.transform.translation);
                if !input.has_move_path && local_pos.length_squared() < 1e-6 {
                    let marker_offset = aq
                        .fish_markers
                        .get(slot_idx)
                        .copied()
                        .unwrap_or_else(|| fallback_fish_offset(&target_sgb, slot_idx));
                    if marker_offset.length_squared() > 1e-6 {
                        local_offset = Some(marker_offset);
                    }
                }
                target_sgb = rep;
            }
        } else if self.material_item_key != 0
            && target_sgb.contains("0000")
            && let Some(rep) =
                self.housing
                    .resolve_custom_sgb(assets, &target_sgb, self.material_item_key)
        {
            target_sgb = rep;
        }

        Some(SharedGroupDecision {
            target_sgb,
            stain_id: input.inherited_stain_id,
            default_stain_id: input.inherited_default_stain_id,
            owner: input.inherited_owner,
            local_offset,
            record_mount: None,
        })
    }
}

/// Maps FFXIV 7.58 aquarium trim item IDs (`Item.FilterGroup == 33`) to SGB trim variant IDs `1..=6`.
fn resolve_aquarium_trim_id(raw: u32) -> u8 {
    match raw {
        0 => 0,
        16_065 => 1,
        16_066 => 2,
        17_047 => 3,
        17_995 => 4,
        20_774 => 5,
        24_540 => 6,
        1..=6 => raw as u8,
        _ => 1,
    }
}

fn default_water_for_fish(housing: &HousingAssetTables, fish_ids: &[u32]) -> u8 {
    for &fid in fish_ids {
        if fid == 0 {
            continue;
        }
        if let Some(entry) = housing
            .aquarium_fish
            .get(&fid)
            .or_else(|| housing.aquarium_fish.values().find(|e| e.item_id == fid))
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
