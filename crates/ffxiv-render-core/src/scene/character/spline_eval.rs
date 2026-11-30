use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

use glam::{Quat, Vec3};

use crate::assets::anim::sklb::BoneTrs;
use crate::assets::anim::spline::{
    MAX_SPLINE_DEGREE, RotationQuantization, ScalarQuantization, SplineCompressedClip,
    SplineTrackMask, align_up,
};

/// Dequantizes a single Havok spline quaternion (`POLAR32`, exact 5-byte `THREECOMP40`,
/// `THREECOMP48`, `THREECOMP24`, `STRAIGHT16`, or `UNCOMPRESSED`).
#[must_use]
pub fn unpack_quat(qtype: RotationQuantization, slice: &[u8]) -> Option<Quat> {
    match qtype {
        RotationQuantization::Polar32 => unpack_polar32(slice),
        RotationQuantization::ThreeComp40 => unpack_threecomp40(slice),
        RotationQuantization::ThreeComp48 => unpack_threecomp48(slice),
        RotationQuantization::ThreeComp24 => unpack_threecomp24(slice),
        RotationQuantization::Straight16 => (slice.len() >= 2).then_some(Quat::IDENTITY),
        RotationQuantization::Uncompressed => unpack_uncompressed_quat(slice),
    }
}

fn unpack_polar32(slice: &[u8]) -> Option<Quat> {
    let bytes: [u8; 4] = slice.get(0..4)?.try_into().ok()?;
    let val = u32::from_le_bytes(bytes);
    let low = val & 0x0003_FFFF;
    let high = ((val >> 18) & 0x03FF) as f32 / 1023.0;
    let w = 1.0 - high * high;
    // Exact integer floor(sqrt(low)): prevents the physis missing-floor 116-degree rotation bug.
    let a = low.isqrt();
    let b = low - a * a;
    let theta = (a as f32 / 511.0) * FRAC_PI_2;
    let phi = if a > 0 {
        (b as f32 / (2.0 * a as f32)) * FRAC_PI_2
    } else {
        0.0
    };
    let sw = (1.0 - w * w).max(0.0).sqrt();
    let st = theta.sin();
    let mut c = [
        st * phi.cos() * sw,
        st * phi.sin() * sw,
        theta.cos() * sw,
        w,
    ];
    let smask = val >> 28;
    for (i, comp) in c.iter_mut().enumerate() {
        if (smask & (1 << i)) != 0 {
            *comp = -*comp;
        }
    }
    Some(Quat::from_xyzw(c[0], c[1], c[2], c[3]))
}

fn unpack_threecomp40(slice: &[u8]) -> Option<Quat> {
    // Reads strictly 5 bytes (never an 8-byte u64 read that would OOB at buffer end).
    let b = slice.get(0..5)?;
    let c0 = u16::from(b[0]) | (u16::from(b[1] & 0x0F) << 8);
    let c1 = u16::from(b[1] >> 4) | (u16::from(b[2]) << 4);
    let c2 = u16::from(b[3]) | (u16::from(b[4] & 0x0F) << 8);
    let missing = (b[4] >> 4) & 0x03;
    let neg_missing = ((b[4] >> 6) & 0x01) != 0;
    Some(reconstruct_threecomp(
        f32::from(c0) - 2047.0,
        f32::from(c1) - 2047.0,
        f32::from(c2) - 2047.0,
        FRAC_1_SQRT_2 / 2047.0,
        missing,
        neg_missing,
    ))
}

fn unpack_threecomp48(slice: &[u8]) -> Option<Quat> {
    let b = slice.get(0..6)?;
    let w0 = u16::from_le_bytes([b[0], b[1]]);
    let w1 = u16::from_le_bytes([b[2], b[3]]);
    let w2 = u16::from_le_bytes([b[4], b[5]]);
    let c0 = w0 & 0x7FFF;
    let c1 = w1 & 0x7FFF;
    let c2 = w2 & 0x7FFF;
    let missing = (((w0 >> 15) & 1) | (((w1 >> 15) & 1) << 1)) as u8;
    let neg_missing = ((w2 >> 15) & 1) != 0;
    Some(reconstruct_threecomp(
        f32::from(c0) - 16383.0,
        f32::from(c1) - 16383.0,
        f32::from(c2) - 16383.0,
        FRAC_1_SQRT_2 / 16383.0,
        missing,
        neg_missing,
    ))
}

