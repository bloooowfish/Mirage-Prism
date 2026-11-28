use anyhow::{Context, Result, bail};

use super::tagfile::HkObject;
use crate::assets::{read_u8, read_u16};

/// Maximum B-spline degree supported by Havok `hkaSplineCompressedAnimation`.
pub const MAX_SPLINE_DEGREE: usize = 3;

/// Scalar component quantization format used by translation and scale channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScalarQuantization {
    Bits8,
    Bits16,
}

impl ScalarQuantization {
    pub fn from_bits(bits: u8) -> Result<Self> {
        match bits {
            0 => Ok(Self::Bits8),
            1 => Ok(Self::Bits16),
            other => bail!("Unsupported Havok scalar quantization type {other}"),
        }
    }

    #[must_use]
    pub const fn bytes_per_component(self) -> usize {
        match self {
            Self::Bits8 => 1,
            Self::Bits16 => 2,
        }
    }

    #[must_use]
    pub const fn max_value_f32(self) -> f32 {
        match self {
            Self::Bits8 => 255.0,
            Self::Bits16 => 65535.0,
        }
    }
}

/// Quaternion quantization format used by rotation channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RotationQuantization {
    Polar32,
    ThreeComp40,
    ThreeComp48,
    ThreeComp24,
    Straight16,
    Uncompressed,
}

impl RotationQuantization {
    pub fn from_bits(bits: u8) -> Result<Self> {
        match bits {
            0 => Ok(Self::Polar32),
            1 => Ok(Self::ThreeComp40),
            2 => Ok(Self::ThreeComp48),
            3 => Ok(Self::ThreeComp24),
            4 => Ok(Self::Straight16),
            5 => Ok(Self::Uncompressed),
            other => bail!("Unsupported Havok rotation quantization type {other}"),
        }
    }

    #[must_use]
    pub const fn bytes_per_quat(self) -> usize {
        match self {
            Self::Polar32 => 4,
            Self::ThreeComp40 => 5,
            Self::ThreeComp48 => 6,
            Self::ThreeComp24 => 3,
            Self::Straight16 => 2,
            Self::Uncompressed => 16,
        }
    }

    #[must_use]
    pub const fn alignment(self) -> usize {
        match self {
            Self::Polar32 | Self::Uncompressed => 4,
            Self::ThreeComp40 | Self::ThreeComp24 => 1,
            Self::ThreeComp48 | Self::Straight16 => 2,
        }
    }
}

/// Decoded 4-byte per-track quantization header at the start of each spline block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplineTrackMask {
    pub trans_quant: ScalarQuantization,
    pub rot_quant: RotationQuantization,
    pub scale_quant: ScalarQuantization,
    pub trans_mask: u8,
    pub rot_mask: u8,
    pub scale_mask: u8,
}

impl SplineTrackMask {
    pub fn parse(bytes: [u8; 4]) -> Result<Self> {
        let qb = bytes[0];
        let trans_quant = ScalarQuantization::from_bits(qb & 0x03)?;
        let rot_quant = RotationQuantization::from_bits((qb >> 2) & 0x0F)?;
        let scale_quant = ScalarQuantization::from_bits((qb >> 6) & 0x03)?;
        Ok(Self {
            trans_quant,
            rot_quant,
            scale_quant,
            trans_mask: bytes[1],
            rot_mask: bytes[2],
            scale_mask: bytes[3],
        })
    }
}

/// Rounds `pos` upward to the next multiple of `align`.
#[must_use]
pub const fn align_up(pos: usize, align: usize) -> usize {
    if align <= 1 {
        return pos;
    }
    let rem = pos % align;
    if rem == 0 {
        pos
    } else {
        pos.saturating_add(align - rem)
    }
}

/// Pre-validated `hkaSplineCompressedAnimation` payload ready for panic-free evaluation.
#[derive(Clone, Debug)]
pub struct SplineCompressedClip {
    pub duration: f32,
    pub num_tracks: usize,
    pub num_frames: usize,
    pub num_blocks: usize,
    pub max_frames_per_block: usize,
    pub mask_and_quantization_size: usize,
    #[expect(
        dead_code,
        reason = "Preserved Havok spline metadata consumed in diagnostics"
    )]
    pub block_duration: f32,
    #[expect(
        dead_code,
        reason = "Preserved Havok spline metadata consumed in diagnostics"
    )]
    pub frame_duration: f32,
    pub block_offsets: Vec<usize>,
    pub data: Vec<u8>,
}

