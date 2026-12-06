use physis::layer::{Layer, LayerHeader};
use physis::lgb::{LayerChunk, Lgb};
use physis::string_heap::HeapString;
use physis::{Platform, ReadableFile, WritableFile};

use crate::scene::territory_lgb::{
    locate_layer_table, parse_lgb, parse_lgb_parallel, patch_layer_subset, plan_layer_groups,
};

fn synthetic_lgb(layer_count: u32) -> Vec<u8> {
    let layers = (0..layer_count)
        .map(|i| Layer {
            header: LayerHeader {
                layer_id: 1000 + i,
                // Uneven name lengths give the layers uneven byte sizes.
                name: HeapString {
                    value: format!("Layer_{i}_{}", "x".repeat((i as usize * 7) % 23)),
                },
                festival_id: (i % 5) as u16,
                ..LayerHeader::default()
            },
            objects: Vec::new(),
        })
        .collect();
    Lgb {
        chunks: vec![LayerChunk {
            layer_group_id: 42,
            name: "Synthetic".to_string(),
            layers,
        }],
    }
    .write_to_buffer(Platform::Win32)
    .expect("write synthetic LGB")
}

fn assert_runs_cover(runs: &[std::ops::Range<usize>], len: usize, groups: usize) {
    assert!(runs.len() <= groups.max(1));
    let mut next = 0;
    for run in runs {
        assert_eq!(run.start, next, "runs are contiguous");
        assert!(!run.is_empty(), "runs are non-empty");
        next = run.end;
    }
    assert_eq!(next, len, "runs cover every layer");
}

#[test]
fn lgb_layer_groups_cover_every_layer_in_order() {
    assert!(plan_layer_groups(&[], 100, 4).is_empty());
    let sorted: Vec<i32> = (0..40).map(|i| i * 100).collect();
    for groups in [1, 2, 3, 8, 64] {
        assert_runs_cover(&plan_layer_groups(&sorted, 4000, groups), 40, groups);
    }
    // Unsorted, duplicated and out-of-range offsets still produce a valid split.
    let messy = [500, 0, 500, 9000, 120, -4, 300, 300];
    for groups in [1, 3, 8] {
        assert_runs_cover(
            &plan_layer_groups(&messy, 1000, groups),
            messy.len(),
            groups,
        );
    }
}

#[test]
fn lgb_layer_groups_balance_by_byte_size() {
    // One huge layer then many small ones: the huge one gets a run of its own.
    let mut offsets = vec![0];
    offsets.extend((0..30).map(|i| 10_000 + i * 10));
    let runs = plan_layer_groups(&offsets, 10_300, 4);
    assert_eq!(runs[0], 0..1);
    assert_runs_cover(&runs, offsets.len(), 4);
}

#[test]
fn lgb_patched_subset_parses_into_those_layers() {
    let bytes = synthetic_lgb(24);
    let full = Lgb::from_existing(Platform::Win32, &bytes).expect("serial parse");
    let table = locate_layer_table(&bytes).expect("layer table");
    assert_eq!(table.offsets.len(), 24);
    let patched = patch_layer_subset(&bytes, &table, 5..9);
    let subset = Lgb::from_existing(Platform::Win32, &patched).expect("subset parse");
    assert_eq!(subset.chunks[0].layers, full.chunks[0].layers[5..9]);
}

#[test]
fn lgb_parallel_parse_matches_serial_parse() {
    let bytes = synthetic_lgb(40);
    let serial = Lgb::from_existing(Platform::Win32, &bytes).expect("serial parse");
    for threads in [2, 3, 8] {
        let parallel = parse_lgb_parallel(&bytes, threads).expect("parallel parse");
        assert_eq!(parallel.chunks.len(), 1);
        let (a, b) = (&parallel.chunks[0], &serial.chunks[0]);
        assert_eq!(a.layer_group_id, b.layer_group_id);
        assert_eq!(a.name, b.name);
        assert_eq!(a.layers, b.layers);
    }
    // Small files and few layers take the serial path with the same result.
    let small = synthetic_lgb(3);
    assert!(parse_lgb_parallel(&small, 4).is_none());
    let parsed = parse_lgb(&small, 4).expect("parse");
    let serial = Lgb::from_existing(Platform::Win32, &small).expect("serial parse");
    assert_eq!(parsed.chunks[0].layers, serial.chunks[0].layers);
}

#[test]
fn lgb_parallel_parse_rejects_malformed_files() {
    assert!(locate_layer_table(b"").is_none());
    assert!(locate_layer_table(b"LGB1\x00\x00\x00\x00\x01\x00\x00\x00").is_none());
    let mut bytes = synthetic_lgb(20);
    let table = locate_layer_table(&bytes).expect("layer table");
    // A layer count past the end of the file has no table to read.
    bytes[table.count_at..table.count_at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(locate_layer_table(&bytes).is_none());
    assert!(parse_lgb(&bytes, 4).is_err());
}