fn unpack_threecomp24(slice: &[u8]) -> Option<Quat> {
    let b = slice.get(0..3)?;
    let bits = u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16);
    let c0 = (bits & 0x7F) as f32;
    let c1 = ((bits >> 7) & 0x7F) as f32;
    let c2 = ((bits >> 14) & 0x7F) as f32;
    let missing = ((bits >> 21) & 0x03) as u8;
    let neg_missing = ((bits >> 23) & 0x01) != 0;
    Some(reconstruct_threecomp(
        c0 - 63.0,
        c1 - 63.0,
        c2 - 63.0,
        FRAC_1_SQRT_2 / 63.0,
        missing,
        neg_missing,
    ))
}

fn unpack_uncompressed_quat(slice: &[u8]) -> Option<Quat> {
    let b = slice.get(0..16)?;
    let x = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let y = f32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let z = f32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let w = f32::from_le_bytes([b[12], b[13], b[14], b[15]]);
    Some(Quat::from_xyzw(x, y, z, w))
}

fn reconstruct_threecomp(
    raw0: f32,
    raw1: f32,
    raw2: f32,
    scale: f32,
    missing: u8,
    neg_missing: bool,
) -> Quat {
    let v0 = raw0 * scale;
    let v1 = raw1 * scale;
    let v2 = raw2 * scale;
    let mut rem = (1.0 - (v0 * v0 + v1 * v1 + v2 * v2)).max(0.0).sqrt();
    if neg_missing {
        rem = -rem;
    }
    match missing {
        0 => Quat::from_xyzw(rem, v0, v1, v2),
        1 => Quat::from_xyzw(v0, rem, v1, v2),
        2 => Quat::from_xyzw(v0, v1, rem, v2),
        _ => Quat::from_xyzw(v0, v1, v2, rem),
    }
}

/// Finds the active B-spline knot span `i in [p, n]` satisfying `knots[i] <= u < knots[i + 1]`.
#[must_use]
pub fn find_span(n: usize, p: usize, u: f32, knots: &[u8]) -> usize {
    if knots.len() <= n + 1 || n < p {
        return p.min(n);
    }
    if u >= f32::from(knots[n + 1]) {
        return n;
    }
    if u <= f32::from(knots[p]) {
        return p;
    }
    let mut low = p;
    let mut high = n + 1;
    let mut mid = (low + high) / 2;
    for _ in 0..32 {
        let km = f32::from(knots[mid]);
        let km1 = f32::from(knots[mid + 1]);
        if u >= km && u < km1 {
            break;
        }
        if u < km {
            high = mid;
        } else {
            low = mid;
        }
        let next = (low + high) / 2;
        if next == mid {
            break;
        }
        mid = next;
    }
    mid.clamp(p, n)
}

