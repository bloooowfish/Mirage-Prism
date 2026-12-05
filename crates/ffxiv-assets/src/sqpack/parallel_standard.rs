//! Parallel block decompression for large SqPack standard files.
//!
//! `physis::SqPackData::read_standard_file` inflates a standard file's 16 KiB blocks one after
//! another. For the largest shader packages (`bg.shpk` is ~86 MiB) that serial inflate dominates
//! startup. This path reads the whole compressed span with one large read, plans every block's
//! source and output range, and inflates disjoint output slices on scoped threads. It mirrors
//! physis' block format exactly; any inconsistency returns an error so the caller can fall back to
//! physis.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use anyhow::{Result, bail, ensure};
use zlib_rs::{InflateConfig, ReturnCode, decompress_slice};

/// Standard files whose decompressed size reaches this go through the parallel path.
pub(crate) const PARALLEL_MIN_FILE_SIZE: u32 = 8 * 1024 * 1024;
/// Upper bound on inflate threads per file (keeps concurrent large reads from oversubscribing).
const MAX_THREADS: usize = 8;

const FILE_TYPE_STANDARD: u32 = 2;
/// `size`, `file_type`, `file_size`, 8 reserved bytes, `num_blocks`.
const FILE_INFO_LEN: u64 = 24;
/// Each block-table entry: `offset: u32`, `compressed_size: u16`, `decompressed_size: u16`.
const BLOCK_ENTRY_LEN: usize = 8;
/// `header_size: u32`, reserved `u32`, `compressed_length: i32`, `decompressed_length: i32`.
const BLOCK_HEADER_LEN: usize = 16;
/// `compressed_length` at or above this marks an uncompressed block (physis `x < 32000`).
const UNCOMPRESSED_MARKER: i32 = 32000;

/// Header fields of a standard file large enough for the parallel path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LargeStandardFile {
    header_size: u32,
    num_blocks: u32,
}

/// One block's compressed source (within the packed span) and decompressed length.
struct BlockPlan {
    src: Range<usize>,
    dst_len: usize,
    compressed: bool,
}

fn le_u32(bytes: &[u8], at: usize) -> u32 {
    let mut word = [0u8; 4];
    word.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(word)
}

fn le_i32(bytes: &[u8], at: usize) -> i32 {
    le_u32(bytes, at).cast_signed()
}

/// Returns the header when the file at `offset` is a standard file of at least `min_size` bytes.
pub(crate) fn peek_large_standard<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    min_size: u32,
) -> std::io::Result<Option<LargeStandardFile>> {
    let mut info = [0u8; FILE_INFO_LEN as usize];
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(&mut info)?;
    let file_type = le_u32(&info, 4);
    let file_size = le_u32(&info, 8);
    if file_type != FILE_TYPE_STANDARD || file_size < min_size {
        return Ok(None);
    }
    Ok(Some(LargeStandardFile {
        header_size: le_u32(&info, 0),
        num_blocks: le_u32(&info, 20),
    }))
}

/// Parses a block header: returns (`compressed`, source length, decompressed length).
fn block_lengths(header: &[u8]) -> Result<(bool, usize, usize)> {
    let x = le_i32(header, 8);
    let y = le_i32(header, 12);
    let Ok(dst_len) = usize::try_from(y) else {
        bail!("negative decompressed block length {y}");
    };
    if x < UNCOMPRESSED_MARKER {
        let Ok(src_len) = usize::try_from(x) else {
            bail!("negative compressed block length {x}");
        };
        Ok((true, src_len, dst_len))
    } else {
        Ok((false, dst_len, dst_len))
    }
}

