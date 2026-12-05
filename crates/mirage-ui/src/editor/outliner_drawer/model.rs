use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::PlacementCategory;
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};
use mirage_housing::editor::EditorSession;
use mirage_housing::editor::document::{ObjectGroup, PlacedObject, group_subtree_ids};
use mirage_housing::editor::selection::SelectionState;
use mirage_housing::editor::validation::{ValidationReport, ValidationSeverity};

use super::super::{
    EditorUiContext, EditorUiState, OutlinerDrawerState, OutlinerFilter, OutlinerSort,
    matches_folded_query,
};

/// Inputs the visible outliner rows were built from. Strings are compared borrowed first
/// ([`OutlinerCacheKey::matches`]), so a cache hit allocates nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutlinerCacheKey {
    pub doc_id: String,
    pub search: String,
    pub scalars: OutlinerKeyScalars,
}

/// The fixed-size part of [`OutlinerCacheKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutlinerKeyScalars {
    pub revision: u64,
    pub scope: ZoneScope,
    pub filter: OutlinerFilter,
    pub sort: OutlinerSort,
    pub groups_collapsed_hash: u64,
    pub objects_len: usize,
    pub groups_len: usize,
    pub validation_sig: u64,
    pub catalog_sig: Option<(ExhLang, usize)>,
}