impl SplineCompressedClip {
    /// Extracts and pre-validates a `hkaSplineCompressedAnimation` object from a parsed Tagfile.
    pub fn from_hk_object(obj: &HkObject) -> Result<Self> {
        let duration = obj
            .get_f32("duration")
            .context("hkaSplineCompressedAnimation missing duration")?;
        let num_tracks = read_non_neg_field(obj, "numberOfTransformTracks")?;
        let num_frames = read_non_neg_field(obj, "numFrames")?;
        let num_blocks = read_non_neg_field(obj, "numBlocks")?;
        let max_frames_per_block = read_non_neg_field(obj, "maxFramesPerBlock")?;
        let mask_and_quantization_size = read_non_neg_field(obj, "maskAndQuantizationSize")?;
        let block_duration = obj.get_f32("blockDuration").unwrap_or(0.0);
        let frame_duration = obj.get_f32("frameDuration").unwrap_or(0.0);
        let raw_offsets = obj
            .get_array("blockOffsets")
            .context("hkaSplineCompressedAnimation missing blockOffsets")?;
        let mut block_offsets = Vec::with_capacity(raw_offsets.len());
        for entry in raw_offsets {
            let off = entry
                .as_i64()
                .and_then(|v| usize::try_from(v).ok())
                .context("Invalid negative blockOffset in hkaSplineCompressedAnimation")?;
            block_offsets.push(off);
        }
        let data = obj
            .get_bytes("data")
            .context("hkaSplineCompressedAnimation missing data")?
            .to_vec();

        let clip = Self {
            duration,
            num_tracks,
            num_frames,
            num_blocks,
            max_frames_per_block,
            mask_and_quantization_size,
            block_duration,
            frame_duration,
            block_offsets,
            data,
        };
        clip.validate()?;
        Ok(clip)
    }

    /// Validates all block spans, track headers, knot arrays, and control point ranges.
    pub fn validate(&self) -> Result<()> {
        if self.block_offsets.len() < self.num_blocks {
            bail!(
                "Spline blockOffsets len ({}) < numBlocks ({})",
                self.block_offsets.len(),
                self.num_blocks
            );
        }
        if self.num_tracks == 0 || self.num_blocks == 0 {
            return Ok(());
        }
        let min_mask_bytes = self
            .num_tracks
            .checked_mul(4)
            .context("Spline track count overflow")?;
        if self.mask_and_quantization_size < min_mask_bytes {
            bail!(
                "Spline maskAndQuantizationSize ({}) < 4 * num_tracks ({})",
                self.mask_and_quantization_size,
                min_mask_bytes
            );
        }
        for blk in 0..self.num_blocks {
            self.validate_block(blk)?;
        }
        Ok(())
    }

    fn validate_block(&self, blk: usize) -> Result<()> {
        let bb = self.block_offsets[blk];
        let mut dpos = bb
            .checked_add(self.mask_and_quantization_size)
            .context("Spline block data offset overflow")?;
        if dpos > self.data.len() {
            bail!(
                "Spline block {blk} mask header ({bb}..{dpos}) exceeds data len {}",
                self.data.len()
            );
        }

        let mut mpos = bb;
        for track in 0..self.num_tracks {
            let mask_slice = self
                .data
                .get(mpos..mpos + 4)
                .with_context(|| format!("Spline block {blk} track {track} mask OOB"))?;
            let mask = SplineTrackMask::parse([
                mask_slice[0],
                mask_slice[1],
                mask_slice[2],
                mask_slice[3],
            ])?;
            mpos += 4;

            dpos = validate_vec3_channel(&self.data, dpos, mask.trans_quant, mask.trans_mask)
                .with_context(|| format!("block {blk} track {track} translation"))?;
            dpos = validate_rot_channel(&self.data, dpos, mask.rot_quant, mask.rot_mask)
                .with_context(|| format!("block {blk} track {track} rotation"))?;
            dpos = validate_vec3_channel(&self.data, dpos, mask.scale_quant, mask.scale_mask)
                .with_context(|| format!("block {blk} track {track} scale"))?;
        }
        Ok(())
    }
}

