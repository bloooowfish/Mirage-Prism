//! Parallel parse of large territory LGB files.
//!
//! physis reads the layers of an LGB chunk one after another, which is the largest serial step
//! of an outdoor scene build (about 300 layers and 74k objects in a 7.9 MB file). Each layer is
//! read from its entry in the offset table that follows the chunk header, and every heap pointer
//! is relative to the file start. A copy of the file whose chunk header lists only some of the
//! layers therefore parses into exactly those layers. Large files are split into contiguous runs
//! of similar byte size, each run is parsed from its own patched copy on a scoped thread, and the
//! runs are joined in table order. Anything unexpected falls back to the serial parse, which also
//! reports the real error.

use std::ops::Range;

use physis::layer::Layer;
use physis::lgb::{LayerChunk, Lgb};
use physis::{Platform, ReadableFile};

/// `LGB1` file header: magic, file size, chunk count.
const LGB_HEADER_SIZE: usize = 0x0C;
const CHUNK_MAGIC: &[u8; 4] = b"LGP1";
/// `LGP1` chunk header: magic, size, group id, name, layer offset, layer count.
const CHUNK_HEADER_SIZE: usize = 24;
const CHUNK_SIZE_AT: usize = 4;
const CHUNK_LAYER_COUNT_AT: usize = 20;
/// Smaller files parse faster serially than they copy.
const PARALLEL_MIN_BYTES: usize = 1 << 20;
const PARALLEL_MIN_LAYERS: usize = 16;
const MAX_THREADS: usize = 8;

/// Where the layer offset table of the single chunk sits, and its entries (relative to the
/// table start, as physis reads them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerTable {
    pub count_at: usize,
    pub table_at: usize,
    pub offsets: Vec<i32>,
}

fn le_i32(bytes: &[u8], at: usize) -> Option<i32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(i32::from_le_bytes(raw.try_into().ok()?))
}

/// Finds the chunk header the way physis does (4-byte steps after the file header) and reads its
/// layer offset table. `None` for anything the serial parser would treat specially.
#[must_use]
pub fn locate_layer_table(bytes: &[u8]) -> Option<LayerTable> {
    if bytes.get(..4)? != b"LGB1" || le_i32(bytes, 4)? <= 0 || le_i32(bytes, 8)? <= 0 {
        return None;
    }
    let mut chunk_at = LGB_HEADER_SIZE;
    while bytes.get(chunk_at..chunk_at + 4)? != CHUNK_MAGIC {
        chunk_at += 4;
    }
    if le_i32(bytes, chunk_at + CHUNK_SIZE_AT)? <= 0 {
        return None;
    }
    let count = usize::try_from(le_i32(bytes, chunk_at + CHUNK_LAYER_COUNT_AT)?).ok()?;
    let table_at = chunk_at + CHUNK_HEADER_SIZE;
    let offsets = (0..count)
        .map(|i| le_i32(bytes, table_at + i * 4))
        .collect::<Option<Vec<_>>>()?;
    Some(LayerTable {
        count_at: chunk_at + CHUNK_LAYER_COUNT_AT,
        table_at,
        offsets,
    })
}

/// Splits the layers into up to `groups` contiguous, non-empty index runs of similar byte size.
/// A layer's size is the distance to the next layer start (or the end of the file).
#[must_use]
pub fn plan_layer_groups(offsets: &[i32], data_len: usize, groups: usize) -> Vec<Range<usize>> {
    let mut starts: Vec<i64> = offsets.iter().map(|&o| i64::from(o)).collect();
    starts.sort_unstable();
    starts.dedup();
    let end = i64::try_from(data_len).unwrap_or(i64::MAX);
    let size_of = |start: i64| -> u64 {
        let next = match starts.binary_search(&start) {
            Ok(i) => starts.get(i + 1).copied().unwrap_or(end),
            Err(_) => end,
        };
        u64::try_from(next - start).unwrap_or(0).max(1)
    };
    let sizes: Vec<u64> = offsets.iter().map(|&o| size_of(i64::from(o))).collect();
    let total: u64 = sizes.iter().sum();
    let target = total.div_ceil(groups.max(1) as u64).max(1);
    let mut runs = Vec::new();
    let mut run_start = 0;
    let mut acc = 0u64;
    for (i, size) in sizes.iter().enumerate() {
        acc += size;
        if acc >= target && i + 1 < sizes.len() {
            runs.push(run_start..i + 1);
            run_start = i + 1;
            acc = 0;
        }
    }
    if run_start < sizes.len() {
        runs.push(run_start..sizes.len());
    }
    runs
}

/// Copy of `bytes` whose chunk lists only the layers in `run`, in order.
#[must_use]
pub fn patch_layer_subset(bytes: &[u8], table: &LayerTable, run: Range<usize>) -> Vec<u8> {
    let mut copy = bytes.to_vec();
    let count = i32::try_from(run.len()).expect("layer run fits the i32 layer count");
    copy[table.count_at..table.count_at + 4].copy_from_slice(&count.to_le_bytes());
    for (slot, layer) in run.enumerate() {
        let at = table.table_at + slot * 4;
        copy[at..at + 4].copy_from_slice(&table.offsets[layer].to_le_bytes());
    }
    copy
}

fn parse_run(bytes: &[u8], table: &LayerTable, run: Range<usize>) -> Option<LayerChunk> {
    let expected = run.len();
    let patched = patch_layer_subset(bytes, table, run);
    let chunk = Lgb::from_existing(Platform::Win32, &patched)
        .ok()?
        .chunks
        .into_iter()
        .next()?;
    (chunk.layers.len() == expected).then_some(chunk)
}

/// Parses `bytes` into the same [`Lgb`] as `Lgb::from_existing(Platform::Win32, bytes)`, using
/// up to `threads` threads for large single-chunk files.
pub fn parse_lgb(bytes: &[u8], threads: usize) -> physis::Result<Lgb> {
    if threads > 1
        && bytes.len() >= PARALLEL_MIN_BYTES
        && let Some(lgb) = parse_lgb_parallel(bytes, threads)
    {
        return Ok(lgb);
    }
    Lgb::from_existing(Platform::Win32, bytes)
}

/// Parses a single-chunk LGB on up to `threads` threads; `None` when the file does not have the
/// expected shape, has too few layers to split, or any run fails to parse.
#[must_use]
pub fn parse_lgb_parallel(bytes: &[u8], threads: usize) -> Option<Lgb> {
    let table = locate_layer_table(bytes)?;
    if table.offsets.len() < PARALLEL_MIN_LAYERS {
        return None;
    }
    let runs = plan_layer_groups(
        &table.offsets,
        bytes.len().saturating_sub(table.table_at),
        threads.min(MAX_THREADS),
    );
    let chunks: Vec<Option<LayerChunk>> = std::thread::scope(|scope| {
        let table = &table;
        let handles: Vec<_> = runs
            .into_iter()
            .map(|run| scope.spawn(move || parse_run(bytes, table, run)))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let mut chunks = chunks.into_iter().collect::<Option<Vec<_>>>()?.into_iter();
    let first = chunks.next()?;
    let mut layers: Vec<Layer> = Vec::with_capacity(table.offsets.len());
    let (layer_group_id, name) = (first.layer_group_id, first.name);
    layers.extend(first.layers);
    for chunk in chunks {
        layers.extend(chunk.layers);
    }
    Some(Lgb {
        chunks: vec![LayerChunk {
            layer_group_id,
            name,
            layers,
        }],
    })
}

/// Thread count for [`parse_lgb`] on this machine.
#[must_use]
pub fn lgb_parse_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_THREADS)
}