impl OutlinerCacheKey {
    fn matches(&self, doc_id: &str, search: &str, scalars: &OutlinerKeyScalars) -> bool {
        self.scalars == *scalars && self.doc_id == doc_id && self.search == search
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutlinerRowAnchor {
    Group(GroupId),
    Object(ObjectId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OutlinerRow {
    Group {
        group_idx: usize,
        member_ids: Vec<ObjectId>,
        total_members: usize,
        all_hidden: bool,
    },
    Object {
        obj_idx: usize,
        indented: bool,
    },
}

pub(crate) struct GroupRowMeta<'a> {
    pub group: &'a ObjectGroup,
    pub member_ids: &'a [ObjectId],
    pub total_members: usize,
    pub all_hidden: bool,
}

pub(crate) struct OutlinerRangeCtx<'a> {
    pub rows: &'a [OutlinerRow],
    pub objects: &'a [PlacedObject],
    pub groups: &'a [ObjectGroup],
    pub row_idx: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowActionTarget {
    pub batch_count: Option<usize>,
    pub target_ids: Vec<ObjectId>,
    pub deletable_count: usize,
    pub can_delete: bool,
}

#[cfg(test)]
pub(crate) fn compute_row_action_target(
    obj: &PlacedObject,
    group_locked: bool,
    session: &EditorSession,
    scope: ZoneScope,
) -> RowActionTarget {
    compute_row_action_target_with(obj, group_locked, session, || {
        session
            .selection
            .partition_editable(&session.document, scope)
            .0
            .len()
    })
}

/// [`compute_row_action_target`] with the editable-selection count supplied by the caller (the
/// outliner passes its per-selection cache; it is only asked for multi-selection rows).
pub(crate) fn compute_row_action_target_with(
    obj: &PlacedObject,
    group_locked: bool,
    session: &EditorSession,
    editable_count: impl FnOnce() -> usize,
) -> RowActionTarget {
    if session.selection.contains(obj.id) && session.selection.len() >= 2 {
        let editable = editable_count();
        RowActionTarget {
            batch_count: Some(session.selection.len()),
            target_ids: session.selection.ordered_ids().to_vec(),
            deletable_count: editable,
            can_delete: editable > 0,
        }
    } else {
        let can_delete = !obj.locked && !group_locked;
        RowActionTarget {
            batch_count: None,
            target_ids: vec![obj.id],
            deletable_count: usize::from(can_delete),
            can_delete,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OutlinerFilterCounts {
    pub(super) total: usize,
    pub(super) hidden: usize,
    pub(super) locked: usize,
    pub(super) err_objs: usize,
}

pub(super) fn collect_filter_counts(
    objects: &[PlacedObject],
    validation: Option<&ValidationReport>,
) -> OutlinerFilterCounts {
    let mut hidden = 0usize;
    let mut locked = 0usize;
    for obj in objects {
        if obj.hidden {
            hidden += 1;
        }
        if obj.locked {
            locked += 1;
        }
    }
    let err_objs = validation.map_or(0, |v| v.error_object_count);
    OutlinerFilterCounts {
        total: objects.len(),
        hidden,
        locked,
        err_objs,
    }
}

pub(crate) fn compute_centered_scroll_offset(
    row_idx: usize,
    row_count: usize,
    row_h: f32,
    row_spacing_y: f32,
    viewport_h: f32,
) -> f32 {
    if row_count == 0 || row_idx >= row_count || !viewport_h.is_finite() || viewport_h <= 0.0 {
        return 0.0;
    }
    let stride = row_h + row_spacing_y;
    let total_h = (row_count as f32 * stride - row_spacing_y).max(0.0);
    let max_offset = (total_h - viewport_h).max(0.0);
    let row_center = row_idx as f32 * stride + row_h * 0.5;
    (row_center - viewport_h * 0.5).clamp(0.0, max_offset)
}

fn find_row_idx_for_object(
    rows: &[OutlinerRow],
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    target: ObjectId,
) -> Option<usize> {
    if let Some(idx) = rows.iter().position(|row| {
        matches!(
            row,
            OutlinerRow::Object { obj_idx, .. } if objects[*obj_idx].id == target
        )
    }) {
        return Some(idx);
    }
    let target_gid = objects
        .iter()
        .find(|obj| obj.id == target)
        .and_then(|obj| obj.group_id)?;
    rows.iter().position(|row| {
        matches!(
            row,
            OutlinerRow::Group { group_idx, .. }
                if group_subtree_ids(groups, groups[*group_idx].id).contains(&target_gid)
        )
    })
}

pub(crate) fn find_selected_row_idx(
    rows: &[OutlinerRow],
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    selection: &SelectionState,
) -> Option<usize> {
    if let Some(primary) = selection.primary()
        && let Some(idx) = find_row_idx_for_object(rows, objects, groups, primary)
    {
        return Some(idx);
    }
    selection
        .ordered_ids()
        .iter()
        .find_map(|&id| find_row_idx_for_object(rows, objects, groups, id))
}

fn hash_groups_collapsed(groups: &[ObjectGroup]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for g in groups {
        g.id.0.get().hash(&mut hasher);
        g.collapsed.hash(&mut hasher);
    }
    hasher.finish()
}

fn compute_validation_sig(validation: Option<&ValidationReport>) -> u64 {
    let Some(report) = validation else {
        return 0;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut hasher);
    report.error_object_count.hash(&mut hasher);
    report.total_errors.hash(&mut hasher);
    report.per_object.len().hash(&mut hasher);
    let mut order_independent = 0u64;
    for (id, val) in &report.per_object {
        let entry_mix = id.0.get().wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (val.worst as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        order_independent ^= entry_mix;
    }
    order_independent.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn refresh_visible_rows_cache(
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
) {
    let doc_id = data.session.document.meta.id.as_str();
    let scalars = OutlinerKeyScalars {
        revision: data.session.history.current_revision(),
        scope,
        filter: state.outliner.filter,
        sort: state.outliner.sort,
        groups_collapsed_hash: hash_groups_collapsed(groups),
        objects_len: objects.len(),
        groups_len: groups.len(),
        validation_sig: compute_validation_sig(data.validation),
        catalog_sig: data.catalog.map(|c| (c.active_lang, c.furniture.len())),
    };
    let live_height_gesture = data.session.history.gesture_active()
        && matches!(
            state.outliner.sort,
            OutlinerSort::HeightDesc | OutlinerSort::HeightAsc
        );
    if !live_height_gesture
        && state
            .outliner
            .cached_key
            .as_ref()
            .is_some_and(|k| k.matches(doc_id, &state.outliner.search, &scalars))
    {
        return;
    }
    state.outliner.cached_rows = build_outliner_rows(
        &state.outliner,
        objects,
        groups,
        scope,
        data.catalog,
        data.validation,
    );
    state.outliner.cached_key = (!live_height_gesture).then(|| OutlinerCacheKey {
        doc_id: doc_id.to_owned(),
        search: state.outliner.search.clone(),
        scalars,
    });
}

pub(crate) fn build_outliner_rows(
    outliner: &OutlinerDrawerState,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    validation: Option<&ValidationReport>,
) -> Vec<OutlinerRow> {
    let query = fold_text(&outliner.search);
    let mut by_group: HashMap<GroupId, Vec<usize>> = HashMap::new();
    let mut ungrouped: Vec<usize> = Vec::new();

    for (idx, obj) in objects.iter().enumerate() {
        if !passes_object_filter(obj, outliner.filter, &query, catalog, scope, validation) {
            continue;
        }
        if let Some(gid) = obj.group_id
            && groups.iter().any(|g| g.id == gid)
        {
            by_group.entry(gid).or_default().push(idx);
        } else {
            ungrouped.push(idx);
        }
    }

    let mut rows = Vec::with_capacity(groups.len() + objects.len());
    for (g_idx, group) in groups.iter().enumerate() {
        let mut matched = by_group.remove(&group.id).unwrap_or_default();
        sort_object_indices(&mut matched, objects, scope, catalog, outliner.sort);
        let group_matches = query.is_empty() || fold_text(&group.name).contains(&query);
        if matched.is_empty() && (!group_matches || outliner.filter != OutlinerFilter::All) {
            continue;
        }
        let subtree_ids = group_subtree_ids(groups, group.id);
        let mut total_members = 0usize;
        let mut visible_members: Vec<ObjectId> = Vec::new();
        for o in objects {
            if o.group_id.is_some_and(|gid| subtree_ids.contains(&gid)) {
                total_members += 1;
                if !o.hidden {
                    visible_members.push(o.id);
                }
            }
        }
        let all_hidden = if total_members > 0 {
            visible_members.is_empty()
        } else {
            group.hidden
        };
        rows.push(OutlinerRow::Group {
            group_idx: g_idx,
            member_ids: visible_members,
            total_members,
            all_hidden,
        });
        if !group.collapsed || !query.is_empty() || outliner.filter == OutlinerFilter::Issues {
            for obj_idx in matched {
                rows.push(OutlinerRow::Object {
                    obj_idx,
                    indented: true,
                });
            }
        }
    }

    sort_object_indices(&mut ungrouped, objects, scope, catalog, outliner.sort);
    for obj_idx in ungrouped {
        rows.push(OutlinerRow::Object {
            obj_idx,
            indented: false,
        });
    }
    rows
}

fn placement_category_rank(category: Option<PlacementCategory>) -> u8 {
    match category {
        Some(PlacementCategory::Floor) => 0,
        Some(PlacementCategory::Table) => 1,
        Some(PlacementCategory::Tabletop) => 2,
        Some(PlacementCategory::WallMounted) => 3,
        Some(PlacementCategory::Rug) => 4,
        Some(PlacementCategory::OutdoorFurnishing) => 5,
        None => 6,
    }
}

fn sort_object_indices(
    indices: &mut [usize],
    objects: &[PlacedObject],
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
    sort: OutlinerSort,
) {
    sort_object_indices_with(
        indices,
        objects,
        sort,
        |obj| {
            catalog
                .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
                .map_or(u16::MAX, |e| e.sort_key)
        },
        |obj| {
            catalog
                .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
                .map(|e| e.category)
        },
    );
}

pub(crate) fn sort_object_indices_with(
    indices: &mut [usize],
    objects: &[PlacedObject],
    sort: OutlinerSort,
    sort_key_of: impl Fn(&PlacedObject) -> u16,
    category_of: impl Fn(&PlacedObject) -> Option<PlacementCategory>,
) {
    match sort {
        OutlinerSort::PlacementOrder => {}
        OutlinerSort::Kind => {
            indices.sort_by_cached_key(|&idx| {
                let obj = &objects[idx];
                (sort_key_of(obj), obj.catalog_id, obj.id.0.get())
            });
        }
        OutlinerSort::Category => {
            indices.sort_by_cached_key(|&idx| {
                let obj = &objects[idx];
                (
                    placement_category_rank(category_of(obj)),
                    sort_key_of(obj),
                    obj.catalog_id,
                    obj.id.0.get(),
                )
            });
        }
        OutlinerSort::HeightDesc => {
            indices.sort_by(|&a, &b| {
                let oa = &objects[a];
                let ob = &objects[b];
                ob.transform.pos[1]
                    .total_cmp(&oa.transform.pos[1])
                    .then_with(|| oa.id.0.get().cmp(&ob.id.0.get()))
            });
        }
        OutlinerSort::HeightAsc => {
            indices.sort_by(|&a, &b| {
                let oa = &objects[a];
                let ob = &objects[b];
                oa.transform.pos[1]
                    .total_cmp(&ob.transform.pos[1])
                    .then_with(|| oa.id.0.get().cmp(&ob.id.0.get()))
            });
        }
    }
}

fn passes_object_filter(
    obj: &PlacedObject,
    filter: OutlinerFilter,
    query: &str,
    catalog: Option<&HousingCatalog>,
    scope: ZoneScope,
    validation: Option<&ValidationReport>,
) -> bool {
    let state_ok = match filter {
        OutlinerFilter::All => true,
        OutlinerFilter::Hidden => obj.hidden,
        OutlinerFilter::Locked => obj.locked,
        OutlinerFilter::Issues => {
            validation.is_some_and(|v| v.severity_for(obj.id) != ValidationSeverity::Ok)
        }
    };
    if !state_ok {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let label_folded = fold_text(&obj.label);
    if !label_folded.is_empty() && label_folded.contains(query) {
        return true;
    }
    let id_text = obj.catalog_id.to_string();
    if let Some(entry) = catalog.and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id)) {
        return matches_folded_query(
            &entry.name_folded,
            &entry.alias_folded,
            &entry.chosung,
            &id_text,
            query,
        );
    }
    id_text.contains(query)
}

fn find_anchor_row_idx(ctx: &OutlinerRangeCtx<'_>, anchor: OutlinerRowAnchor) -> Option<usize> {
    match anchor {
        OutlinerRowAnchor::Group(gid) => ctx.rows.iter().position(|row| {
            matches!(
                row,
                OutlinerRow::Group { group_idx, .. } if ctx.groups[*group_idx].id == gid
            )
        }),
        OutlinerRowAnchor::Object(oid) => ctx
            .rows
            .iter()
            .position(|row| {
                matches!(
                    row,
                    OutlinerRow::Object { obj_idx, .. } if ctx.objects[*obj_idx].id == oid
                )
            })
            .or_else(|| {
                ctx.rows.iter().position(|row| {
                    matches!(
                        row,
                        OutlinerRow::Group { member_ids, .. } if member_ids.contains(&oid)
                    )
                })
            }),
    }
}

pub(super) fn collect_outliner_range_ids(
    ctx: &OutlinerRangeCtx<'_>,
    anchor: OutlinerRowAnchor,
) -> Option<Vec<ObjectId>> {
    let a = find_anchor_row_idx(ctx, anchor)?;
    let b = ctx.row_idx;
    if b >= ctx.rows.len() {
        return None;
    }
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in &ctx.rows[lo..=hi] {
        match row {
            OutlinerRow::Group { member_ids, .. } => {
                for &id in member_ids {
                    if seen.insert(id) {
                        out.push(id);
                    }
                }
            }
            OutlinerRow::Object { obj_idx, .. } => {
                let id = ctx.objects[*obj_idx].id;
                if seen.insert(id) {
                    out.push(id);
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
