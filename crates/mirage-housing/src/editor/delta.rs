use glam::Mat4;

use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{AtmosphereSettings, PlacedObject, Transform3D};
use crate::housing_scene::ids::{ExteriorFixtureKind, FixtureSlot, ObjectId, ZoneScope};

/// Full build specification for a single placed item spliced in or out of `SceneGpuData`.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectBuildSpec {
    pub id: ObjectId,
    pub scope: ZoneScope,
    pub catalog_id: u16,
    pub world: Mat4,
    pub stain: u8,
    pub material_item_key: u16,
    pub object_data: FurnitureObjectData,
    pub sgb_state: u8,
    pub hidden: bool,
    pub vfx_disabled: bool,
}

impl ObjectBuildSpec {
    pub fn from_placed(scope: ZoneScope, obj: &PlacedObject) -> Self {
        Self {
            id: obj.id,
            scope,
            catalog_id: obj.catalog_id,
            world: obj.transform.to_mat4(),
            stain: obj.stain,
            material_item_key: obj.material_item_key,
            object_data: obj.object_data.clone(),
            sgb_state: obj.sgb_state,
            hidden: obj.hidden,
            vfx_disabled: obj.vfx_disabled,
        }
    }
}

/// Summary of changed interior architectural slots for targeted Tier 2/3 fixture updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InteriorFixtureDiff {
    pub changed_stains: Vec<(FixtureSlot, u8)>,
    pub changed_styles: Vec<(FixtureSlot, u32, u8)>,
    pub requires_shell_rebuild: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellRebuildReason {
    RenovationChanged,
    ExteriorFixturesChanged,
    HouseSizeChanged,
    DistrictChanged,
    ActiveScopeChanged,
    EntranceChanged,
    SurroundingsChanged,
    DocumentLoaded,
}

/// Three-tier incremental scene mutation contract emitted by `src/editor` and consumed by
/// `src/renderer/live_edit` in M2+.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneDelta {
    // Tier 1 (<1 ms, zero reload)
    BeginDrag {
        scope: ZoneScope,
        ids: Vec<ObjectId>,
    },
    EndDrag {
        scope: ZoneScope,
        ids: Vec<ObjectId>,
    },
    SetTransform {
        scope: ZoneScope,
        id: ObjectId,
        transform: Transform3D,
        teleport: bool,
    },
    SetHidden {
        scope: ZoneScope,
        id: ObjectId,
        hidden: bool,
    },
    SetVfxDisabled {
        scope: ZoneScope,
        id: ObjectId,
        vfx_disabled: bool,
    },
    SetStain {
        scope: ZoneScope,
        id: ObjectId,
        stain: u8,
    },
    SetFixtureStain {
        slot: FixtureSlot,
        stain: u8,
    },
    UpdateAtmosphere(AtmosphereSettings),

    // Tier 2 (scoped single-object build/splice)
    AddObject(Box<ObjectBuildSpec>),
    RemoveObject {
        scope: ZoneScope,
        id: ObjectId,
    },
    ReplaceObject(Box<ObjectBuildSpec>),

    // Tier 3 (architectural fixtures & shell)
    SetFixtureStyle {
        slot: FixtureSlot,
        fixture_id: u32,
        stain: u8,
    },
    RebuildShell {
        reason: ShellRebuildReason,
    },
}

pub fn diff_interior_fixtures(
    old: &StoredHouseInterior,
    new: &StoredHouseInterior,
) -> InteriorFixtureDiff {
    let mut diff = InteriorFixtureDiff {
        requires_shell_rebuild: old.renovation_row_id != new.renovation_row_id,
        ..Default::default()
    };
    if old.window_style != new.window_style {
        diff.changed_styles.push((
            FixtureSlot::InteriorWindow,
            u32::from(new.window_style),
            new.window_stain,
        ));
    } else if old.window_stain != new.window_stain {
        diff.changed_stains
            .push((FixtureSlot::InteriorWindow, new.window_stain));
    }

    if old.door_style != new.door_style {
        diff.changed_styles.push((
            FixtureSlot::InteriorDoor,
            u32::from(new.door_style),
            new.door_stain,
        ));
    } else if old.door_stain != new.door_stain {
        diff.changed_stains
            .push((FixtureSlot::InteriorDoor, new.door_stain));
    }

    let slots = [
        (FixtureSlot::GroundWalls, old.ground_walls, new.ground_walls),
        (FixtureSlot::GroundFloor, old.ground_floor, new.ground_floor),
        (
            FixtureSlot::GroundChandelier,
            old.ground_chandelier,
            new.ground_chandelier,
        ),
        (FixtureSlot::TopWalls, old.top_walls, new.top_walls),
        (FixtureSlot::TopFloor, old.top_floor, new.top_floor),
        (
            FixtureSlot::TopChandelier,
            old.top_chandelier,
            new.top_chandelier,
        ),
        (FixtureSlot::CellarWalls, old.cellar_walls, new.cellar_walls),
        (FixtureSlot::CellarFloor, old.cellar_floor, new.cellar_floor),
        (
            FixtureSlot::CellarChandelier,
            old.cellar_chandelier,
            new.cellar_chandelier,
        ),
        (
            FixtureSlot::GrandChandelier,
            old.grand_chandelier,
            new.grand_chandelier,
        ),
    ];
    for (slot, a, b) in slots {
        if a != b {
            diff.changed_styles.push((slot, b, 0));
        }
    }
    diff
}

pub fn diff_exterior_fixtures(
    old: &StoredHouseExterior,
    new: &StoredHouseExterior,
) -> InteriorFixtureDiff {
    let mut diff = InteriorFixtureDiff::default();
    for kind in ExteriorFixtureKind::ALL {
        let slot = FixtureSlot::Exterior(kind);
        let old_id = old.part_id(kind);
        let new_id = new.part_id(kind);
        let old_stain = old.part_stain(kind);
        let new_stain = new.part_stain(kind);
        if old_id != new_id {
            diff.changed_styles.push((slot, new_id, new_stain));
        } else if old_stain != new_stain {
            diff.changed_stains.push((slot, new_stain));
        }
    }
    diff
}
