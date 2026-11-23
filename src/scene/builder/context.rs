use crate::assets::GameAssets;
use crate::db::{FurnitureRow, StoredHouseInterior};
use crate::scene::lighting::InteriorOverrides;
use crate::scene::sgb::SgbTimelineData;
use crate::scene::{AnimChainStep, TableCustomOptions};
use glam::{Affine3A, Mat4, Vec3};
use physis::layer::{Layer, LayerEntryData};
use std::collections::HashMap;

pub(in crate::scene) enum LayerAction {
    None,
    OverrideBgChangeMtrl(String),
    ReplaceChandelierSgb(String),
}

impl InteriorOverrides {
    pub(crate) fn apply_to(&self, interior: &mut StoredHouseInterior, is_apartment: bool) {
        if is_apartment {
            // Foundation sends these four fields cleared on the apartment interior packet.
            interior.window_style = 0;
            interior.door_style = 0;
            interior.window_stain = 0;
            interior.door_stain = 0;
        }
        interior.window_style = self.window_style.unwrap_or(interior.window_style);
        interior.door_style = self.door_style.unwrap_or(interior.door_style);
        if let Some(stain) = self.window_stain.filter(|id| *id != u8::MAX) {
            interior.window_stain = stain;
        }
        if let Some(stain) = self.door_stain.filter(|id| *id != u8::MAX) {
            interior.door_stain = stain;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::scene) struct AquariumResolved {
    pub trim_id: u8,
    pub water_id: u8,
    pub fish_ids: Vec<u32>,
    pub fish_cursor: usize,
    pub fish_markers: Vec<Vec3>,
}

#[derive(Clone, Debug, Default)]
pub(in crate::scene) struct ItemCustomContext {
    pub material_item_key: u16,
    pub aquarium: Option<AquariumResolved>,
    pub sgb_state: u8,
}

impl ItemCustomContext {
    pub(in crate::scene) fn from_table_options(
        assets: &GameAssets,
        custom: &TableCustomOptions,
    ) -> Self {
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

    pub(in crate::scene) fn from_furniture_row(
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

pub(super) type MemberOverrideMap = HashMap<u32, bool>;

#[derive(Clone, Copy, Debug)]
pub(in crate::scene) struct ChildControllerMask {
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
pub(super) struct ClientPathCollection {
    pub(super) by_id: HashMap<u32, Vec<Vec3>>,
    pub(super) multi_point: Vec<Vec<Vec3>>,
}

pub(super) fn path_total_len(pts: &[Vec3]) -> f32 {
    if pts.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for w in pts.windows(2) {
        sum += w[0].distance(w[1]);
    }
    sum
}

pub(super) fn collect_client_paths_from_layer(layer: &Layer, out: &mut ClientPathCollection) {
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

#[derive(Clone, Copy)]
pub(in crate::scene) struct InheritanceContext<'a> {
    pub(super) parent_world: Mat4,
    pub(super) stain_id: u8,
    pub(super) depth: usize,
    pub(super) parent_root_world: Option<Mat4>,
    pub(super) parent_anim_chain: &'a [AnimChainStep],
    pub(super) ctrl_mask: ChildControllerMask,
    pub(super) is_furniture: bool,
    pub(super) receives_room_brightness: bool,
    pub(super) owner_furniture_id: Option<u32>,
    pub(super) layout_key: Option<crate::assets::light_clip::LayoutLightKey>,
    pub(super) is_chandelier: bool,
    pub(super) tag_prefix: &'a str,
}
impl<'a> InheritanceContext<'a> {
    pub(super) fn layout_key_for(
        &self,
        id: u32,
    ) -> Option<crate::assets::light_clip::LayoutLightKey> {
        if self.is_furniture {
            None
        } else if self.depth == 0 {
            Some(crate::assets::light_clip::LayoutLightKey::root(id))
        } else {
            self.layout_key?.child(id, self.depth)
        }
    }

    pub(in crate::scene) fn root(
        parent_world: Mat4,
        stain_id: u8,
        owner_furniture_id: Option<u32>,
        tag_prefix: &'a str,
    ) -> Self {
        Self {
            parent_world,
            stain_id,
            depth: 0,
            layout_key: None,
            parent_root_world: None,
            parent_anim_chain: &[],
            ctrl_mask: ChildControllerMask::default(),
            is_furniture: owner_furniture_id.is_some(),
            receives_room_brightness: true,
            owner_furniture_id,
            is_chandelier: false,
            tag_prefix,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct LayerContext<'a> {
    pub(super) inherited: InheritanceContext<'a>,
    pub(super) stain_linear: [f32; 3],
    pub(super) action: &'a LayerAction,
    pub(super) fixtures: Option<&'a StoredHouseInterior>,
    pub(super) common_behavior: Option<&'a str>,
    pub(super) post_color_flags: &'a HashMap<u32, [u8; 4]>,
    pub(super) timelines: Option<&'a SgbTimelineData>,
    pub(super) child_sg_overrides: &'a HashMap<u32, MemberOverrideMap>,
    pub(super) member_overrides: Option<&'a MemberOverrideMap>,
    pub(super) client_paths: &'a ClientPathCollection,
}