fn read_non_neg_field(obj: &HkObject, name: &str) -> Result<usize> {
    let raw = obj
        .get_i64(name)
        .with_context(|| format!("hkaSplineCompressedAnimation missing {name}"))?;
    usize::try_from(raw)
        .with_context(|| format!("hkaSplineCompressedAnimation negative {name} ({raw})"))
}

fn validate_vec3_channel(
    data: &[u8],
    mut dpos: usize,
    quant: ScalarQuantization,
    mask: u8,
) -> Result<usize> {
    if mask == 0 {
        return checked_align(dpos, 4, data.len());
    }
    let is_dyn = (mask & 0xF0) != 0;
    let mut ctrl_count = 0usize;
    if is_dyn {
        let n = usize::from(read_u16(data, dpos)?);
        let p = usize::from(read_u8(data, dpos + 2)?);
        if p > MAX_SPLINE_DEGREE {
            bail!("Unsupported vec3 spline degree {p}");
        }
        let knot_len = n
            .checked_add(p)
            .and_then(|v| v.checked_add(2))
            .context("vec3 knot length overflow")?;
        dpos = checked_advance(dpos, 3 + knot_len, data.len())?;
        ctrl_count = n + 1;
    }
    dpos = checked_align(dpos, 4, data.len())?;

    let mut dyn_axes = 0usize;
    for axis in 0..3u8 {
        if (mask & (1 << axis)) != 0 {
            dpos = checked_advance(dpos, 4, data.len())?;
        } else if (mask & (1 << (axis + 4))) != 0 {
            dpos = checked_advance(dpos, 8, data.len())?;
            dyn_axes += 1;
        }
    }
    if is_dyn {
        let payload = ctrl_count
            .checked_mul(dyn_axes)
            .and_then(|v| v.checked_mul(quant.bytes_per_component()))
            .context("vec3 control point byte size overflow")?;
        dpos = checked_advance(dpos, payload, data.len())?;
    }
    checked_align(dpos, 4, data.len())
}

fn validate_rot_channel(
    data: &[u8],
    mut dpos: usize,
    quant: RotationQuantization,
    mask: u8,
) -> Result<usize> {
    if (mask & 0xF0) != 0 {
        let n = usize::from(read_u16(data, dpos)?);
        let p = usize::from(read_u8(data, dpos + 2)?);
        if p > MAX_SPLINE_DEGREE {
            bail!("Unsupported rotation spline degree {p}");
        }
        let knot_len = n
            .checked_add(p)
            .and_then(|v| v.checked_add(2))
            .context("rotation knot length overflow")?;
        dpos = checked_advance(dpos, 3 + knot_len, data.len())?;
        dpos = checked_align(dpos, quant.alignment(), data.len())?;
        let payload = (n + 1)
            .checked_mul(quant.bytes_per_quat())
            .context("rotation control point byte size overflow")?;
        dpos = checked_advance(dpos, payload, data.len())?;
        return checked_align(dpos, 4, data.len());
    }
    if (mask & 0x0F) != 0 {
        dpos = checked_align(dpos, quant.alignment(), data.len())?;
        dpos = checked_advance(dpos, quant.bytes_per_quat(), data.len())?;
        return checked_align(dpos, 4, data.len());
    }
    checked_align(dpos, 4, data.len())
}

fn checked_advance(pos: usize, delta: usize, limit: usize) -> Result<usize> {
    let next = pos.checked_add(delta).context("spline offset overflow")?;
    if next > limit {
        bail!("spline data truncated at offset {pos} (+{delta} > {limit})");
    }
    Ok(next)
}

fn checked_align(pos: usize, align: usize, limit: usize) -> Result<usize> {
    let next = align_up(pos, align);
    if next > limit {
        bail!("spline data truncated aligning {pos} to {align} (> {limit})");
    }
    Ok(next)
}