/// Reads the block table and the compressed span, and plans every block.
fn read_and_plan<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    file: LargeStandardFile,
) -> Result<(Vec<u8>, Vec<BlockPlan>)> {
    ensure!(file.num_blocks > 0, "standard file has no blocks");
    let mut table = vec![0u8; file.num_blocks as usize * BLOCK_ENTRY_LEN];
    reader.seek(SeekFrom::Start(offset + FILE_INFO_LEN))?;
    reader.read_exact(&mut table)?;
    let offsets: Vec<u64> = table
        .chunks_exact(BLOCK_ENTRY_LEN)
        .map(|entry| u64::from(le_u32(entry, 0)))
        .collect();
    let first = offsets[0];
    ensure!(
        offsets.windows(2).all(|w| w[0] < w[1]),
        "standard file block offsets are not ascending"
    );

    let data_start = offset + u64::from(file.header_size);
    let last = *offsets.last().unwrap_or(&first);
    let mut last_header = [0u8; BLOCK_HEADER_LEN];
    reader.seek(SeekFrom::Start(data_start + last))?;
    reader.read_exact(&mut last_header)?;
    let (_, last_src_len, _) = block_lengths(&last_header)?;
    let span_len = usize::try_from(last - first)? + BLOCK_HEADER_LEN + last_src_len;

    let mut packed = vec![0u8; span_len];
    reader.seek(SeekFrom::Start(data_start + first))?;
    reader.read_exact(&mut packed)?;

    let mut plans = Vec::with_capacity(offsets.len());
    for &block_offset in &offsets {
        let rel = usize::try_from(block_offset - first)?;
        let header_end = rel + BLOCK_HEADER_LEN;
        ensure!(
            header_end <= packed.len(),
            "block header past compressed span"
        );
        let (compressed, src_len, dst_len) = block_lengths(&packed[rel..header_end])?;
        let src = header_end..header_end + src_len;
        ensure!(src.end <= packed.len(), "block data past compressed span");
        plans.push(BlockPlan {
            src,
            dst_len,
            compressed,
        });
    }
    Ok((packed, plans))
}

/// Inflates or copies one block into its exact output slice.
fn decode_block(packed: &[u8], plan: &BlockPlan, dst: &mut [u8]) -> Result<()> {
    let src = &packed[plan.src.clone()];
    if !plan.compressed {
        dst.copy_from_slice(src);
        return Ok(());
    }
    let (out, code) = decompress_slice(dst, src, InflateConfig { window_bits: -15 });
    if code != ReturnCode::Ok {
        bail!("inflate failed ({code:?})");
    }
    ensure!(
        out.len() == plan.dst_len,
        "block inflated to {} of {} bytes",
        out.len(),
        plan.dst_len
    );
    Ok(())
}

/// Splits `plans` into up to `groups` contiguous runs of roughly equal output size.
fn group_bounds(plans: &[BlockPlan], groups: usize) -> Vec<usize> {
    let total: usize = plans.iter().map(|p| p.dst_len).sum();
    let target = total.div_ceil(groups.max(1)).max(1);
    let mut bounds = vec![0];
    let mut acc = 0usize;
    for (i, plan) in plans.iter().enumerate() {
        acc += plan.dst_len;
        if acc >= target && i + 1 < plans.len() {
            bounds.push(i + 1);
            acc = 0;
        }
    }
    bounds.push(plans.len());
    bounds
}

fn decode_group(packed: &[u8], plans: &[BlockPlan], mut out: &mut [u8]) -> Result<()> {
    for plan in plans {
        let (dst, rest) = out.split_at_mut(plan.dst_len);
        decode_block(packed, plan, dst)?;
        out = rest;
    }
    Ok(())
}

/// Reads the standard file at `offset` with its blocks inflated across scoped threads.
pub(crate) fn read_standard_parallel<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    file: LargeStandardFile,
) -> Result<Vec<u8>> {
    let (packed, plans) = read_and_plan(reader, offset, file)?;
    let total: usize = plans.iter().map(|p| p.dst_len).sum();
    let mut out = vec![0u8; total];
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_THREADS);
    let bounds = group_bounds(&plans, threads);

    std::thread::scope(|scope| -> Result<()> {
        let mut rest: &mut [u8] = &mut out;
        let mut handles = Vec::with_capacity(bounds.len());
        for pair in bounds.windows(2) {
            let group = &plans[pair[0]..pair[1]];
            let group_len: usize = group.iter().map(|p| p.dst_len).sum();
            let (dst, tail) = rest.split_at_mut(group_len);
            rest = tail;
            let packed = &packed;
            handles.push(scope.spawn(move || decode_group(packed, group, dst)));
        }
        for handle in handles {
            handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        }
        Ok(())
    })?;
    Ok(out)
}
