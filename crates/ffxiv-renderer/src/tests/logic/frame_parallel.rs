use std::sync::atomic::{AtomicUsize, Ordering};

use crate::renderer::frame_parallel::{frame_thread_count, par_for_each_mut};

fn mix(x: u64) -> u64 {
    x.wrapping_mul(0x9E37_79B9) ^ 7
}

/// Applies `mix` in place to `data` split into `parts` chunks on `threads` threads.
fn mix_in_parts(data: &mut [u64], parts: usize, threads: usize) {
    let chunk = data.len().div_ceil(parts.max(1)).max(1);
    let mut items: Vec<&mut [u64]> = data.chunks_mut(chunk).collect();
    par_for_each_mut(&mut items, threads, |part| {
        for x in part.iter_mut() {
            *x = mix(*x);
        }
    });
}

#[test]
fn parallel_for_each_matches_serial_in_place_updates() {
    let input: Vec<u64> = (0..10_017).collect();
    let expected: Vec<u64> = input.iter().map(|&x| mix(x)).collect();
    for (parts, threads) in [(1, 8), (32, 1), (32, 2), (32, frame_thread_count()), (7, 8)] {
        let mut data = input.clone();
        mix_in_parts(&mut data, parts, threads);
        assert_eq!(data, expected, "parts={parts} threads={threads}");
    }
    par_for_each_mut(&mut [] as &mut [u64], 8, |_| unreachable!());
}

#[test]
fn every_item_is_visited_exactly_once() {
    let calls = AtomicUsize::new(0);
    let mut items: Vec<u32> = (0..257).collect();
    par_for_each_mut(&mut items, 8, |x| {
        calls.fetch_add(1, Ordering::Relaxed);
        *x += 1;
    });
    assert_eq!(calls.load(Ordering::Relaxed), 257);
    assert!(items.iter().enumerate().all(|(i, &x)| x as usize == i + 1));
}

#[test]
fn concurrent_callers_take_turns() {
    std::thread::scope(|scope| {
        for seed in 0..4u64 {
            scope.spawn(move || {
                let input: Vec<u64> = (seed..seed + 5_000).collect();
                let expected: Vec<u64> = input.iter().map(|&x| mix(x)).collect();
                for _ in 0..20 {
                    let mut data = input.clone();
                    mix_in_parts(&mut data, 32, 8);
                    assert_eq!(data, expected);
                }
            });
        }
    });
}

#[test]
fn a_panicking_chunk_reaches_the_caller_and_the_pool_keeps_working() {
    let mut items: Vec<u32> = (0..64).collect();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        par_for_each_mut(&mut items, 8, |x| {
            assert!(*x != 40, "chunk panic");
        });
    }));
    assert!(result.is_err());
    par_for_each_mut(&mut items, 8, |x| *x *= 2);
    assert!(items.iter().enumerate().all(|(i, &x)| x as usize == i * 2));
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

#[test]
fn animation_runs_cover_every_instance_without_splitting_a_batch() {
    use crate::renderer::animation::plan_anim_runs;

    let mut insts = Vec::new();
    for bi in 0..50usize {
        for ii in 0..(bi * 7 % 13) {
            insts.push((bi * 3, ii));
        }
    }
    let mut runs = Vec::new();
    for target in [1, 5, 40, 10_000] {
        plan_anim_runs(&insts, target, &mut runs);
        let mut next = 0;
        for run in &runs {
            assert_eq!(run.start, next, "contiguous, target={target}");
            assert!(run.end > run.start, "non-empty, target={target}");
            if run.end < insts.len() {
                assert_ne!(
                    insts[run.end - 1].0,
                    insts[run.end].0,
                    "batch split at {run:?}"
                );
            }
            next = run.end;
        }
        assert_eq!(next, insts.len(), "covers all, target={target}");
    }
    // An unsorted list (after live edits) only ever runs as one run.
    let unsorted = [(9, 0), (2, 1), (9, 1), (4, 0)];
    plan_anim_runs(&unsorted, unsorted.len(), &mut runs);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0], 0..unsorted.len());
    plan_anim_runs(&[], 8, &mut runs);
    assert!(runs.is_empty());
}
