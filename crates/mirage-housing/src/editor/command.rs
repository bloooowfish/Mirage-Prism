use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};

use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::delta::{
    ObjectBuildSpec, SceneDelta, ShellRebuildReason, diff_exterior_fixtures, diff_interior_fixtures,
};
use crate::editor::document::{
    AtmosphereSettings, CameraBookmark, EstateShellConfig, ExteriorSection, InteriorSection,
    ObjectGroup, PlacedObject, PresetDocument, Transform3D,
};
use crate::editor::selection::SelectionSnapshot;
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, FixtureSlot, GroupId, HouseSize,
    HousingDistrict, ObjectId, ZoneScope,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectFlagsPatch {
    pub id: ObjectId,
    pub locked: Option<bool>,
    pub hidden: Option<bool>,
    pub vfx_disabled: Option<bool>,
    pub label: Option<String>,
    pub group_id: Option<Option<GroupId>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtmospherePatch {
    pub light_level: Option<u8>,
    pub eorzea_hour: Option<f32>,
    /// The outer option selects the field. The inner option selects explicit or zone weather.
    pub weather_id: Option<Option<u16>>,
    pub enable_ssao: Option<bool>,
}

impl AtmospherePatch {
    pub(super) fn between(before: AtmosphereSettings, after: AtmosphereSettings) -> Self {
        let light = after.light_level.min(5);
        Self {
            light_level: (before.light_level != light).then_some(light),
            eorzea_hour: (before.eorzea_hour != after.eorzea_hour).then_some(after.eorzea_hour),
            weather_id: (before.weather_id != after.weather_id).then_some(after.weather_id),
            enable_ssao: (before.enable_ssao != after.enable_ssao).then_some(after.enable_ssao),
        }
    }

    fn apply(self, target: &mut AtmosphereSettings) -> Self {
        Self {
            light_level: self
                .light_level
                .map(|value| std::mem::replace(&mut target.light_level, value.min(5))),
            eorzea_hour: self
                .eorzea_hour
                .map(|value| std::mem::replace(&mut target.eorzea_hour, value)),
            weather_id: self
                .weather_id
                .map(|value| std::mem::replace(&mut target.weather_id, value)),
            enable_ssao: self
                .enable_ssao
                .map(|value| std::mem::replace(&mut target.enable_ssao, value)),
        }
    }

    pub(super) fn merge_key(self) -> MergeKey {
        MergeKey::Atmosphere {
            light_level: self.light_level.is_some(),
            eorzea_hour: self.eorzea_hour.is_some(),
            weather_id: self.weather_id.is_some(),
            enable_ssao: self.enable_ssao.is_some(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MergeKey {
    Nudge(Vec<ObjectId>),
    Atmosphere {
        light_level: bool,
        eorzea_hour: bool,
        weather_id: bool,
        enable_ssao: bool,
    },
    Label(ObjectId),
    FixtureStain,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditOp {
    SpawnObjects {
        scope: ZoneScope,
        objects: Vec<PlacedObject>,
    },
    RemoveObjects {
        scope: ZoneScope,
        ids: Vec<ObjectId>,
    },
    SetTransforms {
        scope: ZoneScope,
        entries: Vec<(ObjectId, Transform3D)>,
        teleport: bool,
    },
    SetStains {
        scope: ZoneScope,
        entries: Vec<(ObjectId, u8)>,
    },
    SetCustomData {
        scope: ZoneScope,
        id: ObjectId,
        material_item_key: u16,
        sgb_state: u8,
        object_data: FurnitureObjectData,
    },
    SetEditorFlags {
        scope: ZoneScope,
        entries: Vec<ObjectFlagsPatch>,
    },
    UpsertGroup {
        scope: ZoneScope,
        group: ObjectGroup,
    },
    RemoveGroup {
        scope: ZoneScope,
        id: GroupId,
    },
    SetInteriorFixtures {
        fixtures: Box<StoredHouseInterior>,
    },
    SetExteriorFixtures {
        fixtures: Box<StoredHouseExterior>,
    },
    SetExteriorEntrance {
        entrance: ExteriorEntrance,
    },
    SetExteriorSurroundings {
        surroundings: ExteriorSurroundings,
    },
    SetShellConfig {
        shell: EstateShellConfig,
        adjusted_fixtures: Option<Box<StoredHouseInterior>>,
    },
    ResetForHouseSize {
        size: HouseSize,
        district: HousingDistrict,
    },
    RestoreFullLayout {
        reason: ShellRebuildReason,
        shell: Box<EstateShellConfig>,
        interior: Box<InteriorSection>,
        exterior: Box<Option<ExteriorSection>>,
    },
    SetAtmosphere {
        changes: AtmospherePatch,
    },
    UpsertCameraBookmark {
        bookmark: CameraBookmark,
    },
    RemoveCameraBookmark {
        id: u64,
    },
    SetMetadata {
        name: String,
        description: String,
        tags: Vec<String>,
    },
}

impl EditOp {
    /// An edit outside the active scope must be ordered against both histories.
    pub(super) fn is_local_to(&self, active: ZoneScope) -> bool {
        match self {
            Self::SpawnObjects { scope, .. }
            | Self::RemoveObjects { scope, .. }
            | Self::SetTransforms { scope, .. }
            | Self::SetStains { scope, .. }
            | Self::SetCustomData { scope, .. }
            | Self::SetEditorFlags { scope, .. }
            | Self::UpsertGroup { scope, .. }
            | Self::RemoveGroup { scope, .. } => *scope == active,
            Self::SetExteriorEntrance { .. }
            | Self::SetExteriorSurroundings { .. }
            | Self::SetExteriorFixtures { .. } => active == ZoneScope::Exterior,
            Self::SetInteriorFixtures { .. } => active == ZoneScope::Interior,
            Self::SetShellConfig { .. }
            | Self::ResetForHouseSize { .. }
            | Self::RestoreFullLayout { .. }
            | Self::SetAtmosphere { .. }
            | Self::UpsertCameraBookmark { .. }
            | Self::RemoveCameraBookmark { .. }
            | Self::SetMetadata { .. } => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EditTransaction {
    pub label: String,
    pub merge_key: Option<MergeKey>,
    pub timestamp_ms: u64,
    pub forward: Vec<EditOp>,
    pub inverse: Vec<EditOp>,
    pub selection_before: SelectionSnapshot,
    pub selection_after: SelectionSnapshot,
}

pub fn apply_op(doc: &mut PresetDocument, op: EditOp) -> Result<(EditOp, Vec<SceneDelta>)> {
    match op {
        EditOp::SpawnObjects { scope, objects } => apply_spawn(doc, scope, objects),
        EditOp::RemoveObjects { scope, ids } => apply_remove(doc, scope, ids),
        EditOp::SetTransforms {
            scope,
            entries,
            teleport,
        } => apply_transforms(doc, scope, entries, teleport),
        EditOp::SetStains { scope, entries } => apply_stains(doc, scope, entries),
        EditOp::SetCustomData {
            scope,
            id,
            material_item_key,
            sgb_state,
            object_data,
        } => apply_custom_data(doc, scope, id, material_item_key, sgb_state, object_data),
        EditOp::SetEditorFlags { scope, entries } => apply_flags(doc, scope, entries),
        EditOp::UpsertGroup { scope, group } => apply_upsert_group(doc, scope, group),
        EditOp::RemoveGroup { scope, id } => apply_remove_group(doc, scope, id),
        EditOp::SetInteriorFixtures { fixtures } => apply_interior_fixtures(doc, *fixtures),
        EditOp::SetExteriorFixtures { fixtures } => apply_exterior_fixtures(doc, *fixtures),
        EditOp::SetExteriorEntrance { entrance } => apply_exterior_entrance(doc, entrance),
        EditOp::SetExteriorSurroundings { surroundings } => {
            apply_exterior_surroundings(doc, surroundings)
        }
        EditOp::SetShellConfig {
            shell,
            adjusted_fixtures,
        } => apply_shell_config(doc, shell, adjusted_fixtures.map(|b| *b)),
        EditOp::ResetForHouseSize { size, district } => {
            apply_reset_for_house_size(doc, size, district)
        }
        EditOp::RestoreFullLayout {
            reason,
            shell,
            interior,
            exterior,
        } => apply_restore_full_layout(doc, reason, *shell, *interior, *exterior),
        EditOp::SetAtmosphere { changes } => {
            let inverse = changes.apply(&mut doc.atmosphere);
            Ok((
                EditOp::SetAtmosphere { changes: inverse },
                vec![SceneDelta::UpdateAtmosphere(doc.atmosphere)],
            ))
        }
        EditOp::UpsertCameraBookmark { bookmark } => apply_upsert_camera(doc, bookmark),
        EditOp::RemoveCameraBookmark { id } => apply_remove_camera(doc, id),
        EditOp::SetMetadata {
            name,
            description,
            tags,
        } => {
            let prev = EditOp::SetMetadata {
                name: doc.meta.name.clone(),
                description: doc.meta.description.clone(),
                tags: doc.meta.tags.clone(),
            };
            doc.meta.name = name;
            doc.meta.description = description;
            doc.meta.tags = tags;
            Ok((prev, Vec::new()))
        }
    }
}

fn apply_spawn(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    objects: Vec<PlacedObject>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let mut existing: HashSet<ObjectId> = doc.scope_objects(scope).iter().map(|o| o.id).collect();
    for obj in &objects {
        if !existing.insert(obj.id) {
            bail!("Cannot spawn duplicate ObjectId {}", obj.id.0);
        }
    }
    let mut ids = Vec::with_capacity(objects.len());
    let mut deltas = Vec::with_capacity(objects.len());
    let emit = doc.shell.active_scope == scope;
    let dst = doc.scope_objects_mut(scope);
    for mut obj in objects {
        obj.transform = obj.transform.sanitized();
        ids.push(obj.id);
        if emit {
            deltas.push(SceneDelta::AddObject(Box::new(
                ObjectBuildSpec::from_placed(scope, &obj),
            )));
        }
        dst.push(obj);
    }
    Ok((EditOp::RemoveObjects { scope, ids }, deltas))
}

fn apply_remove(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    ids: Vec<ObjectId>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let id_set: HashSet<ObjectId> = ids.iter().copied().collect();
    let mut missing = id_set.clone();
    for object in doc.scope_objects(scope) {
        missing.remove(&object.id);
    }
    if let Some(id) = missing.iter().next() {
        bail!("Missing ObjectId {}", id.0);
    }
    let emit = doc.shell.active_scope == scope;
    let list = doc.scope_objects_mut(scope);
    let mut removed = Vec::new();
    let mut deltas = Vec::new();
    list.retain(|obj| {
        if id_set.contains(&obj.id) {
            if emit {
                deltas.push(SceneDelta::RemoveObject { scope, id: obj.id });
            }
            removed.push(obj.clone());
            false
        } else {
            true
        }
    });
    Ok((
        EditOp::SpawnObjects {
            scope,
            objects: removed,
        },
        deltas,
    ))
}

fn build_index_map(objects: &[PlacedObject]) -> HashMap<ObjectId, usize> {
    objects
        .iter()
        .enumerate()
        .map(|(idx, o)| (o.id, idx))
        .collect()
}

fn checked_object_indices(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: impl Iterator<Item = ObjectId>,
) -> Result<Vec<usize>> {
    let map = build_index_map(doc.scope_objects(scope));
    ids.map(|id| {
        map.get(&id)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Missing ObjectId {}", id.0))
    })
    .collect()
}

fn apply_transforms(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    entries: Vec<(ObjectId, Transform3D)>,
    teleport: bool,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let emit = doc.shell.active_scope == scope;
    let indices = checked_object_indices(doc, scope, entries.iter().map(|(id, _)| *id))?;
    let list = doc.scope_objects_mut(scope);
    let mut prev = Vec::with_capacity(entries.len());
    let mut deltas = Vec::with_capacity(entries.len());
    for ((id, next_tf), idx) in entries.into_iter().zip(indices) {
        let sanitized = next_tf.sanitized();
        prev.push((id, list[idx].transform));
        list[idx].transform = sanitized;
        if emit {
            deltas.push(SceneDelta::SetTransform {
                scope,
                id,
                transform: sanitized,
                teleport,
            });
        }
    }
    prev.reverse();
    Ok((
        EditOp::SetTransforms {
            scope,
            entries: prev,
            teleport,
        },
        deltas,
    ))
}

fn apply_stains(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    entries: Vec<(ObjectId, u8)>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let emit = doc.shell.active_scope == scope;
    let indices = checked_object_indices(doc, scope, entries.iter().map(|(id, _)| *id))?;
    let list = doc.scope_objects_mut(scope);
    let mut prev = Vec::with_capacity(entries.len());
    let mut deltas = Vec::with_capacity(entries.len());
    for ((id, stain), idx) in entries.into_iter().zip(indices) {
        prev.push((id, list[idx].stain));
        list[idx].stain = stain;
        if emit {
            deltas.push(SceneDelta::SetStain { scope, id, stain });
        }
    }
    prev.reverse();
    Ok((
        EditOp::SetStains {
            scope,
            entries: prev,
        },
        deltas,
    ))
}

fn apply_custom_data(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    id: ObjectId,
    material_item_key: u16,
    sgb_state: u8,
    object_data: FurnitureObjectData,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let emit = doc.shell.active_scope == scope;
    let Some(index) = doc.scope_objects(scope).iter().position(|o| o.id == id) else {
        bail!("Missing ObjectId {} for custom data", id.0);
    };
    let obj = &mut doc.scope_objects_mut(scope)[index];
    let prev = EditOp::SetCustomData {
        scope,
        id,
        material_item_key: obj.material_item_key,
        sgb_state: obj.sgb_state,
        object_data: obj.object_data.clone(),
    };
    obj.material_item_key = material_item_key;
    obj.sgb_state = sgb_state;
    obj.object_data = object_data;
    let deltas = if emit {
        vec![SceneDelta::ReplaceObject(Box::new(
            ObjectBuildSpec::from_placed(scope, obj),
        ))]
    } else {
        Vec::new()
    };
    Ok((prev, deltas))
}

fn apply_flags(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    entries: Vec<ObjectFlagsPatch>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let emit = doc.shell.active_scope == scope;
    let indices = checked_object_indices(doc, scope, entries.iter().map(|patch| patch.id))?;
    let list = doc.scope_objects_mut(scope);
    let mut prev = Vec::with_capacity(entries.len());
    let mut deltas = Vec::new();
    for (patch, idx) in entries.into_iter().zip(indices) {
        let obj = &mut list[idx];
        prev.push(ObjectFlagsPatch {
            id: obj.id,
            locked: patch.locked.map(|_| obj.locked),
            hidden: patch.hidden.map(|_| obj.hidden),
            vfx_disabled: patch.vfx_disabled.map(|_| obj.vfx_disabled),
            label: patch.label.as_ref().map(|_| obj.label.clone()),
            group_id: patch.group_id.map(|_| obj.group_id),
        });
        if let Some(locked) = patch.locked {
            obj.locked = locked;
        }
        if let Some(hidden) = patch.hidden
            && obj.hidden != hidden
        {
            obj.hidden = hidden;
            if emit {
                deltas.push(SceneDelta::SetHidden {
                    scope,
                    id: obj.id,
                    hidden,
                });
            }
        }
        if let Some(vfx_disabled) = patch.vfx_disabled
            && obj.vfx_disabled != vfx_disabled
        {
            obj.vfx_disabled = vfx_disabled;
            if emit {
                deltas.push(SceneDelta::SetVfxDisabled {
                    scope,
                    id: obj.id,
                    vfx_disabled,
                });
            }
        }
        if let Some(label) = patch.label {
            obj.label = label;
        }
        if let Some(gid) = patch.group_id {
            obj.group_id = gid;
        }
    }
    prev.reverse();
    Ok((
        EditOp::SetEditorFlags {
            scope,
            entries: prev,
        },
        deltas,
    ))
}

fn apply_upsert_group(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    group: ObjectGroup,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let groups = doc.scope_groups_mut(scope);
    if let Some(existing) = groups.iter_mut().find(|g| g.id == group.id) {
        let prev = existing.clone();
        *existing = group;
        return Ok((EditOp::UpsertGroup { scope, group: prev }, Vec::new()));
    }
    let id = group.id;
    groups.push(group);
    Ok((EditOp::RemoveGroup { scope, id }, Vec::new()))
}

fn apply_remove_group(
    doc: &mut PresetDocument,
    scope: ZoneScope,
    id: GroupId,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let Some(pos) = doc.scope_groups(scope).iter().position(|g| g.id == id) else {
        bail!("Missing GroupId {}", id.0);
    };
    let removed = doc.scope_groups_mut(scope).remove(pos);
    Ok((
        EditOp::UpsertGroup {
            scope,
            group: removed,
        },
        Vec::new(),
    ))
}

fn apply_interior_fixtures(
    doc: &mut PresetDocument,
    fixtures: StoredHouseInterior,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let prev = doc.interior.fixtures.clone();
    let diff = diff_interior_fixtures(&prev, &fixtures);
    doc.interior.fixtures = fixtures;
    let mut deltas = Vec::new();
    if doc.shell.active_scope == ZoneScope::Interior {
        if diff.requires_shell_rebuild {
            deltas.push(SceneDelta::RebuildShell {
                reason: ShellRebuildReason::RenovationChanged,
            });
        } else {
            for (slot, stain) in diff.changed_stains {
                deltas.push(SceneDelta::SetFixtureStain { slot, stain });
            }
            for (slot, fixture_id, stain) in diff.changed_styles {
                deltas.push(SceneDelta::SetFixtureStyle {
                    slot,
                    fixture_id,
                    stain,
                });
            }
        }
    }
    Ok((
        EditOp::SetInteriorFixtures {
            fixtures: Box::new(prev),
        },
        deltas,
    ))
}

fn apply_exterior_fixtures(
    doc: &mut PresetDocument,
    fixtures: StoredHouseExterior,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let ext = doc.exterior.get_or_insert_with(Default::default);
    let prev = ext.fixtures.clone();
    let diff = diff_exterior_fixtures(&prev, &fixtures);
    ext.fixtures = fixtures;
    let mut deltas = Vec::new();
    if doc.shell.active_scope == ZoneScope::Exterior {
        let needs_rebuild = diff.changed_styles.iter().any(|(slot, _, _)| {
            matches!(
                slot,
                FixtureSlot::Exterior(ExteriorFixtureKind::Wall | ExteriorFixtureKind::Roof)
            )
        });
        if needs_rebuild {
            deltas.push(SceneDelta::RebuildShell {
                reason: ShellRebuildReason::ExteriorFixturesChanged,
            });
        } else {
            for (slot, stain) in diff.changed_stains {
                deltas.push(SceneDelta::SetFixtureStain { slot, stain });
            }
            for (slot, fixture_id, stain) in diff.changed_styles {
                deltas.push(SceneDelta::SetFixtureStyle {
                    slot,
                    fixture_id,
                    stain,
                });
            }
        }
    }
    Ok((
        EditOp::SetExteriorFixtures {
            fixtures: Box::new(prev),
        },
        deltas,
    ))
}

fn apply_exterior_entrance(
    doc: &mut PresetDocument,
    entrance: ExteriorEntrance,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let clamped = entrance.clamp_for_size(doc.shell.size);
    let ext = doc.exterior.get_or_insert_with(Default::default);
    let prev = ext.entrance;
    ext.entrance = clamped;
    let deltas = if doc.shell.active_scope == ZoneScope::Exterior && prev != clamped {
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::EntranceChanged,
        }]
    } else {
        Vec::new()
    };
    Ok((EditOp::SetExteriorEntrance { entrance: prev }, deltas))
}

fn apply_exterior_surroundings(
    doc: &mut PresetDocument,
    surroundings: ExteriorSurroundings,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let clamped = match surroundings {
        ExteriorSurroundings::MeadowStudio => ExteriorSurroundings::MeadowStudio,
        ExteriorSurroundings::FlatStudio => ExteriorSurroundings::FlatStudio,
        ExteriorSurroundings::Ward {
            district,
            plot_number,
        } => ExteriorSurroundings::Ward {
            district,
            plot_number: plot_number.clamp(1, 60),
        },
    };
    let ext = doc.exterior.get_or_insert_with(Default::default);
    let prev = ext.surroundings;
    ext.surroundings = clamped;
    let deltas = if doc.shell.active_scope == ZoneScope::Exterior && prev != clamped {
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::SurroundingsChanged,
        }]
    } else {
        Vec::new()
    };
    Ok((
        EditOp::SetExteriorSurroundings { surroundings: prev },
        deltas,
    ))
}

fn layout_snapshot(doc: &PresetDocument, reason: ShellRebuildReason) -> EditOp {
    EditOp::RestoreFullLayout {
        reason,
        shell: Box::new(doc.shell.clone()),
        interior: Box::new(doc.interior.clone()),
        exterior: Box::new(doc.exterior.clone()),
    }
}

fn apply_reset_for_house_size(
    doc: &mut PresetDocument,
    size: HouseSize,
    district: HousingDistrict,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let inverse = layout_snapshot(doc, ShellRebuildReason::HouseSizeChanged);

    doc.interior.furniture.clear();
    doc.interior.groups.clear();
    doc.interior.fixtures = StoredHouseInterior::default();
    if size.is_single_room() {
        doc.exterior = None;
        doc.shell.active_scope = ZoneScope::Interior;
    } else {
        doc.exterior = Some(ExteriorSection::default());
    }
    doc.shell.size = size;
    doc.shell.district = district;
    doc.shell.renovation_row_id = 0;
    doc.shell.territory_override = None;

    Ok((
        inverse,
        vec![SceneDelta::RebuildShell {
            reason: ShellRebuildReason::HouseSizeChanged,
        }],
    ))
}

fn apply_restore_full_layout(
    doc: &mut PresetDocument,
    reason: ShellRebuildReason,
    shell: EstateShellConfig,
    interior: InteriorSection,
    exterior: Option<ExteriorSection>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    let inverse = layout_snapshot(doc, reason.clone());

    doc.shell = shell;
    doc.interior = interior;
    doc.exterior = exterior;

    Ok((inverse, vec![SceneDelta::RebuildShell { reason }]))
}

fn apply_shell_config(
    doc: &mut PresetDocument,
    mut shell: EstateShellConfig,
    adjusted_fixtures: Option<StoredHouseInterior>,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    if shell.size.is_single_room() && shell.active_scope == ZoneScope::Exterior {
        shell.active_scope = ZoneScope::Interior;
    }
    let reason = if doc.shell.active_scope != shell.active_scope {
        ShellRebuildReason::ActiveScopeChanged
    } else if doc.shell.size != shell.size {
        ShellRebuildReason::HouseSizeChanged
    } else if doc.shell.district != shell.district {
        ShellRebuildReason::DistrictChanged
    } else {
        ShellRebuildReason::RenovationChanged
    };
    let inverse = layout_snapshot(doc, reason.clone());
    if let Some(ext) = &mut doc.exterior {
        ext.entrance = ext.entrance.clamp_for_size(shell.size);
    }
    doc.shell = shell;
    if let Some(next_fix) = adjusted_fixtures {
        doc.interior.fixtures = next_fix;
    }
    Ok((inverse, vec![SceneDelta::RebuildShell { reason }]))
}

fn apply_upsert_camera(
    doc: &mut PresetDocument,
    bookmark: CameraBookmark,
) -> Result<(EditOp, Vec<SceneDelta>)> {
    if let Some(existing) = doc.cameras.iter_mut().find(|c| c.id == bookmark.id) {
        let prev = existing.clone();
        *existing = bookmark;
        return Ok((EditOp::UpsertCameraBookmark { bookmark: prev }, Vec::new()));
    }
    let id = bookmark.id;
    doc.cameras.push(bookmark);
    Ok((EditOp::RemoveCameraBookmark { id }, Vec::new()))
}

fn apply_remove_camera(doc: &mut PresetDocument, id: u64) -> Result<(EditOp, Vec<SceneDelta>)> {
    let Some(pos) = doc.cameras.iter().position(|c| c.id == id) else {
        bail!("Missing CameraBookmark {id}");
    };
    let prev = doc.cameras.remove(pos);
    Ok((EditOp::UpsertCameraBookmark { bookmark: prev }, Vec::new()))
}
