use std::sync::atomic::{AtomicUsize, Ordering};

use crate::renderer::frame_parallel::{MIN_PARALLEL_ITEMS, frame_thread_count, par_map_into};

fn serial(items: &[u64]) -> Vec<u64> {
    items
        .iter()
        .map(|&x| x.wrapping_mul(0x9E37_79B9) ^ 7)
        .collect()
}

#[test]
fn parallel_map_matches_serial_map_in_order() {
    let items: Vec<u64> = (0..(MIN_PARALLEL_ITEMS as u64 * 3 + 17)).collect();
    let mut out = vec![1234; 5];
    for threads in [1, 2, frame_thread_count(), 8] {
        par_map_into(&items, &mut out, threads, |&x| {
            x.wrapping_mul(0x9E37_79B9) ^ 7
        });
        assert_eq!(out, serial(&items), "threads={threads}");
    }
}

#[test]
fn short_input_and_shrinking_output_are_exact() {
    let mut out = vec![9u64; MIN_PARALLEL_ITEMS * 4];
    let small: Vec<u64> = (0..10).collect();
    par_map_into(&small, &mut out, 8, |&x| x.wrapping_mul(0x9E37_79B9) ^ 7);
    assert_eq!(out, serial(&small));
    let large: Vec<u64> = (0..MIN_PARALLEL_ITEMS as u64 * 2).collect();
    par_map_into(&large, &mut out, 8, |&x| x.wrapping_mul(0x9E37_79B9) ^ 7);
    assert_eq!(out, serial(&large));
    par_map_into(&[], &mut out, 8, |&x: &u64| x);
    assert!(out.is_empty());
}

#[test]
fn every_item_is_mapped_exactly_once() {
    let calls = AtomicUsize::new(0);
    let items: Vec<u32> = (0..MIN_PARALLEL_ITEMS as u32 * 5).collect();
    let mut out = Vec::new();
    par_map_into(&items, &mut out, 8, |&x| {
        calls.fetch_add(1, Ordering::Relaxed);
        x + 1
    });
    assert_eq!(calls.load(Ordering::Relaxed), items.len());
    assert!(out.iter().zip(&items).all(|(&o, &i)| o == i + 1));
}

#[test]
fn concurrent_callers_take_turns() {
    std::thread::scope(|scope| {
        for seed in 0..4u64 {
            scope.spawn(move || {
                let items: Vec<u64> = (seed..seed + MIN_PARALLEL_ITEMS as u64 * 2).collect();
                let mut out = Vec::new();
                for _ in 0..20 {
                    par_map_into(&items, &mut out, 8, |&x| x.wrapping_mul(0x9E37_79B9) ^ 7);
                    assert_eq!(out, serial(&items));
                }
            });
        }
    });
}

#[test]
fn a_panicking_chunk_reaches_the_caller_and_the_pool_keeps_working() {
    let items: Vec<u32> = (0..MIN_PARALLEL_ITEMS as u32 * 2).collect();
    let mut out = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        par_map_into(&items, &mut out, 8, |&x| {
            assert!(x != 3000, "chunk panic");
            x
        });
    }));
    assert!(result.is_err());
    par_map_into(&items, &mut out, 8, |&x| x * 2);
    assert!(out.iter().zip(&items).all(|(&o, &i)| o == i * 2));
}

#[test]
fn chunk_outputs_merge_to_the_serial_result() {
    use crate::renderer::frame_parallel::par_chunks_with;

    let items: Vec<u32> = (0..10_000).collect();
    let keep = |x: u32| x % 7 == 3;
    let expected: Vec<u32> = items.iter().copied().filter(|&x| keep(x)).collect();
    let mut outs: Vec<Vec<u32>> = Vec::new();
    for (threads, min_len) in [(1, 0), (8, 0), (8, 20_000), (3, 100)] {
        let used = par_chunks_with(items.len(), &mut outs, threads, min_len, |range, out| {
            out.clear();
            out.extend(items[range].iter().copied().filter(|&x| keep(x)));
        });
        let merged: Vec<u32> = outs[..used].iter().flatten().copied().collect();
        assert_eq!(merged, expected, "threads={threads} min_len={min_len}");
    }
    assert_eq!(
        par_chunks_with(0, &mut outs, 8, 0, |_, _: &mut Vec<u32>| {}),
        0
    );
}
