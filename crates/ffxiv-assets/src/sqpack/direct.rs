//! Direct SqPack file readers for standard, texture and model entries.
//!
//! physis reads a file 16 KiB block at a time: per block it allocates the compressed input, a
//! zero-filled output, copies the inflated slice into a third vector and appends it to the result,
//! seeking back to the block-size table between texture blocks. These readers mirror physis' Win32
//! layout but read the header and the whole compressed span with one read each, size the output
//! exactly from the block headers, and inflate every block in place into its output slice (on
//! scoped threads once the output reaches [`PARALLEL_MIN_OUTPUT`]).
//!
//! Models are returned with LOD0 geometry only: the stack/runtime sections and LOD0 vertex/index
//! data are byte-identical to physis' output, while LOD1/LOD2 are skipped and their header offsets
//! and sizes stay zero. Every consumer in this workspace parses LOD0 only (`RawMdl`).
//!
//! Any inconsistency returns an error so the caller can fall back to physis.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use anyhow::{Result, bail, ensure};
use zlib_rs::{InflateConfig, ReturnCode, decompress_slice};

/// Outputs at least this large inflate their blocks on scoped threads.
pub(crate) const PARALLEL_MIN_OUTPUT: usize = 8 * 1024 * 1024;
/// Upper bound on inflate threads per file (keeps concurrent large reads from oversubscribing).
const MAX_THREADS: usize = 8;

const FILE_TYPE_STANDARD: u32 = 2;
const FILE_TYPE_MODEL: u32 = 3;
const FILE_TYPE_TEXTURE: u32 = 4;
/// `size`, `file_type`, `file_size` and the type-specific block that follows.
const FILE_INFO_PREFIX: usize = 12;
/// Standard/texture: 8 reserved bytes, then `num_blocks: u32` at 20.
const NUM_BLOCKS_AT: usize = 20;
const STANDARD_ENTRY_LEN: usize = 8;
const TEXTURE_LOD_LEN: usize = 20;
/// Model file info is fixed-size up to its `u16` block-size table.
const MODEL_INFO_LEN: usize = 208;
/// Size of the `ModelFileHeader` physis writes at the start of a model's output.
pub(crate) const MODEL_HEADER_LEN: usize = 0x44;
/// `header_size: u32`, reserved `u32`, `compressed_length: i32`, `decompressed_length: i32`.
const BLOCK_HEADER_LEN: usize = 16;
/// `compressed_length` at or above this marks an uncompressed block (physis `x < 32000`).
const UNCOMPRESSED_MARKER: i32 = 32000;

/// What the direct readers return for model entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelLods {
    /// Byte-identical to physis (all three LODs).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "full-LOD reads back the physis equivalence tests")
    )]
    All,
    /// Stack, runtime and LOD0 only (see module docs).
    Lod0,
}

/// One block's compressed source (within the packed span) and decompressed length.
struct BlockPlan {
    src: Range<usize>,
    dst_len: usize,
    compressed: bool,
}

fn le_u16(bytes: &[u8], at: usize) -> Result<u16> {
    let Some(word) = bytes.get(at..at + 2) else {
        bail!("SqPack header truncated at {at}");
    };
    Ok(u16::from_le_bytes([word[0], word[1]]))
}

