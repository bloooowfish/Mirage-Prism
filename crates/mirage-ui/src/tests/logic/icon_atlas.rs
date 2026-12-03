use crate::ui::icon_atlas::{
    ATLAS_H, ATLAS_W, CAPACITY, CELL_STRIDE, COLS, ICON_ATLAS_USER_ID, ICON_SIZE, IconAtlasCache,
    IconUploadOp, ROWS,
};

#[test]
fn atlas_geometry_and_half_texel_uv_insets_prevent_bleeding() {
    assert_eq!(ATLAS_W, 4096);
    assert_eq!(ATLAS_H, 2048);
    assert_eq!(ICON_SIZE, 80);
    assert_eq!(CELL_STRIDE, 82);
    assert_eq!(COLS, 49);
    assert_eq!(ROWS, 24);
    assert_eq!(CAPACITY, 1176);
    assert_eq!(ICON_ATLAS_USER_ID, 1);

    let first_px = IconAtlasCache::slot_origin_px(0);
    assert_eq!(first_px, [1, 1]);
    let second_px = IconAtlasCache::slot_origin_px(1);
    assert_eq!(second_px, [83, 1]);
    let next_row_px = IconAtlasCache::slot_origin_px(COLS as u16);
    assert_eq!(next_row_px, [1, 83]);

    for slot in 0..CAPACITY as u16 {
        let [x, y] = IconAtlasCache::slot_origin_px(slot);
        assert!(x >= 1 && x + ICON_SIZE < ATLAS_W);
        assert!(y >= 1 && y + ICON_SIZE < ATLAS_H);

        let uv = IconAtlasCache::slot_uv(slot);
        let expected_u0 = (x as f32 + 0.5) / ATLAS_W as f32;
        let expected_v0 = (y as f32 + 0.5) / ATLAS_H as f32;
        let expected_u1 = ((x + ICON_SIZE) as f32 - 0.5) / ATLAS_W as f32;
        let expected_v1 = ((y + ICON_SIZE) as f32 - 0.5) / ATLAS_H as f32;
        assert!((uv.min.x - expected_u0).abs() < 1e-6);
        assert!((uv.min.y - expected_v0).abs() < 1e-6);
        assert!((uv.max.x - expected_u1).abs() < 1e-6);
        assert!((uv.max.y - expected_v1).abs() < 1e-6);
    }

    // Neighbor cells have strictly separated UVs with a 2px gutter + half-texel inset.
    let uv0 = IconAtlasCache::slot_uv(0);
    let uv1 = IconAtlasCache::slot_uv(1);
    let uv_row = IconAtlasCache::slot_uv(COLS as u16);
    assert!(uv0.max.x < uv1.min.x);
    assert!(uv0.max.y < uv_row.min.y);
}

#[test]
fn lifo_visible_first_planning_reprioritizes_and_deduplicates() {
    let mut cache = IconAtlasCache::default();
    assert_eq!(cache.resident_count(), 0);
    assert_eq!(cache.pending_count(), 0);

    for id in [10, 20, 30, 40, 50] {
        assert!(cache.request_uv(id, 1).is_none());
    }
    // Re-requesting 20 bumps it to the top of the visible-first LIFO stack.
    assert!(cache.request_uv(20, 2).is_none());
    assert_eq!(cache.pending_count(), 5);

    let batch1 = cache.plan_uploads(3);
    assert_eq!(
        batch1,
        vec![
            IconUploadOp {
                icon_id: 20,
                dst_px: IconAtlasCache::slot_origin_px(0),
                slot: 0,
            },
            IconUploadOp {
                icon_id: 50,
                dst_px: IconAtlasCache::slot_origin_px(1),
                slot: 1,
            },
            IconUploadOp {
                icon_id: 40,
                dst_px: IconAtlasCache::slot_origin_px(2),
                slot: 2,
            },
        ]
    );

    // Re-requesting an in-flight icon does not re-enqueue it.
    assert!(cache.request_uv(20, 3).is_none());
    assert_eq!(cache.pending_count(), 2);

    for op in &batch1 {
        assert_eq!(op.dst_px, IconAtlasCache::slot_origin_px(op.slot));
        cache.mark_uploaded(op.icon_id, op.slot, 3);
    }
    assert_eq!(cache.resident_count(), 3);
    assert_eq!(cache.request_uv(20, 4), Some(IconAtlasCache::slot_uv(0)));

    let batch2 = cache.plan_uploads(6);
    let ids: Vec<u32> = batch2.iter().map(|op| op.icon_id).collect();
    assert_eq!(ids, vec![30, 10]);
    assert_eq!(cache.pending_count(), 0);
}

