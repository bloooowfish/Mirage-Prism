use anyhow::{Context, Result, bail};

use super::spline::SplineCompressedClip;
use super::tagfile::{HkObject, HkValue, Tagfile};
use crate::assets::{read_i32, read_u16, read_u32};

const PAP_MAGIC: &[u8; 4] = b"pap ";
const PAP_HEADER_SIZE: usize = 26;
const PAP_CLIP_ENTRY_SIZE: usize = 40;

/// Character skeleton category encoded in `.pap` headers and `paploadtable.plt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PapModelType {
    Human = 0,
    Monster = 1,
    Demihuman = 2,
    Weapon = 3,
}

impl PapModelType {
    pub fn from_u8(raw: u8) -> Result<Self> {
        Self::from_u16(u16::from(raw))
    }

    pub fn from_u16(raw: u16) -> Result<Self> {
        match raw {
            0 => Ok(Self::Human),
            1 => Ok(Self::Monster),
            2 => Ok(Self::Demihuman),
            3 => Ok(Self::Weapon),
            other => bail!("Unsupported PAP/PLT model type {other}"),
        }
    }

    #[must_use]
    pub const fn as_u16(self) -> u16 {
        self as u16
    }

    #[must_use]
    pub const fn dir_and_prefix(self) -> (&'static str, &'static str) {
        match self {
            Self::Human => ("human", "c"),
            Self::Monster => ("monster", "m"),
            Self::Demihuman => ("demihuman", "d"),
            Self::Weapon => ("weapon", "w"),
        }
    }
}

/// Havok `hkaAnimationBinding::BlendHint` semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendHint {
    Normal = 0,
    AdditiveDeprecated = 1,
    Additive = 2,
}

impl BlendHint {
    pub fn from_i64(raw: i64) -> Result<Self> {
        match raw {
            0 => Ok(Self::Normal),
            1 => Ok(Self::AdditiveDeprecated),
            2 => Ok(Self::Additive),
            other => bail!("Unsupported Havok blendHint {other}"),
        }
    }

    #[must_use]
    pub const fn is_additive(self) -> bool {
        matches!(self, Self::AdditiveDeprecated | Self::Additive)
    }
}

/// Raw 40-byte animation table entry from a `.pap` file header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PapClipHeader {
    pub name: String,
    pub anim_type: i16,
    pub havok_index: u16,
    pub flags: u32,
}

/// Bound spline animation clip extracted from a `.pap` file's embedded Havok Tagfile v3.
#[derive(Clone, Debug)]
pub struct BoundPapClip {
    pub name: String,
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub anim_type: i16,
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub havok_index: u16,
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub flags: u32,
    pub blend_hint: BlendHint,
    pub transform_track_to_bone_indices: Vec<i16>,
    pub spline: SplineCompressedClip,
}

/// Parsed `.pap` animation package (`0x00020001`), including graceful empty 32-byte stubs.
#[derive(Clone, Debug)]
pub struct PapFile {
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub version: u32,
    pub model_id: u16,
    pub model_type: PapModelType,
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub variant: u8,
    #[expect(dead_code, reason = "Preserved PAP header metadata for diagnostics")]
    pub clip_headers: Vec<PapClipHeader>,
    pub clips: Vec<BoundPapClip>,
}

impl PapFile {
    /// Parses a `.pap` binary buffer, including 32-byte empty stubs (`num_animations == 0`).
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < PAP_HEADER_SIZE || &data[0..4] != PAP_MAGIC {
            bail!(
                "Invalid PAP header magic or truncated file ({} bytes)",
                data.len()
            );
        }
        let version = read_u32(data, 4)?;
        let num_anims_raw = read_i16(data, 8)?;
        if num_anims_raw < 0 {
            bail!("Negative PAP animation count ({num_anims_raw})");
        }
        let num_anims = usize::try_from(num_anims_raw)?;
        let model_id = read_u16(data, 10)?;
        let model_type = PapModelType::from_u8(data[12])?;
        let variant = data[13];
        let info_off = usize::try_from(read_i32(data, 14)?).context("Negative PAP info offset")?;
        let havok_off =
            usize::try_from(read_i32(data, 18)?).context("Negative PAP Havok offset")?;
        let tmb_off = usize::try_from(read_i32(data, 22)?).context("Negative PAP TMB offset")?;

        if num_anims == 0 {
            return Ok(Self {
                version,
                model_id,
                model_type,
                variant,
                clip_headers: Vec::new(),
                clips: Vec::new(),
            });
        }

        let clip_headers = parse_clip_headers(data, info_off, num_anims)?;
        let hkx_end = if tmb_off > havok_off && tmb_off <= data.len() {
            tmb_off
        } else {
            data.len()
        };
        let hkx_slice = data
            .get(havok_off..hkx_end)
            .context("PAP embedded Havok range out of bounds")?;
        if hkx_slice.len() < 8 {
            return Ok(Self {
                version,
                model_id,
                model_type,
                variant,
                clip_headers,
                clips: Vec::new(),
            });
        }

        let tagfile = Tagfile::parse(hkx_slice).context("Parsing PAP embedded Havok Tagfile")?;
        let container = tagfile
            .find_variant("hkaAnimationContainer")
            .context("PAP missing hkaAnimationContainer")?;
        let bindings = container
            .get_array("bindings")
            .context("PAP hkaAnimationContainer missing bindings")?;