fn le_u32(bytes: &[u8], at: usize) -> Result<u32> {
    let Some(word) = bytes.get(at..at + 4) else {
        bail!("SqPack header truncated at {at}");
    };
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

fn le_i32(bytes: &[u8], at: usize) -> Result<i32> {
    le_u32(bytes, at).map(u32::cast_signed)
}

/// Parses a block header: returns (`compressed`, source length, decompressed length).
fn block_lengths(header: &[u8]) -> Result<(bool, usize, usize)> {
    let x = le_i32(header, 8)?;
    let y = le_i32(header, 12)?;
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

/// The compressed span of one file: block headers and data plus an optional raw prefix.
struct Packed {
    bytes: Vec<u8>,
    prefix: Range<usize>,
    blocks: Vec<BlockPlan>,
}

impl Packed {
    fn output_len(&self) -> usize {
        self.prefix.len() + self.blocks.iter().map(|b| b.dst_len).sum::<usize>()
    }
}

/// Reads `[base + min_start, block end)` once and plans every block. `starts` are relative to
/// `base` in output order; `prefix_len` raw bytes at `base` are copied ahead of the blocks.
fn read_span<R: Read + Seek>(
    reader: &mut R,
    base: u64,
    starts: &[u64],
    prefix_len: usize,
) -> Result<Packed> {
    let span_start = starts.iter().copied().min().unwrap_or(0);
    let span_start = if prefix_len > 0 { 0 } else { span_start };
    let mut span_end = span_start + prefix_len as u64;
    if let Some(&last) = starts.iter().max() {
        let mut header = [0u8; BLOCK_HEADER_LEN];
        reader.seek(SeekFrom::Start(base + last))?;
        reader.read_exact(&mut header)?;
        let (_, src_len, _) = block_lengths(&header)?;
        span_end = span_end.max(last + (BLOCK_HEADER_LEN + src_len) as u64);
    }
    let mut bytes = vec![0u8; usize::try_from(span_end - span_start)?];
    reader.seek(SeekFrom::Start(base + span_start))?;
    reader.read_exact(&mut bytes)?;

    let mut blocks = Vec::with_capacity(starts.len());
    for &start in starts {
        let rel = usize::try_from(start - span_start)?;
        let header_end = rel + BLOCK_HEADER_LEN;
        ensure!(
            header_end <= bytes.len(),
            "block header past compressed span"
        );
        let (compressed, src_len, dst_len) = block_lengths(&bytes[rel..header_end])?;
        let src = header_end..header_end + src_len;
        ensure!(src.end <= bytes.len(), "block data past compressed span");
        blocks.push(BlockPlan {
            src,
            dst_len,
            compressed,
        });
    }
    Ok(Packed {
        bytes,
        prefix: 0..prefix_len,
        blocks,
    })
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

fn decode_group(packed: &[u8], plans: &[BlockPlan], mut out: &mut [u8]) -> Result<()> {
    for plan in plans {
        let (dst, rest) = out.split_at_mut(plan.dst_len);
        decode_block(packed, plan, dst)?;
        out = rest;
    }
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

/// Decodes all blocks into `out` (exactly their total length), in parallel for large outputs.
fn decode_blocks(packed: &[u8], plans: &[BlockPlan], out: &mut [u8]) -> Result<()> {
    if out.len() < PARALLEL_MIN_OUTPUT {
        return decode_group(packed, plans, out);
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_THREADS);
    let bounds = group_bounds(plans, threads);
    std::thread::scope(|scope| -> Result<()> {
        let mut rest: &mut [u8] = out;
        let mut handles = Vec::with_capacity(bounds.len());
        for pair in bounds.windows(2) {
            let group = &plans[pair[0]..pair[1]];
            let group_len: usize = group.iter().map(|p| p.dst_len).sum();
            let (dst, tail) = rest.split_at_mut(group_len);
            rest = tail;
            handles.push(scope.spawn(move || decode_group(packed, group, dst)));
        }
        for handle in handles {
            handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        }
        Ok(())
    })
}

/// Copies the raw prefix and decodes every block into one exactly sized buffer, leaving
/// `lead` zero bytes in front (the model header slot).
fn assemble(packed: &Packed, lead: usize) -> Result<Vec<u8>> {
    let mut out = vec![0u8; lead + packed.output_len()];
    let (head, body) = out.split_at_mut(lead + packed.prefix.len());
    head[lead..].copy_from_slice(&packed.bytes[packed.prefix.clone()]);
    decode_blocks(&packed.bytes, &packed.blocks, body)?;
    Ok(out)
}

fn read_header<R: Read + Seek>(reader: &mut R, offset: u64) -> Result<(u32, Vec<u8>)> {
    let mut prefix = [0u8; FILE_INFO_PREFIX];
    reader.seek(SeekFrom::Start(offset))?;
    reader.read_exact(&mut prefix)?;
    let header_size = le_u32(&prefix, 0)? as usize;
    let file_type = le_u32(&prefix, 4)?;
    ensure!(
        header_size >= FILE_INFO_PREFIX,
        "SqPack header size {header_size} too small"
    );
    let mut header = vec![0u8; header_size];
    header[..FILE_INFO_PREFIX].copy_from_slice(&prefix);
    reader.read_exact(&mut header[FILE_INFO_PREFIX..])?;
    Ok((file_type, header))
}

fn read_standard<R: Read + Seek>(reader: &mut R, base: u64, header: &[u8]) -> Result<Vec<u8>> {
    let num_blocks = le_u32(header, NUM_BLOCKS_AT)? as usize;
    ensure!(num_blocks > 0, "standard file has no blocks");
    let table = FILE_INFO_PREFIX + 12;
    let starts = (0..num_blocks)
        .map(|i| le_u32(header, table + i * STANDARD_ENTRY_LEN).map(u64::from))
        .collect::<Result<Vec<_>>>()?;
    let packed = read_span(reader, base, &starts, 0)?;
    assemble(&packed, 0)
}

fn read_texture<R: Read + Seek>(reader: &mut R, base: u64, header: &[u8]) -> Result<Vec<u8>> {
    let num_lods = le_u32(header, NUM_BLOCKS_AT)? as usize;
    ensure!(num_lods > 0, "texture file has no LOD blocks");
    let lods_at = FILE_INFO_PREFIX + 12;
    let mut table_at = lods_at + num_lods * TEXTURE_LOD_LEN;
    let mut starts = Vec::new();
    for lod in 0..num_lods {
        let entry = lods_at + lod * TEXTURE_LOD_LEN;
        let mut running = u64::from(le_u32(header, entry)?);
        for _ in 0..le_u32(header, entry + 16)? {
            starts.push(running);
            let size = le_u16(header, table_at)?.cast_signed();
            ensure!(size >= 0, "negative texture block size {size}");
            running += size.unsigned_abs() as u64;
            table_at += 2;
        }
    }
    // The uncompressed `.tex` header precedes the first LOD when that LOD has data.
    let prefix_len = if le_u32(header, lods_at + 4)? != 0 {
        le_u32(header, lods_at)? as usize
    } else {
        0
    };
    let packed = read_span(reader, base, &starts, prefix_len)?;
    assemble(&packed, 0)
}

/// Offsets into the model file info (`ModelFileBlock`) after the 12-byte prefix.
mod model_info {
    pub(super) const VERSION: usize = 20;
    pub(super) const OFFSET_STACK: usize = 112;
    pub(super) const OFFSET_RUNTIME: usize = 116;
    pub(super) const OFFSET_VERTEX: usize = 120;
    pub(super) const OFFSET_INDEX: usize = 144;
    pub(super) const NUM: usize = 178;
    pub(super) const NUM_STACK: usize = 178;
    pub(super) const NUM_RUNTIME: usize = 180;
    pub(super) const NUM_VERTEX: usize = 182;
    pub(super) const NUM_INDEX: usize = 194;
    /// 11 `u16` block counts: stack, runtime, vertex×3, edge×3, index×3.
    pub(super) const NUM_FIELDS: usize = 11;
    pub(super) const VERTEX_DECL_NUM: usize = 200;
    pub(super) const MATERIAL_NUM: usize = 202;
    pub(super) const NUM_LODS: usize = 204;
    pub(super) const INDEX_STREAMING: usize = 205;
    pub(super) const EDGE_GEOMETRY: usize = 206;
}

/// Model block groups in physis' output order: stack, runtime, then vertex/index per LOD.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelGroup {
    Stack,
    Runtime,
    Vertex(usize),
    Index(usize),
}

fn model_groups(lods: usize) -> Vec<ModelGroup> {
    let mut groups = vec![ModelGroup::Stack, ModelGroup::Runtime];
    for lod in 0..lods {
        groups.push(ModelGroup::Vertex(lod));
        groups.push(ModelGroup::Index(lod));
    }
    groups
}

/// (offset field, count field) of a group inside the model file info.
fn group_fields(group: ModelGroup) -> (usize, usize) {
    use model_info as m;
    match group {
        ModelGroup::Stack => (m::OFFSET_STACK, m::NUM_STACK),
        ModelGroup::Runtime => (m::OFFSET_RUNTIME, m::NUM_RUNTIME),
        ModelGroup::Vertex(lod) => (m::OFFSET_VERTEX + lod * 4, m::NUM_VERTEX + lod * 2),
        ModelGroup::Index(lod) => (m::OFFSET_INDEX + lod * 4, m::NUM_INDEX + lod * 2),
    }
}

/// Writes physis' `ModelFileHeader` for the decoded groups into `out[..MODEL_HEADER_LEN]`.
fn write_model_header(header: &[u8], groups: &[(ModelGroup, usize)], out: &mut [u8]) -> Result<()> {
    use model_info as m;
    let mut sizes = [0u32; 2];
    let (mut v_off, mut i_off, mut v_size, mut i_size) =
        ([0u32; 3], [0u32; 3], [0u32; 3], [0u32; 3]);
    let mut pos = MODEL_HEADER_LEN as u32;
    for &(group, len) in groups {
        let len = u32::try_from(len)?;
        let (offsets, data_sizes, lod) = match group {
            ModelGroup::Stack => {
                sizes[0] = len;
                pos += len;
                continue;
            }
            ModelGroup::Runtime => {
                sizes[1] = len;
                pos += len;
                continue;
            }
            ModelGroup::Vertex(lod) => (&mut v_off, &mut v_size, lod),
            ModelGroup::Index(lod) => (&mut i_off, &mut i_size, lod),
        };
        let (_, count_at) = group_fields(group);
        if le_u16(header, count_at)? != 0 {
            offsets[lod] = if lod == 0 || pos != offsets[lod - 1] {
                pos
            } else {
                0
            };
            data_sizes[lod] = len;
            pos += len;
        }
    }
    let mut w = Vec::with_capacity(MODEL_HEADER_LEN);
    w.extend_from_slice(&le_u32(header, m::VERSION)?.to_le_bytes());
    w.extend_from_slice(&sizes[0].to_le_bytes());
    w.extend_from_slice(&sizes[1].to_le_bytes());
    w.extend_from_slice(&le_u16(header, m::VERTEX_DECL_NUM)?.to_le_bytes());
    w.extend_from_slice(&le_u16(header, m::MATERIAL_NUM)?.to_le_bytes());
    for field in [v_off, i_off, v_size, i_size] {
        for value in field {
            w.extend_from_slice(&value.to_le_bytes());
        }
    }
    let flag = |at: usize| header.get(at).map(|&b| u8::from(b != 0));
    w.push(header.get(m::NUM_LODS).copied().unwrap_or(0));
    w.push(flag(m::INDEX_STREAMING).unwrap_or(0));
    w.push(flag(m::EDGE_GEOMETRY).unwrap_or(0));
    w.push(0);
    ensure!(
        w.len() == MODEL_HEADER_LEN,
        "model header length {}",
        w.len()
    );
    out[..MODEL_HEADER_LEN].copy_from_slice(&w);
    Ok(())
}

fn read_model<R: Read + Seek>(
    reader: &mut R,
    base: u64,
    header: &[u8],
    lods: ModelLods,
) -> Result<Vec<u8>> {
    use model_info as m;
    ensure!(header.len() >= MODEL_INFO_LEN, "model file info truncated");
    let total_blocks: usize = (0..m::NUM_FIELDS)
        .map(|i| le_u16(header, m::NUM + i * 2).map(usize::from))
        .sum::<Result<usize>>()?;
    let sizes = (0..total_blocks)
        .map(|i| le_u16(header, MODEL_INFO_LEN + i * 2).map(u64::from))
        .collect::<Result<Vec<_>>>()?;

    let groups = model_groups(match lods {
        ModelLods::All => 3,
        ModelLods::Lod0 => 1,
    });
    // physis advances one global block-size cursor across the groups (edge geometry is never
    // read, so its blocks are not counted).
    let mut cursor = 0usize;
    let mut starts = Vec::new();
    let mut group_blocks = Vec::with_capacity(groups.len());
    for &group in &groups {
        let (offset_at, count_at) = group_fields(group);
        let count = usize::from(le_u16(header, count_at)?);
        let mut running = u64::from(le_u32(header, offset_at)?);
        for _ in 0..count {
            let Some(&size) = sizes.get(cursor) else {
                bail!("model block-size table too short");
            };
            starts.push(running);
            running += size;
            cursor += 1;
        }
        group_blocks.push((group, count));
    }
    let packed = read_span(reader, base, &starts, 0)?;
    let mut out = assemble(&packed, MODEL_HEADER_LEN)?;

    let mut next = 0usize;
    let group_lens: Vec<(ModelGroup, usize)> = group_blocks
        .into_iter()
        .map(|(group, count)| {
            let len = packed.blocks[next..next + count]
                .iter()
                .map(|b| b.dst_len)
                .sum();
            next += count;
            (group, len)
        })
        .collect();
    write_model_header(header, &group_lens, &mut out)?;
    Ok(out)
}

/// Reads the Win32 SqPack entry at `offset` (standard, texture or model).
pub(crate) fn read_file<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    lods: ModelLods,
) -> Result<Vec<u8>> {
    let (file_type, header) = read_header(reader, offset)?;
    let base = offset + header.len() as u64;
    match file_type {
        FILE_TYPE_STANDARD => read_standard(reader, base, &header),
        FILE_TYPE_TEXTURE => read_texture(reader, base, &header),
        FILE_TYPE_MODEL => read_model(reader, base, &header, lods),
        other => bail!("unsupported SqPack file type {other}"),
    }
}
