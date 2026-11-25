use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL};
use crate::catalog::HousingCatalog;
use crate::catalog::types::{
    FurnitureEntry, HousingPileLimitRow, PlacementCategory, SpecialBehavior,
};
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::scene::collision::ShellCollisionData;
use crate::scene::ids::{HouseSize, ObjectId, ZoneScope};

const INDOOR_BOUNDS_TOL_XZ: f32 = 0.35;
const INDOOR_BOUNDS_TOL_Y: f32 = 0.50;
const EXTERIOR_MAX_ABS_Y: f32 = 7.0;
const GROUNDED_CLEARANCE_MAX: f32 = 0.02;
const FLOOR_LOW_FLOAT_MIN_SAFE: f32 = 0.38;
const TABLETOP_LOW_FLOAT_MIN_SAFE: f32 = 0.25;
const TABLETOP_SUPPORT_SNAP_TOL: f32 = 0.03;
const ATTACHMENT_CLUSTER_RADIUS_XZ: f32 = 0.50;
const ATTACHMENT_CLUSTER_HALF_Y: f32 = 0.35;
const ATTACHMENT_CLUSTER_LIMIT: usize = 10;
const RAYCAST_DOWN_OFFSET_Y: f32 = 0.05;
const RAYCAST_DOWN_MAX_DIST: f32 = 12.0;
const VANILLA_SURFACE_TOL: f32 = 0.05;
const VANILLA_WALL_ATTACH_MAX_DIST: f32 = 0.35;
const VANILLA_WALL_CLEARANCE_DIST: f32 = 0.12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValidationSeverity {
    #[default]
    Ok,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ValidationOptions {
    pub strict_vanilla: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecialCapKind {
    Aquarium,
    Mannequin,
    Flowerpot,
    NpcPermit,
    Orchestrion,
    MessageBook,
    AetherialWheel,
    TripleTriad,
    ChocoboStable,
    GardenPatch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValidationIssueKind {
    InvalidTransform,
    WrongScope {
        expected: ZoneScope,
        actual: ZoneScope,
    },
    OutOfBounds {
        pos: [f32; 3],
    },
    PileLimitOverlap {
        other_id: ObjectId,
        other_catalog_id: u16,
    },
    TotalSlotLimitExceeded {
        used: usize,
        limit: usize,
    },
    SpecialCategoryCapExceeded {
        kind: SpecialCapKind,
        used: usize,
        limit: usize,
    },
    LowFloatSnapRisk {
        clearance_m: f32,
        min_safe_m: f32,
    },
    ParentAttachmentOverload {
        count: usize,
        limit: usize,
    },
    VanillaSurfaceMissing,
    VanillaWallClearanceBlocked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValidationIssue {
    pub severity: ValidationSeverity,
    pub kind: ValidationIssueKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectValidation {
    pub worst: ValidationSeverity,
    pub issues: Vec<ValidationIssue>,
}

impl ObjectValidation {
    pub fn push(&mut self, severity: ValidationSeverity, kind: ValidationIssueKind) {
        if severity > self.worst {
            self.worst = severity;
        }
        self.issues.push(ValidationIssue { severity, kind });
    }

    pub fn is_ok(&self) -> bool {
        self.worst == ValidationSeverity::Ok
    }

    pub fn has_error(&self) -> bool {
        self.worst == ValidationSeverity::Error
    }

    pub fn has_warning(&self) -> bool {
        self.worst == ValidationSeverity::Warning
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValidationReport {
    pub per_object: HashMap<ObjectId, ObjectValidation>,
    pub global_issues: Vec<ValidationIssue>,
    pub error_object_count: usize,
    pub warning_object_count: usize,
    pub total_errors: usize,
    pub total_warnings: usize,
}

impl ValidationReport {
    pub fn severity_for(&self, id: ObjectId) -> ValidationSeverity {
        self.per_object
            .get(&id)
            .map_or(ValidationSeverity::Ok, |v| v.worst)
    }

    pub fn issues_for(&self, id: ObjectId) -> &[ValidationIssue] {
        self.per_object
            .get(&id)
            .map_or(&[], |v| v.issues.as_slice())
    }

    pub fn has_errors(&self) -> bool {
        self.total_errors > 0
    }

    fn record_object(
        &mut self,
        id: ObjectId,
        severity: ValidationSeverity,
        kind: ValidationIssueKind,
    ) {
        self.per_object.entry(id).or_default().push(severity, kind);
    }

    fn finalize_counts(&mut self) {
        self.error_object_count = 0;
        self.warning_object_count = 0;
        self.total_errors = 0;
        self.total_warnings = 0;

        for issue in &self.global_issues {
            match issue.severity {
                ValidationSeverity::Error => self.total_errors += 1,
                ValidationSeverity::Warning => self.total_warnings += 1,
                ValidationSeverity::Ok => {}
            }
        }
        for val in self.per_object.values() {
            match val.worst {
                ValidationSeverity::Error => self.error_object_count += 1,
                ValidationSeverity::Warning => self.warning_object_count += 1,
                ValidationSeverity::Ok => {}
            }
            for issue in &val.issues {
                match issue.severity {
                    ValidationSeverity::Error => self.total_errors += 1,
                    ValidationSeverity::Warning => self.total_warnings += 1,
                    ValidationSeverity::Ok => {}
                }
            }
        }
    }
}

/// Official FFXIV 7.58 special housing category caps by estate size.
pub const fn special_category_cap(size: HouseSize, kind: SpecialCapKind) -> usize {
    match kind {
        SpecialCapKind::Aquarium | SpecialCapKind::Mannequin => match size {
            HouseSize::Apartment | HouseSize::FcRoom => 4,
            HouseSize::Small => 6,
            HouseSize::Medium => 8,
            HouseSize::Large => 10,
        },
        SpecialCapKind::Flowerpot => match size {
            HouseSize::Apartment | HouseSize::FcRoom | HouseSize::Small => 2,
            HouseSize::Medium => 3,
            HouseSize::Large => 4,
        },
        SpecialCapKind::NpcPermit => match size {
            HouseSize::Apartment | HouseSize::FcRoom => 2,
            HouseSize::Small => 4,
            HouseSize::Medium => 6,
            HouseSize::Large => 8,
        },
        SpecialCapKind::Orchestrion
        | SpecialCapKind::MessageBook
        | SpecialCapKind::AetherialWheel
        | SpecialCapKind::TripleTriad
        | SpecialCapKind::ChocoboStable => 1,
        SpecialCapKind::GardenPatch => match size {
            HouseSize::Apartment | HouseSize::FcRoom => 0,
            HouseSize::Small => 1,
            HouseSize::Medium => 2,
            HouseSize::Large => 3,
        },
    }
}

pub const fn special_cap_kind_for_behavior(behavior: SpecialBehavior) -> Option<SpecialCapKind> {
    match behavior {
        SpecialBehavior::Aquarium { .. } => Some(SpecialCapKind::Aquarium),
        SpecialBehavior::Mannequin => Some(SpecialCapKind::Mannequin),
        SpecialBehavior::Flowerpot => Some(SpecialCapKind::Flowerpot),
        SpecialBehavior::NpcPermit { .. } => Some(SpecialCapKind::NpcPermit),
        SpecialBehavior::Orchestrion => Some(SpecialCapKind::Orchestrion),
        SpecialBehavior::MessageBook => Some(SpecialCapKind::MessageBook),
        SpecialBehavior::AetherialWheel { .. } => Some(SpecialCapKind::AetherialWheel),
        SpecialBehavior::TripleTriad => Some(SpecialCapKind::TripleTriad),
        SpecialBehavior::ChocoboStable => Some(SpecialCapKind::ChocoboStable),
        SpecialBehavior::GardenPatch => Some(SpecialCapKind::GardenPatch),
        SpecialBehavior::None
        | SpecialBehavior::InteractiveSwitch
        | SpecialBehavior::CraftingFacility { .. }
        | SpecialBehavior::Food
        | SpecialBehavior::MaterialSlot { .. }
        | SpecialBehavior::StrikingDummy { .. } => None,
    }
}

/// Validates all placed objects for `scope` in `document` against FFXIV 7.58 placement rules.
pub fn validate_preset(
    document: &PresetDocument,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    shell_collision: Option<&ShellCollisionData>,
    options: ValidationOptions,
) -> ValidationReport {
    validate_objects(
        document.scope_objects(scope),
        scope,
        document.shell.size,
        catalog,
        shell_collision,
        options,
    )
}

/// Validates a slice of placed objects for `(scope, size)` against FFXIV 7.58 placement rules.
pub fn validate_objects(
    objects: &[PlacedObject],
    scope: ZoneScope,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
    shell_collision: Option<&ShellCollisionData>,
    options: ValidationOptions,
) -> ValidationReport {
    let mut report = ValidationReport::default();
    let slot_limit = slot_cap_for_scope(size, scope);
    if objects.len() > slot_limit {
        let kind = ValidationIssueKind::TotalSlotLimitExceeded {
            used: objects.len(),
            limit: slot_limit,
        };
        report.global_issues.push(ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: kind.clone(),
        });
        for obj in objects.iter().skip(slot_limit) {
            report.record_object(obj.id, ValidationSeverity::Error, kind.clone());
        }
    }

    let mut special_buckets: HashMap<SpecialCapKind, Vec<ObjectId>> = HashMap::new();
    let mut pile_items: Vec<(&PlacedObject, &HousingPileLimitRow)> = Vec::new();
    let mut attach_items: Vec<&PlacedObject> = Vec::new();
    let bounds = resolve_scope_bounds(scope, size, shell_collision);

    for obj in objects {
        let entry = resolve_catalog_entry(catalog, scope, obj.catalog_id);
        check_scope_error(&mut report, obj, scope, catalog, entry);

        if let Some(e) = entry
            && let Some(kind) = special_cap_kind_for_behavior(e.special)
        {
            special_buckets.entry(kind).or_default().push(obj.id);
        }

        if !transform_is_finite(obj) {
            report.record_object(
                obj.id,
                ValidationSeverity::Error,
                ValidationIssueKind::InvalidTransform,
            );
            continue;
        }

        if !point_in_bounds(obj.transform.pos, scope, bounds) {
            report.record_object(
                obj.id,
                ValidationSeverity::Error,
                ValidationIssueKind::OutOfBounds {
                    pos: obj.transform.pos,
                },
            );
        }

        if let Some(e) = entry {
            if scope == ZoneScope::Interior
                && let Some(cat) = catalog
                && e.pile_limit_id > 0
                && let Some(row) = cat.pile_limit(e.pile_limit_id)
            {
                pile_items.push((obj, row));
            }
            if scope == ZoneScope::Interior
                && matches!(
                    e.category,
                    PlacementCategory::Tabletop | PlacementCategory::WallMounted
                )
            {
                attach_items.push(obj);
            }
            if let Some(sc) = shell_collision.filter(|s| !s.is_empty()) {
                let target = report.per_object.entry(obj.id).or_default();
                check_surface_and_vanilla(target, obj, scope, e.category, sc, options);
            }
        }
    }

    check_special_caps(&mut report, size, &special_buckets);
    check_pile_overlaps(&mut report, &pile_items);
    check_attachment_clusters(&mut report, &attach_items);

    report.per_object.retain(|_, v| !v.issues.is_empty());
    report.finalize_counts();
    report
}

/// Validates placing or moving a single `candidate` alongside `existing` objects.
/// Any item in `existing` with `id == candidate.id` is ignored so this works for both
/// new ghost previews and live repositioning of an existing object.
pub fn validate_single_candidate(
    candidate: &PlacedObject,
    existing: &[PlacedObject],
    scope: ZoneScope,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
    shell_collision: Option<&ShellCollisionData>,
    options: ValidationOptions,
) -> ObjectValidation {
    let mut result = ObjectValidation::default();
    let other_count = existing.iter().filter(|o| o.id != candidate.id).count();
    let total_used = other_count + 1;
    let slot_limit = slot_cap_for_scope(size, scope);
    if total_used > slot_limit {
        result.push(
            ValidationSeverity::Error,
            ValidationIssueKind::TotalSlotLimitExceeded {
                used: total_used,
                limit: slot_limit,
            },
        );
    }

    let entry = resolve_catalog_entry(catalog, scope, candidate.catalog_id);
    if let Some(actual) = wrong_scope_actual(scope, catalog, candidate.catalog_id, entry) {
        result.push(
            ValidationSeverity::Error,
            ValidationIssueKind::WrongScope {
                expected: scope,
                actual,
            },
        );
    }

    if let Some(e) = entry
        && let Some(kind) = special_cap_kind_for_behavior(e.special)
    {
        let existing_same = existing
            .iter()
            .filter(|o| o.id != candidate.id)
            .filter(|o| {
                resolve_catalog_entry(catalog, scope, o.catalog_id)
                    .and_then(|oe| special_cap_kind_for_behavior(oe.special))
                    == Some(kind)
            })
            .count();
        let used = existing_same + 1;
        let limit = special_category_cap(size, kind);
        if used > limit {
            result.push(
                ValidationSeverity::Error,
                ValidationIssueKind::SpecialCategoryCapExceeded { kind, used, limit },
            );
        }
    }

    if !transform_is_finite(candidate) {
        result.push(
            ValidationSeverity::Error,
            ValidationIssueKind::InvalidTransform,
        );
        return result;
    }

    let bounds = resolve_scope_bounds(scope, size, shell_collision);
    if !point_in_bounds(candidate.transform.pos, scope, bounds) {
        result.push(
            ValidationSeverity::Error,
            ValidationIssueKind::OutOfBounds {
                pos: candidate.transform.pos,
            },
        );
    }

    if let Some(e) = entry {
        if scope == ZoneScope::Interior
            && let Some(cat) = catalog
            && e.pile_limit_id > 0
            && let Some(row_a) = cat.pile_limit(e.pile_limit_id)
        {
            for other in existing.iter().filter(|o| o.id != candidate.id) {
                if !transform_is_finite(other) {
                    continue;
                }
                if let Some(oe) = cat.furniture_by_catalog(ZoneScope::Interior, other.catalog_id)
                    && oe.pile_limit_id > 0
                    && let Some(row_b) = cat.pile_limit(oe.pile_limit_id)
                    && pile_items_overlap(candidate, row_a, other, row_b)
                {
                    result.push(
                        ValidationSeverity::Error,
                        ValidationIssueKind::PileLimitOverlap {
                            other_id: other.id,
                            other_catalog_id: other.catalog_id,
                        },
                    );
                }
            }
        }

        if scope == ZoneScope::Interior
            && matches!(
                e.category,
                PlacementCategory::Tabletop | PlacementCategory::WallMounted
            )
        {
            let mut cluster_count = 1usize;
            for other in existing.iter().filter(|o| o.id != candidate.id) {
                if !transform_is_finite(other) {
                    continue;
                }
                let is_attached = resolve_catalog_entry(catalog, scope, other.catalog_id)
                    .is_some_and(|oe| {
                        matches!(
                            oe.category,
                            PlacementCategory::Tabletop | PlacementCategory::WallMounted
                        )
                    });
                if is_attached && within_attachment_cluster(candidate, other) {
                    cluster_count += 1;
                }
            }
            if cluster_count > ATTACHMENT_CLUSTER_LIMIT {
                result.push(
                    ValidationSeverity::Warning,
                    ValidationIssueKind::ParentAttachmentOverload {
                        count: cluster_count,
                        limit: ATTACHMENT_CLUSTER_LIMIT,
                    },
                );
            }
        }

        if let Some(sc) = shell_collision.filter(|s| !s.is_empty()) {
            check_surface_and_vanilla(&mut result, candidate, scope, e.category, sc, options);
        }
    }

    result
}

fn slot_cap_for_scope(size: HouseSize, scope: ZoneScope) -> usize {
    match scope {
        ZoneScope::Interior => size.interior_slot_cap(),
        ZoneScope::Exterior => size.exterior_slot_cap(),
    }
}

fn transform_is_finite(obj: &PlacedObject) -> bool {
    obj.transform.pos.iter().all(|v| v.is_finite()) && obj.transform.rotation_rad.is_finite()
}

fn resolve_catalog_entry(
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    catalog_id: u16,
) -> Option<&FurnitureEntry> {
    catalog?.furniture_by_catalog(scope, catalog_id)
}

fn wrong_scope_actual(
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    catalog_id: u16,
    entry: Option<&FurnitureEntry>,
) -> Option<ZoneScope> {
    if let Some(e) = entry {
        if e.domain != scope {
            return Some(e.domain);
        }
        let cat_scope = e.category.scope();
        if cat_scope != scope {
            return Some(cat_scope);
        }
        return None;
    }
    let other_scope = match scope {
        ZoneScope::Interior => ZoneScope::Exterior,
        ZoneScope::Exterior => ZoneScope::Interior,
    };
    catalog
        .and_then(|c| c.furniture_by_catalog(other_scope, catalog_id))
        .map(|e| e.domain)
}

fn check_scope_error(
    report: &mut ValidationReport,
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    entry: Option<&FurnitureEntry>,
) {
    if let Some(actual) = wrong_scope_actual(scope, catalog, obj.catalog_id, entry) {
        report.record_object(
            obj.id,
            ValidationSeverity::Error,
            ValidationIssueKind::WrongScope {
                expected: scope,
                actual,
            },
        );
    }
}

fn resolve_scope_bounds(
    scope: ZoneScope,
    size: HouseSize,
    shell_collision: Option<&ShellCollisionData>,
) -> (Vec3, Vec3) {
    match scope {
        ZoneScope::Interior => {
            if let Some(sc) = shell_collision
                && sc.has_placeable_bounds
            {
                let tol = Vec3::new(
                    INDOOR_BOUNDS_TOL_XZ,
                    INDOOR_BOUNDS_TOL_Y,
                    INDOOR_BOUNDS_TOL_XZ,
                );
                return (sc.placeable_bounds_min - tol, sc.placeable_bounds_max + tol);
            }
            let (bmin, bmax) = match size {
                HouseSize::Apartment | HouseSize::FcRoom => {
                    (Vec3::new(-6.5, -1.0, -6.5), Vec3::new(6.5, 6.5, 6.5))
                }
                HouseSize::Small => (Vec3::new(-10.0, -7.5, -10.0), Vec3::new(10.0, 6.5, 10.0)),
                HouseSize::Medium => (Vec3::new(-14.5, -8.5, -14.5), Vec3::new(14.5, 11.5, 14.5)),
                HouseSize::Large => (Vec3::new(-22.0, -9.5, -22.0), Vec3::new(22.0, 14.5, 22.0)),
            };
            let tol = Vec3::new(
                INDOOR_BOUNDS_TOL_XZ,
                INDOOR_BOUNDS_TOL_Y,
                INDOOR_BOUNDS_TOL_XZ,
            );
            (bmin - tol, bmax + tol)
        }
        ZoneScope::Exterior => {
            if let Some(sc) = shell_collision
                && sc.has_placeable_bounds
            {
                return (
                    Vec3::new(
                        sc.placeable_bounds_min.x - INDOOR_BOUNDS_TOL_XZ,
                        -EXTERIOR_MAX_ABS_Y,
                        sc.placeable_bounds_min.z - INDOOR_BOUNDS_TOL_XZ,
                    ),
                    Vec3::new(
                        sc.placeable_bounds_max.x + INDOOR_BOUNDS_TOL_XZ,
                        EXTERIOR_MAX_ABS_Y,
                        sc.placeable_bounds_max.z + INDOOR_BOUNDS_TOL_XZ,
                    ),
                );
            }
            let (half_x, half_z) = match size {
                HouseSize::Small => (12.0, 12.0),
                HouseSize::Medium => (16.0, 16.0),
                HouseSize::Large => (20.0, 24.0),
                HouseSize::Apartment | HouseSize::FcRoom => (0.0, 0.0),
            };
            (
                Vec3::new(-half_x, -EXTERIOR_MAX_ABS_Y, -half_z),
                Vec3::new(half_x, EXTERIOR_MAX_ABS_Y, half_z),
            )
        }
    }
}

fn point_in_bounds(pos: [f32; 3], scope: ZoneScope, (bmin, bmax): (Vec3, Vec3)) -> bool {
    if scope == ZoneScope::Exterior && pos[1].abs() > EXTERIOR_MAX_ABS_Y {
        return false;
    }
    pos[0] >= bmin.x
        && pos[0] <= bmax.x
        && pos[1] >= bmin.y
        && pos[1] <= bmax.y
        && pos[2] >= bmin.z
        && pos[2] <= bmax.z
}

fn check_special_caps(
    report: &mut ValidationReport,
    size: HouseSize,
    buckets: &HashMap<SpecialCapKind, Vec<ObjectId>>,
) {
    for (&kind, ids) in buckets {
        let limit = special_category_cap(size, kind);
        if ids.len() <= limit {
            continue;
        }
        let issue_kind = ValidationIssueKind::SpecialCategoryCapExceeded {
            kind,
            used: ids.len(),
            limit,
        };
        report.global_issues.push(ValidationIssue {
            severity: ValidationSeverity::Error,
            kind: issue_kind.clone(),
        });
        for &id in ids.iter().skip(limit) {
            report.record_object(id, ValidationSeverity::Error, issue_kind.clone());
        }
    }
}

fn check_pile_overlaps(
    report: &mut ValidationReport,
    pile_items: &[(&PlacedObject, &HousingPileLimitRow)],
) {
    for i in 0..pile_items.len() {
        let (obj_a, row_a) = pile_items[i];
        for &(obj_b, row_b) in &pile_items[i + 1..] {
            if pile_items_overlap(obj_a, row_a, obj_b, row_b) {
                report.record_object(
                    obj_a.id,
                    ValidationSeverity::Error,
                    ValidationIssueKind::PileLimitOverlap {
                        other_id: obj_b.id,
                        other_catalog_id: obj_b.catalog_id,
                    },
                );
                report.record_object(
                    obj_b.id,
                    ValidationSeverity::Error,
                    ValidationIssueKind::PileLimitOverlap {
                        other_id: obj_a.id,
                        other_catalog_id: obj_a.catalog_id,
                    },
                );
            }
        }
    }
}

fn pile_pair_compatible(row_a: &HousingPileLimitRow, row_b: &HousingPileLimitRow) -> bool {
    let a_in_b = row_a
        .id
        .checked_sub(1)
        .and_then(|idx| row_b.compat.get(usize::from(idx)))
        .copied()
        .unwrap_or(false);
    let b_in_a = row_b
        .id
        .checked_sub(1)
        .and_then(|idx| row_a.compat.get(usize::from(idx)))
        .copied()
        .unwrap_or(false);
    a_in_b || b_in_a
}

/// Retail `ffxiv_dx11.exe` `sub_140E2A6E0` + `sub_140E4D5D0` pile-limit overlap check.
fn pile_items_overlap(
    a: &PlacedObject,
    row_a: &HousingPileLimitRow,
    b: &PlacedObject,
    row_b: &HousingPileLimitRow,
) -> bool {
    if row_a.id == 0 || row_b.id == 0 || pile_pair_compatible(row_a, row_b) {
        return false;
    }

    let h_a = f32::from(row_a.height_cm) * 0.01;
    let h_b = f32::from(row_b.height_cm) * 0.01;
    let ay = a.transform.pos[1];
    let by = b.transform.pos[1];
    if ay > by + h_b || by > ay + h_a {
        return false;
    }

    let hx_a = f32::from(row_a.width_cm) * 0.005;
    let hz_a = f32::from(row_a.depth_cm) * 0.005;
    let hx_b = f32::from(row_b.width_cm) * 0.005;
    let hz_b = f32::from(row_b.depth_cm) * 0.005;

    let dx = a.transform.pos[0] - b.transform.pos[0];
    let dz = a.transform.pos[2] - b.transform.pos[2];
    let dist_xz_sq = dx * dx + dz * dz;
    let coarse_r = (hx_a.max(hz_a) + hx_b.max(hz_b)) * 1.1;
    if dist_xz_sq > coarse_r * coarse_r {
        return false;
    }

    pile_rects_overlap_2d(
        [a.transform.pos[0], a.transform.pos[2]],
        [hx_a, hz_a],
        a.transform.rotation_rad,
        [b.transform.pos[0], b.transform.pos[2]],
        [hx_b, hz_b],
        b.transform.rotation_rad,
    )
}

#[derive(Clone, Copy)]
struct Obb2D {
    center: Vec2,
    ux: Vec2,
    uz: Vec2,
    half: Vec2,
    corners: [Vec2; 4],
}

impl Obb2D {
    fn new(center: [f32; 2], half: [f32; 2], yaw_rad: f32) -> Self {
        let (sin_y, cos_y) = yaw_rad.sin_cos();
        let ux = Vec2::new(cos_y, -sin_y);
        let uz = Vec2::new(sin_y, cos_y);
        let c = Vec2::from_array(center);
        let h = Vec2::from_array(half);
        let ex = ux * h.x;
        let ez = uz * h.y;
        Self {
            center: c,
            ux,
            uz,
            half: h,
            corners: [c - ex - ez, c + ex - ez, c + ex + ez, c - ex + ez],
        }
    }

    fn contains(&self, p: Vec2) -> bool {
        let rel = p - self.center;
        rel.dot(self.ux).abs() <= self.half.x + 1e-5 && rel.dot(self.uz).abs() <= self.half.y + 1e-5
    }
}

/// Exact rotated 2D OBB intersection matching retail `sub_140E4D5D0`
/// (corners of A in B, corners of B in A, or any edge-edge intersection).
pub fn pile_rects_overlap_2d(
    pos_a: [f32; 2],
    half_a: [f32; 2],
    yaw_a: f32,
    pos_b: [f32; 2],
    half_b: [f32; 2],
    yaw_b: f32,
) -> bool {
    let a = Obb2D::new(pos_a, half_a, yaw_a);
    let b = Obb2D::new(pos_b, half_b, yaw_b);

    if a.corners.iter().any(|&p| b.contains(p)) || b.corners.iter().any(|&p| a.contains(p)) {
        return true;
    }

    for i in 0..4 {
        let a0 = a.corners[i];
        let a1 = a.corners[(i + 1) % 4];
        for j in 0..4 {
            let b0 = b.corners[j];
            let b1 = b.corners[(j + 1) % 4];
            if segments_intersect_2d(a0, a1, b0, b1) {
                return true;
            }
        }
    }
    false
}

fn cross_2d(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn point_on_segment_2d(p: Vec2, a: Vec2, b: Vec2) -> bool {
    let min_x = a.x.min(b.x) - 1e-5;
    let max_x = a.x.max(b.x) + 1e-5;
    let min_y = a.y.min(b.y) - 1e-5;
    let max_y = a.y.max(b.y) + 1e-5;
    p.x >= min_x && p.x <= max_x && p.y >= min_y && p.y <= max_y
}

fn segments_intersect_2d(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> bool {
    let ab = a1 - a0;
    let cd = b1 - b0;
    let d1 = cross_2d(ab, b0 - a0);
    let d2 = cross_2d(ab, b1 - a0);
    let d3 = cross_2d(cd, a0 - b0);
    let d4 = cross_2d(cd, a1 - b0);

    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    let eps = 1e-5;
    (d1.abs() <= eps && point_on_segment_2d(b0, a0, a1))
        || (d2.abs() <= eps && point_on_segment_2d(b1, a0, a1))
        || (d3.abs() <= eps && point_on_segment_2d(a0, b0, b1))
        || (d4.abs() <= eps && point_on_segment_2d(a1, b0, b1))
}

fn within_attachment_cluster(a: &PlacedObject, b: &PlacedObject) -> bool {
    let dx = a.transform.pos[0] - b.transform.pos[0];
    let dz = a.transform.pos[2] - b.transform.pos[2];
    let dy = (a.transform.pos[1] - b.transform.pos[1]).abs();
    dy <= ATTACHMENT_CLUSTER_HALF_Y
        && dx * dx + dz * dz <= ATTACHMENT_CLUSTER_RADIUS_XZ * ATTACHMENT_CLUSTER_RADIUS_XZ
}

fn check_attachment_clusters(report: &mut ValidationReport, attach_items: &[&PlacedObject]) {
    if attach_items.len() <= ATTACHMENT_CLUSTER_LIMIT {
        return;
    }
    for (i, &item) in attach_items.iter().enumerate() {
        let mut count = 1usize;
        for (j, &other) in attach_items.iter().enumerate() {
            if i != j && within_attachment_cluster(item, other) {
                count += 1;
            }
        }
        if count > ATTACHMENT_CLUSTER_LIMIT {
            report.record_object(
                item.id,
                ValidationSeverity::Warning,
                ValidationIssueKind::ParentAttachmentOverload {
                    count,
                    limit: ATTACHMENT_CLUSTER_LIMIT,
                },
            );
        }
    }
}

fn check_surface_and_vanilla(
    target: &mut ObjectValidation,
    obj: &PlacedObject,
    _scope: ZoneScope,
    category: PlacementCategory,
    shell_collision: &ShellCollisionData,
    options: ValidationOptions,
) {
    let pos = Vec3::from_array(obj.transform.pos);
    let ray_origin = Vec3::new(pos.x, pos.y + RAYCAST_DOWN_OFFSET_Y, pos.z);
    let down_hit = shell_collision.raycast_down(
        ray_origin,
        RAYCAST_DOWN_MAX_DIST,
        PCB_MAT_FLOOR | PCB_MAT_TABLETOP,
    );

    match category {
        PlacementCategory::Floor
        | PlacementCategory::Table
        | PlacementCategory::Rug
        | PlacementCategory::OutdoorFurnishing => {
            let floor_hit = down_hit
                .filter(|h| (h.material & PCB_MAT_FLOOR) != 0)
                .or_else(|| {
                    shell_collision.raycast_down(ray_origin, RAYCAST_DOWN_MAX_DIST, PCB_MAT_FLOOR)
                });
            if let Some(hit) = floor_hit {
                let clearance = (pos.y - hit.point.y).max(0.0);
                if clearance > GROUNDED_CLEARANCE_MAX && clearance < FLOOR_LOW_FLOAT_MIN_SAFE {
                    target.push(
                        ValidationSeverity::Warning,
                        ValidationIssueKind::LowFloatSnapRisk {
                            clearance_m: clearance,
                            min_safe_m: FLOOR_LOW_FLOAT_MIN_SAFE,
                        },
                    );
                }
            }
        }
        PlacementCategory::Tabletop => {
            let supported_by_tabletop = down_hit.is_some_and(|h| {
                (h.material & PCB_MAT_TABLETOP) != 0
                    && (pos.y - h.point.y).abs() <= TABLETOP_SUPPORT_SNAP_TOL
            });
            if !supported_by_tabletop {
                let floor_hit = down_hit
                    .filter(|h| (h.material & PCB_MAT_FLOOR) != 0)
                    .or_else(|| {
                        shell_collision.raycast_down(
                            ray_origin,
                            RAYCAST_DOWN_MAX_DIST,
                            PCB_MAT_FLOOR,
                        )
                    });
                if let Some(hit) = floor_hit {
                    let clearance = (pos.y - hit.point.y).max(0.0);
                    if clearance > GROUNDED_CLEARANCE_MAX && clearance < TABLETOP_LOW_FLOAT_MIN_SAFE
                    {
                        target.push(
                            ValidationSeverity::Warning,
                            ValidationIssueKind::LowFloatSnapRisk {
                                clearance_m: clearance,
                                min_safe_m: TABLETOP_LOW_FLOAT_MIN_SAFE,
                            },
                        );
                    }
                }
            }
        }
        PlacementCategory::WallMounted => {}
    }

    if options.strict_vanilla {
        check_strict_vanilla_rules(target, pos, category, shell_collision, down_hit);
    }
}

fn check_strict_vanilla_rules(
    target: &mut ObjectValidation,
    pos: Vec3,
    category: PlacementCategory,
    shell_collision: &ShellCollisionData,
    down_hit: Option<crate::assets::pcb::PcbHit>,
) {
    let cardinal_origin = Vec3::new(pos.x, pos.y + 0.2, pos.z);
    let cardinals = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];

    match category {
        PlacementCategory::Floor
        | PlacementCategory::Table
        | PlacementCategory::Rug
        | PlacementCategory::OutdoorFurnishing => {
            let has_floor = down_hit.is_some_and(|h| {
                (h.material & PCB_MAT_FLOOR) != 0
                    && (pos.y - h.point.y).abs() <= VANILLA_SURFACE_TOL
            });
            if !has_floor {
                target.push(
                    ValidationSeverity::Error,
                    ValidationIssueKind::VanillaSurfaceMissing,
                );
            }
            let blocked = cardinals.iter().any(|&dir| {
                shell_collision
                    .raycast(
                        cardinal_origin,
                        dir,
                        VANILLA_WALL_CLEARANCE_DIST,
                        PCB_MAT_WALL | PCB_MAT_OBSTACLE,
                    )
                    .is_some()
            });
            if blocked {
                target.push(
                    ValidationSeverity::Error,
                    ValidationIssueKind::VanillaWallClearanceBlocked,
                );
            }
        }
        PlacementCategory::Tabletop => {
            let has_support = down_hit.is_some_and(|h| {
                (h.material & (PCB_MAT_FLOOR | PCB_MAT_TABLETOP)) != 0
                    && (pos.y - h.point.y).abs() <= VANILLA_SURFACE_TOL
            });
            if !has_support {
                target.push(
                    ValidationSeverity::Error,
                    ValidationIssueKind::VanillaSurfaceMissing,
                );
            }
            let blocked = cardinals.iter().any(|&dir| {
                shell_collision
                    .raycast(
                        cardinal_origin,
                        dir,
                        VANILLA_WALL_CLEARANCE_DIST,
                        PCB_MAT_WALL | PCB_MAT_OBSTACLE,
                    )
                    .is_some()
            });
            if blocked {
                target.push(
                    ValidationSeverity::Error,
                    ValidationIssueKind::VanillaWallClearanceBlocked,
                );
            }
        }
        PlacementCategory::WallMounted => {
            let has_wall = cardinals.iter().any(|&dir| {
                shell_collision
                    .raycast(
                        cardinal_origin,
                        dir,
                        VANILLA_WALL_ATTACH_MAX_DIST,
                        PCB_MAT_WALL,
                    )
                    .is_some()
            });
            if !has_wall {
                target.push(
                    ValidationSeverity::Error,
                    ValidationIssueKind::VanillaSurfaceMissing,
                );
            }
        }
    }
}