        let mut clips = Vec::with_capacity(clip_headers.len());
        for hdr in &clip_headers {
            if let Some(bound) = extract_bound_clip(&tagfile, bindings, hdr)? {
                clips.push(bound);
            }
        }

        Ok(Self {
            version,
            model_id,
            model_type,
            variant,
            clip_headers,
            clips,
        })
    }

    /// Encodes `((model_type as u32) << 16) | (model_id as u32)` matching `.sklb` `character_id` /
    /// `skeleton_mapper_ids`.
    #[must_use]
    pub const fn source_char_id(&self) -> u32 {
        ((self.model_type.as_u16() as u32) << 16) | (self.model_id as u32)
    }

    /// Selects the canonical resident idle clip.
    ///
    /// When `preferred_name` is `Some(name)` (non-empty), matches that exact clip name.
    /// Otherwise prioritizes `"cbnm_id0"` (`Normal`) -> `"cbbm_id0"` (`Normal`) -> first `Normal`
    /// clip, never blindly selecting `bindings[0]` (which is often an additive damage flinch).
    #[must_use]
    pub fn select_resident_idle_clip(&self, preferred_name: Option<&str>) -> Option<&BoundPapClip> {
        if let Some(pref) = preferred_name.filter(|s| !s.is_empty()) {
            return self.clips.iter().find(|c| c.name == pref);
        }
        for canonical in ["cbnm_id0", "cbbm_id0"] {
            if let Some(clip) = self
                .clips
                .iter()
                .find(|c| c.name == canonical && c.blend_hint == BlendHint::Normal)
            {
                return Some(clip);
            }
        }
        self.clips
            .iter()
            .find(|c| c.blend_hint == BlendHint::Normal)
    }
}

fn read_i16(data: &[u8], off: usize) -> Result<i16> {
    let bytes: [u8; 2] = data
        .get(off..off + 2)
        .context("unexpected EOF (i16)")?
        .try_into()?;
    Ok(i16::from_le_bytes(bytes))
}

fn parse_clip_headers(data: &[u8], info_off: usize, count: usize) -> Result<Vec<PapClipHeader>> {
    let total = count
        .checked_mul(PAP_CLIP_ENTRY_SIZE)
        .context("PAP clip table size overflow")?;
    let end = info_off
        .checked_add(total)
        .context("PAP clip table offset overflow")?;
    if end > data.len() {
        bail!(
            "PAP clip table ({info_off}..{end}) exceeds file size {}",
            data.len()
        );
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = info_off + i * PAP_CLIP_ENTRY_SIZE;
        let name_bytes = &data[base..base + 32];
        let nul = name_bytes.iter().position(|&b| b == 0).unwrap_or(32);
        let name = String::from_utf8_lossy(&name_bytes[..nul]).into_owned();
        let anim_type = read_i16(data, base + 32)?;
        let havok_index = read_u16(data, base + 34)?;
        let flags = read_u32(data, base + 36)?;
        out.push(PapClipHeader {
            name,
            anim_type,
            havok_index,
            flags,
        });
    }
    Ok(out)
}

fn extract_bound_clip(
    tagfile: &Tagfile,
    bindings: &[HkValue],
    hdr: &PapClipHeader,
) -> Result<Option<BoundPapClip>> {
    let Some(binding_val) = bindings.get(usize::from(hdr.havok_index)) else {
        bail!(
            "PAP clip '{}' havok_index {} out of bounds ({})",
            hdr.name,
            hdr.havok_index,
            bindings.len()
        );
    };
    let Some(binding_id) = binding_val.as_object_id() else {
        return Ok(None);
    };
    let binding_obj = tagfile
        .object(binding_id)
        .with_context(|| format!("Invalid binding object ref for PAP clip '{}'", hdr.name))?;
    let Some(anim_id) = binding_obj.get_object_id("animation") else {
        return Ok(None);
    };
    let anim_obj = tagfile
        .object(anim_id)
        .with_context(|| format!("Invalid animation object ref for PAP clip '{}'", hdr.name))?;
    if anim_obj.type_name() != "hkaSplineCompressedAnimation" {
        return Ok(None);
    }

    let blend_hint = BlendHint::from_i64(binding_obj.get_i64("blendHint").unwrap_or(0))?;
    let transform_track_to_bone_indices = extract_track_to_bone(binding_obj)?;
    let spline = SplineCompressedClip::from_hk_object(anim_obj)
        .with_context(|| format!("Decoding spline clip '{}'", hdr.name))?;

    Ok(Some(BoundPapClip {
        name: hdr.name.clone(),
        anim_type: hdr.anim_type,
        havok_index: hdr.havok_index,
        flags: hdr.flags,
        blend_hint,
        transform_track_to_bone_indices,
        spline,
    }))
}

fn extract_track_to_bone(binding_obj: &HkObject) -> Result<Vec<i16>> {
    let Some(arr) = binding_obj.get_array("transformTrackToBoneIndices") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let raw = entry.as_i64().unwrap_or(-1);
        let idx = i16::try_from(raw)
            .with_context(|| format!("transformTrackToBoneIndices value {raw} out of i16 range"))?;
        out.push(idx);
    }
    Ok(out)
}
