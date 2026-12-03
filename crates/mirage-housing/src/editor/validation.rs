use std::collections::{HashMap, HashSet};

use glam::Vec2;

use super::placement_bounds::PlacementBounds;
use crate::catalog::HousingCatalog;
use crate::catalog::types::{FurnitureEntry, HousingPileLimitRow, SpecialBehavior};
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::housing_scene::ids::{HouseSize, ObjectId, ZoneScope};
use crate::scene::collision::ShellCollisionData;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValidationSeverity {
    #[default]
    Ok,
    Error,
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
    ItemIdMismatch {
        catalog_id: u16,
        stored: u32,
        expected: u32,
    },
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValidationReport {
    pub per_object: HashMap<ObjectId, ObjectValidation>,
    pub global_issues: Vec<ValidationIssue>,
    pub error_object_count: usize,
    pub total_errors: usize,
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

    pub fn summary_violation_count(&self) -> usize {
        let unattributed_global = self
            .global_issues
            .iter()
            .filter(|issue| {
                issue.severity == ValidationSeverity::Error
                    && !self
                        .per_object
                        .values()
                        .any(|v| v.issues.iter().any(|oi| oi.kind == issue.kind))
            })
            .count();
        self.error_object_count + unattributed_global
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
        self.total_errors = 0;

        for issue in &self.global_issues {
            if issue.severity == ValidationSeverity::Error {
                self.total_errors += 1;
            }
        }
        for val in self.per_object.values() {
            if val.worst == ValidationSeverity::Error {
                self.error_object_count += 1;
            }
            for issue in &val.issues {
                if issue.severity == ValidationSeverity::Error {
                    self.total_errors += 1;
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

/// Validates all placed objects for `scope` in `document` against retail FFXIV 7.58 placement rules.
pub fn validate_preset(
    document: &PresetDocument,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    shell_collision: Option<&ShellCollisionData>,
) -> ValidationReport {
    validate_objects(
        document.scope_objects(scope),
        scope,
        document.shell.size,
        catalog,
        shell_collision,
    )
}

/// Validates a slice of placed objects for `(scope, size)` against retail FFXIV 7.58 placement rules.
pub fn validate_objects(
    objects: &[PlacedObject],
    scope: ZoneScope,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
    shell_collision: Option<&ShellCollisionData>,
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
            kind,
        });
    }

    let mut special_buckets: HashMap<SpecialCapKind, Vec<ObjectId>> = HashMap::new();
    let mut pile_items: Vec<(&PlacedObject, &HousingPileLimitRow)> = Vec::new();
    let bounds = PlacementBounds::resolve(scope, size, shell_collision);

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

        if !bounds.contains(obj.transform.pos.into()) {
            report.record_object(
                obj.id,
                ValidationSeverity::Error,
                ValidationIssueKind::OutOfBounds {
                    pos: obj.transform.pos,
                },
            );
        }

        if scope == ZoneScope::Interior
            && let Some(e) = entry
            && let Some(cat) = catalog
            && e.pile_limit_id > 0
            && let Some(row) = cat.pile_limit(e.pile_limit_id)
        {
            pile_items.push((obj, row));
        }
    }

    check_special_caps(&mut report, size, &special_buckets);
    check_pile_overlaps(&mut report, &pile_items);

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
    if let Some(issue) = catalog_issue(scope, catalog, candidate, entry) {
        result.push(ValidationSeverity::Error, issue);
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

    let bounds = PlacementBounds::resolve(scope, size, shell_collision);
    if !bounds.contains(candidate.transform.pos.into()) {
        result.push(
            ValidationSeverity::Error,
            ValidationIssueKind::OutOfBounds {
                pos: candidate.transform.pos,
            },
        );
    }

    if scope == ZoneScope::Interior
        && let Some(e) = entry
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

fn catalog_issue(
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    object: &PlacedObject,
    entry: Option<&FurnitureEntry>,
) -> Option<ValidationIssueKind> {
    if object.catalog_id == 0 {
        return None;
    }
    if let Some(actual) = wrong_scope_actual(scope, catalog, object.catalog_id, entry) {
        return Some(ValidationIssueKind::WrongScope {
            expected: scope,
            actual,
        });
    }
    let expected = entry?.item_id;
    (expected != 0 && object.item_id != 0 && expected != object.item_id).then_some(
        ValidationIssueKind::ItemIdMismatch {
            catalog_id: object.catalog_id,
            stored: object.item_id,
            expected,
        },
    )
}

fn check_scope_error(
    report: &mut ValidationReport,
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    entry: Option<&FurnitureEntry>,
) {
    if let Some(issue) = catalog_issue(scope, catalog, obj, entry) {
        report.record_object(obj.id, ValidationSeverity::Error, issue);
    }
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
    if pile_items.len() <= 16 {
        for i in 0..pile_items.len() {
            let (obj_a, row_a) = pile_items[i];
            for &(obj_b, row_b) in &pile_items[i + 1..] {
                if pile_items_overlap(obj_a, row_a, obj_b, row_b) {
                    record_pile_overlap(report, obj_a, obj_b);
                }
            }
        }
        return;
    }

    const CELL_SIZE: f32 = 4.0;
    const INV_CELL: f32 = 1.0 / CELL_SIZE;
    const NORMAL_RADIUS_CAP: f32 = CELL_SIZE * 0.5;

    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let mut normal_cells: Vec<(usize, (i32, i32))> = Vec::with_capacity(pile_items.len());
    let mut oversized: Vec<usize> = Vec::new();

    for (idx, (obj, row)) in pile_items.iter().enumerate() {
        let x = obj.transform.pos[0];
        let z = obj.transform.pos[2];
        let hx = f32::from(row.width_cm) * 0.005;
        let hz = f32::from(row.depth_cm) * 0.005;
        let coarse_r = hx.max(hz) * 1.1;
        if !x.is_finite() || !z.is_finite() || !coarse_r.is_finite() || coarse_r > NORMAL_RADIUS_CAP
        {
            oversized.push(idx);
        } else {
            let cell = ((x * INV_CELL).floor() as i32, (z * INV_CELL).floor() as i32);
            grid.entry(cell).or_default().push(idx);
            normal_cells.push((idx, cell));
        }
    }

    let mut seen_pairs: HashSet<(usize, usize)> = HashSet::new();
    let mut matches: Vec<(usize, usize)> = Vec::new();

    let mut test_pair = |i: usize, j: usize| {
        let pair = if i < j { (i, j) } else { (j, i) };
        if !seen_pairs.insert(pair) {
            return;
        }
        let (obj_a, row_a) = pile_items[pair.0];
        let (obj_b, row_b) = pile_items[pair.1];
        if pile_items_overlap(obj_a, row_a, obj_b, row_b) {
            matches.push(pair);
        }
    };

    for (i, (cx, cz)) in normal_cells {
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some(bucket) = grid.get(&(cx + dx, cz + dz)) {
                    for &j in bucket {
                        if j > i {
                            test_pair(i, j);
                        }
                    }
                }
            }
        }
    }

    for &i in &oversized {
        for j in 0..pile_items.len() {
            if i != j {
                test_pair(i, j);
            }
        }
    }

    matches.sort_unstable();
    for (i, j) in matches {
        record_pile_overlap(report, pile_items[i].0, pile_items[j].0);
    }
}

fn record_pile_overlap(report: &mut ValidationReport, obj_a: &PlacedObject, obj_b: &PlacedObject) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_hash_check_pile_overlaps_matches_brute_force() {
        let row_normal = HousingPileLimitRow {
            id: 1,
            width_cm: 120,
            depth_cm: 120,
            height_cm: 100,
            compat: [false; 5],
        };
        let row_compat = HousingPileLimitRow {
            id: 2,
            width_cm: 120,
            depth_cm: 120,
            height_cm: 100,
            compat: [true, false, false, false, false],
        };
        let row_oversized = HousingPileLimitRow {
            id: 3,
            width_cm: 500,
            depth_cm: 450,
            height_cm: 150,
            compat: [false; 5],
        };

        let mut objs = Vec::new();
        let mut rows = Vec::new();
        for idx in 0..72u64 {
            // Cluster pairs around cell boundaries (multiples of 4.0) and negative coordinates.
            let cell_x = ((idx % 6) as f32 - 3.0) * 4.0 + if idx % 2 == 0 { -0.35 } else { 0.35 };
            let cell_z = ((idx / 6) as f32 - 5.0) * 2.0;
            let y = if idx % 7 == 0 { 1.5 } else { 0.0 };
            let obj = PlacedObject {
                id: ObjectId::new(idx + 1).unwrap(),
                catalog_id: (idx % 5 + 1) as u16,
                transform: crate::editor::document::Transform3D {
                    pos: [cell_x, y, cell_z],
                    rotation_rad: (idx as f32) * 0.37,
                },
                ..Default::default()
            };
            let row = if idx % 17 == 0 {
                &row_oversized
            } else if idx % 9 == 0 {
                &row_compat
            } else {
                &row_normal
            };
            objs.push(obj);
            rows.push(row);
        }
        let items: Vec<(&PlacedObject, &HousingPileLimitRow)> =
            objs.iter().zip(rows.iter().copied()).collect();

        let mut spatial_report = ValidationReport::default();
        check_pile_overlaps(&mut spatial_report, &items);

        let mut brute_report = ValidationReport::default();
        for i in 0..items.len() {
            let (obj_a, row_a) = items[i];
            for &(obj_b, row_b) in &items[i + 1..] {
                if pile_items_overlap(obj_a, row_a, obj_b, row_b) {
                    record_pile_overlap(&mut brute_report, obj_a, obj_b);
                }
            }
        }

        assert_eq!(
            spatial_report.per_object.len(),
            brute_report.per_object.len()
        );
        for (id, ov) in &brute_report.per_object {
            let mut expected: Vec<(u64, u16)> = ov
                .issues
                .iter()
                .map(|i| match &i.kind {
                    ValidationIssueKind::PileLimitOverlap {
                        other_id,
                        other_catalog_id,
                    } => (other_id.0.get(), *other_catalog_id),
                    other => panic!("unexpected issue {other:?}"),
                })
                .collect();
            expected.sort_unstable();
            let mut actual: Vec<(u64, u16)> = spatial_report
                .issues_for(*id)
                .iter()
                .map(|i| match &i.kind {
                    ValidationIssueKind::PileLimitOverlap {
                        other_id,
                        other_catalog_id,
                    } => (other_id.0.get(), *other_catalog_id),
                    other => panic!("unexpected issue {other:?}"),
                })
                .collect();
            actual.sort_unstable();
            assert_eq!(actual, expected, "mismatch for object {id:?}");
        }
    }
}