/// Computes the `p + 1` non-zero Cox–de Boor B-spline basis functions (`p <= 3`, zero heap allocs).
///
/// Uses exact knot indexing `knots[span + 1 - j]` / `knots[span + j]` (immune to `span > p` bugs).
#[must_use]
pub fn bspline_basis(span: usize, u: f32, p: usize, knots: &[u8]) -> [f32; MAX_SPLINE_DEGREE + 1] {
    let mut basis = [0.0f32; MAX_SPLINE_DEGREE + 1];
    let mut left = [0.0f32; MAX_SPLINE_DEGREE + 1];
    let mut right = [0.0f32; MAX_SPLINE_DEGREE + 1];
    basis[0] = 1.0;

    let deg = p.min(MAX_SPLINE_DEGREE);
    for j in 1..=deg {
        let Some(&kl) = knots.get(span + 1 - j) else {
            break;
        };
        let Some(&kr) = knots.get(span + j) else {
            break;
        };
        left[j] = u - f32::from(kl);
        right[j] = f32::from(kr) - u;
        let mut saved = 0.0f32;
        for r in 0..j {
            let denom = right[r + 1] + left[j - r];
            let temp = if denom != 0.0 { basis[r] / denom } else { 0.0 };
            basis[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        basis[j] = saved;
    }
    basis
}

/// Evaluates all transform tracks of a pre-validated `SplineCompressedClip` at `time_sec`
/// into `out_tracks` (reusing existing capacity, zero heap allocations in steady state).
pub fn sample_spline_clip(
    clip: &SplineCompressedClip,
    time_sec: f32,
    out_tracks: &mut Vec<BoneTrs>,
) {
    out_tracks.clear();
    if clip.num_tracks == 0 {
        return;
    }
    if out_tracks.capacity() < clip.num_tracks {
        out_tracks.reserve(clip.num_tracks - out_tracks.capacity());
    }
    if clip.num_blocks == 0 || clip.block_offsets.is_empty() {
        out_tracks.resize(clip.num_tracks, BoneTrs::IDENTITY);
        return;
    }

    let frame_f = if clip.num_frames <= 1 || !clip.duration.is_finite() || clip.duration <= 0.0 {
        0.0
    } else {
        let t = if time_sec.is_finite() {
            time_sec.clamp(0.0, clip.duration)
        } else {
            0.0
        };
        (t / clip.duration) * (clip.num_frames - 1) as f32
    };

    let spb = clip.max_frames_per_block.saturating_sub(1);
    let blk = if spb > 0 {
        ((frame_f / spb as f32).floor().max(0.0) as usize).min(clip.num_blocks - 1)
    } else {
        0
    };
    let u = frame_f - (blk * spb) as f32;

    let Some(&bb) = clip.block_offsets.get(blk) else {
        out_tracks.resize(clip.num_tracks, BoneTrs::IDENTITY);
        return;
    };
    let mut mpos = bb;
    let mut dpos = bb.saturating_add(clip.mask_and_quantization_size);

    for _ in 0..clip.num_tracks {
        let Some(mask_bytes) = clip.data.get(mpos..mpos + 4) else {
            out_tracks.push(BoneTrs::IDENTITY);
            continue;
        };
        mpos += 4;
        let Ok(mask) =
            SplineTrackMask::parse([mask_bytes[0], mask_bytes[1], mask_bytes[2], mask_bytes[3]])
        else {
            out_tracks.push(BoneTrs::IDENTITY);
            continue;
        };

        let (translation, next_dpos) = sample_vec3(
            &clip.data,
            dpos,
            mask.trans_quant,
            mask.trans_mask,
            u,
            Vec3::ZERO,
        );
        let (rotation, next_dpos) =
            sample_rot(&clip.data, next_dpos, mask.rot_quant, mask.rot_mask, u);
        let (scale, next_dpos) = sample_vec3(
            &clip.data,
            next_dpos,
            mask.scale_quant,
            mask.scale_mask,
            u,
            Vec3::ONE,
        );
        dpos = next_dpos;

        out_tracks.push(BoneTrs {
            translation,
            rotation,
            scale,
        });
    }
}

fn sample_vec3(
    data: &[u8],
    mut dpos: usize,
    quant: ScalarQuantization,
    mask: u8,
    u: f32,
    default_v: Vec3,
) -> (Vec3, usize) {
    if mask == 0 {
        return (default_v, align_up(dpos, 4));
    }
    let is_dyn = (mask & 0xF0) != 0;
    let mut n = 0usize;
    let mut p = 0usize;
    let mut knots: &[u8] = &[];
    if is_dyn {
        let Some(hdr) = data.get(dpos..dpos + 3) else {
            return (default_v, data.len());
        };
        n = usize::from(u16::from_le_bytes([hdr[0], hdr[1]]));
        p = usize::from(hdr[2]).min(MAX_SPLINE_DEGREE);
        let knot_len = n + p + 2;
        let Some(ks) = data.get(dpos + 3..dpos + 3 + knot_len) else {
            return (default_v, data.len());
        };
        knots = ks;
        dpos += 3 + knot_len;
    }
    dpos = align_up(dpos, 4);

    let mut static_vals = [0.0f32; 3];
    let mut mins = [0.0f32; 3];
    let mut maxs = [0.0f32; 3];
    let mut dyn_axes = [0usize; 3];
    let mut dyn_count = 0usize;

    for axis in 0..3usize {
        if (mask & (1 << axis)) != 0 {
            let Some(v) = read_f32_opt(data, dpos) else {
                return (default_v, data.len());
            };
            static_vals[axis] = v;
            dpos += 4;
        } else if (mask & (1 << (axis + 4))) != 0 {
            let (Some(lo), Some(hi)) = (read_f32_opt(data, dpos), read_f32_opt(data, dpos + 4))
            else {
                return (default_v, data.len());
            };
            mins[axis] = lo;
            maxs[axis] = hi;
            dyn_axes[dyn_count] = axis;
            dyn_count += 1;
            dpos += 8;
        }
    }

    let mut res = default_v.to_array();
    for axis in 0..3usize {
        if (mask & (1 << axis)) != 0 {
            res[axis] = static_vals[axis];
        } else if (mask & (1 << (axis + 4))) != 0 {
            res[axis] = 0.0;
        }
    }

    if !is_dyn {
        return (Vec3::from_array(res), align_up(dpos, 4));
    }

    let bpc = quant.bytes_per_component();
    let stride = bpc * dyn_count;
    let span = find_span(n, p, u, knots);
    let basis = bspline_basis(span, u, p, knots);
    let inv_max = 1.0 / quant.max_value_f32();

    for (k, &weight) in basis.iter().enumerate().take(p + 1) {
        let ctrl_idx = span.saturating_sub(p) + k;
        let co = dpos + ctrl_idx * stride;
        for (j, &axis) in dyn_axes.iter().enumerate().take(dyn_count) {
            let qval = match quant {
                ScalarQuantization::Bits8 => data.get(co + j).copied().map(f32::from),
                ScalarQuantization::Bits16 => data
                    .get(co + j * 2..co + j * 2 + 2)
                    .map(|b| f32::from(u16::from_le_bytes([b[0], b[1]]))),
            };
            if let Some(rq) = qval {
                let decoded = mins[axis] + (rq * inv_max) * (maxs[axis] - mins[axis]);
                res[axis] += weight * decoded;
            }
        }
    }

    let next = align_up(dpos + stride * (n + 1), 4);
    (Vec3::from_array(res), next)
}

fn sample_rot(
    data: &[u8],
    mut dpos: usize,
    quant: RotationQuantization,
    mask: u8,
    u: f32,
) -> (Quat, usize) {
    if (mask & 0xF0) != 0 {
        let Some(hdr) = data.get(dpos..dpos + 3) else {
            return (Quat::IDENTITY, data.len());
        };
        let n = usize::from(u16::from_le_bytes([hdr[0], hdr[1]]));
        let p = usize::from(hdr[2]).min(MAX_SPLINE_DEGREE);
        let knot_len = n + p + 2;
        let Some(knots) = data.get(dpos + 3..dpos + 3 + knot_len) else {
            return (Quat::IDENTITY, data.len());
        };
        dpos = align_up(dpos + 3 + knot_len, quant.alignment());
        let bpq = quant.bytes_per_quat();
        let span = find_span(n, p, u, knots);
        let basis = bspline_basis(span, u, p, knots);
        let mut rx = 0.0f32;
        let mut ry = 0.0f32;
        let mut rz = 0.0f32;
        let mut rw = 0.0f32;
        for (k, &weight) in basis.iter().enumerate().take(p + 1) {
            let ctrl_idx = span.saturating_sub(p) + k;
            let off = dpos + ctrl_idx * bpq;
            if let Some(q) = data.get(off..off + bpq).and_then(|s| unpack_quat(quant, s)) {
                rx += weight * q.x;
                ry += weight * q.y;
                rz += weight * q.z;
                rw += weight * q.w;
            }
        }
        let next = align_up(dpos + bpq * (n + 1), 4);
        return (normalize_or_identity(Quat::from_xyzw(rx, ry, rz, rw)), next);
    }

    if (mask & 0x0F) != 0 {
        dpos = align_up(dpos, quant.alignment());
        let bpq = quant.bytes_per_quat();
        let q = data
            .get(dpos..dpos + bpq)
            .and_then(|s| unpack_quat(quant, s))
            .unwrap_or(Quat::IDENTITY);
        let next = align_up(dpos + bpq, 4);
        return (normalize_or_identity(q), next);
    }

    (Quat::IDENTITY, align_up(dpos, 4))
}

fn read_f32_opt(data: &[u8], off: usize) -> Option<f32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(b))
}

fn normalize_or_identity(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}