#[test]
fn lru_eviction_respects_recent_touches_and_same_frame_order() {
    let mut cache = IconAtlasCache::new();

    // Fill all 288 slots at frames 1..=288.
    for idx in 0..CAPACITY {
        let icon_id = (idx + 1) as u32;
        let frame = (idx + 1) as u64;
        assert!(cache.request_uv(icon_id, frame).is_none());
        let ops = cache.plan_uploads(1);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].slot, idx as u16);
        cache.mark_uploaded(ops[0].icon_id, ops[0].slot, frame);
    }
    assert_eq!(cache.resident_count(), CAPACITY);

    // Touch icon 1 so icon 2 becomes the least recently used entry.
    assert_eq!(cache.request_uv(1, 400), Some(IconAtlasCache::slot_uv(0)));

    // Requesting a new icon evicts icon 2 (slot 1), leaving icon 1 intact.
    assert!(cache.request_uv(9001, 401).is_none());
    let ops = cache.plan_uploads(1);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].icon_id, 9001);
    assert_eq!(ops[0].slot, 1);
    cache.mark_uploaded(9001, ops[0].slot, 401);

    assert_eq!(cache.resident_count(), CAPACITY);
    assert!(cache.request_uv(1, 402).is_some());
    assert_eq!(
        cache.request_uv(9001, 402),
        Some(IconAtlasCache::slot_uv(1))
    );
    // Evicted icon 2 is no longer resident and gets queued again.
    assert!(cache.request_uv(2, 402).is_none());
    assert_eq!(cache.pending_count(), 1);

    // Same-frame LRU tie-breaking: touch icons 3 and 4 at the same frame; icon 5 is oldest.
    assert!(cache.request_uv(3, 500).is_some());
    assert!(cache.request_uv(4, 500).is_some());
    let next_ops = cache.plan_uploads(1);
    assert_eq!(next_ops.len(), 1);
    assert_eq!(next_ops[0].icon_id, 2);
    assert_eq!(next_ops[0].slot, 4); // icon 5 lived in slot 4
}

#[test]
fn missing_icons_are_negatively_cached_and_release_reserved_slots() {
    let mut cache = IconAtlasCache::new();
    assert!(!cache.is_missing(404));

    assert!(cache.request_uv(404, 1).is_none());
    let ops = cache.plan_uploads(1);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].slot, 0);

    // Marking the in-flight icon missing releases slot 0 and prevents future re-queuing.
    cache.mark_missing(404);
    assert!(cache.is_missing(404));
    assert_eq!(cache.resident_count(), 0);
    assert_eq!(cache.pending_count(), 0);
    assert!(cache.request_uv(404, 2).is_none());
    assert_eq!(cache.pending_count(), 0);
    assert!(cache.plan_uploads(4).is_empty());

    // Next icon reuses released slot 0.
    assert!(cache.request_uv(200, 3).is_none());
    let reuse = cache.plan_uploads(1);
    assert_eq!(reuse.len(), 1);
    assert_eq!(reuse[0].slot, 0);
    cache.mark_uploaded(200, 0, 3);
    assert_eq!(cache.resident_count(), 1);

    // Out-of-bounds slot upload is ignored safely.
    cache.mark_uploaded(999, CAPACITY as u16, 4);
    assert_eq!(cache.resident_count(), 1);

    // Marking a resident icon missing evicts it cleanly.
    cache.mark_missing(200);
    assert!(cache.is_missing(200));
    assert_eq!(cache.resident_count(), 0);
}
