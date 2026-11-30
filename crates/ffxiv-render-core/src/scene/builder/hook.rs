use std::collections::HashMap;

use glam::{Mat4, Vec3};
use physis::layer::InstanceObject;
use physis::sgb::Sgb;

use crate::assets::GameAssets;
use crate::scene::{MdlQuickMeta, OwnerTag, SceneMount};

/// Layer-level ownership and override policy supplied by a host `SgbBuildHook` when traversing a
/// territory LGB.
#[derive(Clone, Debug, Default)]
pub struct LayerPolicy {
    pub owner: OwnerTag,
    pub is_chandelier: bool,
    pub bg_change_mtrl_override: Option<String>,
    pub shared_group_override: Option<String>,
}

/// Context passed into `SgbBuildHook::resolve_bg_part_override` for each `BgPart` instance.
pub struct BgPartHookInput<'a> {
    pub mdl_path: &'a str,
    pub meta: &'a MdlQuickMeta,
    pub depth: usize,
    pub inherited_owner: OwnerTag,
    pub layer_bg_change_mtrl: Option<&'a str>,
}

/// Context passed into `SgbBuildHook::resolve_shared_group` for each child `SharedGroup` instance.
pub struct SharedGroupHookInput<'a> {
    pub raw_sgb: &'a str,
    pub initial_sgb: String,
    pub depth: usize,
    pub inherited_owner: OwnerTag,
    pub inherited_stain_id: u8,
    pub inherited_default_stain_id: u8,
    pub is_chandelier: bool,
    pub has_move_path: bool,
    pub obj: &'a InstanceObject,
    pub world: Mat4,
    pub tag_prefix: &'a str,
    pub child_sg_overrides: &'a HashMap<u32, HashMap<u32, bool>>,
}

/// Resolution result returned by `SgbBuildHook::resolve_shared_group`.
pub struct SharedGroupDecision {
    pub target_sgb: String,
    pub stain_id: u8,
    pub default_stain_id: u8,
    pub owner: OwnerTag,
    pub local_offset: Option<Vec3>,
    pub record_mount: Option<SceneMount>,
}

/// Extension point allowing host applications (such as housing fixture/furniture builders) to
/// customize LGB/SGB expansion without coupling core `SceneBuilder` to domain types.
pub trait SgbBuildHook {
    /// Root SGB timeline state index applied when `depth == 0`.
    fn root_sgb_state(&self) -> u8 {
        0
    }

    /// Called once when a root (`depth == 0`) SGB finishes loading before its layers are traversed.
    fn on_root_sgb_loaded(&mut self, _sgb: &Sgb) {}

    /// Classifies a top-level territory LGB layer.
    fn classify_territory_layer(&self, _layer_name: &str) -> LayerPolicy {
        LayerPolicy::default()
    }

    /// Optional fallback multi-point `ClientPath` index when a `SharedGroup`'s bound path is empty.
    fn fallback_move_path_index(&self, _depth: usize, _raw_sgb: &str) -> Option<usize> {
        None
    }

    /// Returns `true` to suppress a `BgPart` before loading its MDL metadata.
    fn should_skip_bg_part(&self, _mdl_path: &str) -> bool {
        false
    }

    /// Resolves owner tag and per-slot material overrides for a `BgPart`.
    fn resolve_bg_part_override(
        &self,
        _assets: &GameAssets,
        input: &BgPartHookInput<'_>,
    ) -> (OwnerTag, HashMap<usize, String>) {
        let mut overrides = HashMap::new();
        if let Some(mtrl) = input.layer_bg_change_mtrl {
            let slot = input.meta.bg_change_material_index as usize;
            if slot < input.meta.material_count {
                overrides.insert(slot, mtrl.to_owned());
            }
        }
        (input.inherited_owner, overrides)
    }

    /// Resolves target SGB path, stain, owner, optional local offset, and optional mount record for
    /// a `SharedGroup` instance. Return `None` to skip instantiating this shared group.
    fn resolve_shared_group(
        &mut self,
        _assets: &GameAssets,
        input: SharedGroupHookInput<'_>,
    ) -> Option<SharedGroupDecision> {
        Some(SharedGroupDecision {
            target_sgb: input.initial_sgb,
            stain_id: input.inherited_stain_id,
            default_stain_id: input.inherited_default_stain_id,
            owner: input.inherited_owner,
            local_offset: None,
            record_mount: None,
        })
    }
}

/// Zero-override `SgbBuildHook` for generic FFXIV territory and standalone SGB builds.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopBuildHook {
    pub sgb_state: u8,
}

impl SgbBuildHook for NoopBuildHook {
    fn root_sgb_state(&self) -> u8 {
        self.sgb_state
    }
}
