use std::collections::HashMap;

use glam::{Affine3A, Mat4, Vec3};
use physis::layer::{Layer, LayerEntryData};

use super::hook::LayerPolicy;
use crate::scene::sgb::SgbTimelineData;
use crate::scene::{AnimChainStep, OwnerTag};

pub type MemberOverrideMap = HashMap<u32, bool>;

#[derive(Clone, Copy, Debug)]
pub struct ChildControllerMask {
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
pub struct InheritanceContext<'a> {
    pub effect_layout: crate::scene::capture_room::EffectLayout,
    pub parent_world: Mat4,
    pub stain_id: u8,
    pub default_stain_id: u8,
    pub depth: usize,
    pub parent_root_world: Option<Mat4>,
    pub parent_anim_chain: &'a [AnimChainStep],
    pub ctrl_mask: ChildControllerMask,
    pub forced_sub_id: Option<u32>,
    pub is_furniture: bool,
    pub collect_collision: bool,
    pub receives_room_brightness: bool,
    pub owner: OwnerTag,
    pub owner_furniture_id: Option<u32>,
    pub layout_key: Option<crate::assets::light_clip::LayoutLightKey>,
    pub is_chandelier: bool,
    pub editor_hidden: bool,
    pub vfx_disabled: bool,
    pub tag_prefix: &'a str,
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

    pub fn root(
        parent_world: Mat4,
        stain_id: u8,
        owner_furniture_id: Option<u32>,
        tag_prefix: &'a str,
    ) -> Self {
        Self {
            parent_world,
            effect_layout: crate::scene::capture_room::EffectLayout::Ordinary,
            stain_id,
            default_stain_id: 0,
            depth: 0,
            layout_key: None,
            parent_root_world: None,
            parent_anim_chain: &[],
            ctrl_mask: ChildControllerMask::default(),
            forced_sub_id: None,
            is_furniture: owner_furniture_id.is_some(),
            collect_collision: owner_furniture_id.is_none(),
            receives_room_brightness: true,
            owner: OwnerTag::WORLD,
            owner_furniture_id,
            is_chandelier: false,
            editor_hidden: false,
            vfx_disabled: false,
            tag_prefix,
        }
    }

    pub fn mounted_child(
        parent_world: Mat4,
        stain_id: u8,
        owner: OwnerTag,
        receives_room_brightness: bool,
        tag_prefix: &'a str,
    ) -> Self {
        Self {
            parent_world,
            effect_layout: crate::scene::capture_room::EffectLayout::Ordinary,
            stain_id,
            default_stain_id: 0,
            depth: 1,
            layout_key: None,
            parent_root_world: None,
            parent_anim_chain: &[],
            ctrl_mask: ChildControllerMask::default(),
            forced_sub_id: None,
            is_furniture: false,
            collect_collision: true,
            receives_room_brightness,
            owner,
            owner_furniture_id: None,
            is_chandelier: false,
            editor_hidden: false,
            vfx_disabled: false,
            tag_prefix,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct LayerContext<'a> {
    pub(super) inherited: InheritanceContext<'a>,
    pub(super) stain_linear: [f32; 3],
    pub(super) default_stain_linear: [f32; 3],
    pub(super) layer_policy: &'a LayerPolicy,
    pub(super) common_behavior: Option<&'a str>,
    pub(super) post_color_flags: &'a HashMap<u32, [u8; 4]>,
    pub(super) timelines: Option<&'a SgbTimelineData>,
    pub(super) child_sg_overrides: &'a HashMap<u32, MemberOverrideMap>,
    pub(super) member_overrides: Option<&'a MemberOverrideMap>,
    pub(super) client_paths: &'a ClientPathCollection,
}
