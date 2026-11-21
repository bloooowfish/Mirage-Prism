use glam::Vec3;
use half::f16;

use super::parser::{decode_tag, read_i32_le};
use super::{AvfxMeshVertex, AvfxModel};

pub(super) fn parse_modl_chunk(data: &[u8], start: usize, end: usize) -> AvfxModel {
    let mut vdrw: Option<&[u8]> = None;
    let mut vidx: Option<&[u8]> = None;
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz_i = read_i32_le(data, pos + 4).unwrap_or(0);
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);
        if tag == "VDrw" {
            vdrw = data.get(ps..pe);
        } else if tag == "VIdx" {
            vidx = data.get(ps..pe);
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    let Some(vbytes) = vdrw else {
        return AvfxModel::default();
    };
    let Some(ibytes) = vidx else {
        return AvfxModel::default();
    };

    const STRIDE: usize = 36;
    let vcount = vbytes.len() / STRIDE;
    if vcount == 0 || ibytes.len() < 6 {
        return AvfxModel::default();
    }

    let mut vertices = Vec::with_capacity(vcount);
    let mut max_alpha = 0.0f32;
    for vi in 0..vcount {
        let o = vi * STRIDE;
        let px = f16::from_le_bytes([vbytes[o], vbytes[o + 1]]).to_f32();
        let py = f16::from_le_bytes([vbytes[o + 2], vbytes[o + 3]]).to_f32();
        let pz = f16::from_le_bytes([vbytes[o + 4], vbytes[o + 5]]).to_f32();

        let nx = (vbytes[o + 8] as i8) as f32 / 127.0;
        let ny = (vbytes[o + 9] as i8) as f32 / 127.0;
        let nz = (vbytes[o + 10] as i8) as f32 / 127.0;
        let n = Vec3::new(nx, ny, nz).normalize_or(Vec3::Y);

        let cr = vbytes[o + 16] as f32 / 255.0;
        let cg = vbytes[o + 17] as f32 / 255.0;
        let cb = vbytes[o + 18] as f32 / 255.0;
        let ca = vbytes[o + 19] as f32 / 255.0;
        max_alpha = max_alpha.max(ca);

        let u1 = f16::from_le_bytes([vbytes[o + 20], vbytes[o + 21]]).to_f32();
        let v1 = f16::from_le_bytes([vbytes[o + 22], vbytes[o + 23]]).to_f32();
        let u2 = f16::from_le_bytes([vbytes[o + 24], vbytes[o + 25]]).to_f32();
        let v2 = f16::from_le_bytes([vbytes[o + 26], vbytes[o + 27]]).to_f32();

        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        vertices.push(AvfxMeshVertex {
            pos: [clean(px), clean(py), clean(pz)],
            normal: [n.x, n.y, n.z],
            uv1: [clean(u1), clean(v1)],
            uv2: [clean(u2), clean(v2)],
            color: [cr, cg, cb, ca],
        });
    }

    if max_alpha <= 0.001 {
        for v in &mut vertices {
            v.color[3] = 1.0;
        }
    }

    let raw_idx_cnt = ibytes.len() / 2;
    let tri_cnt = raw_idx_cnt / 3;
    let mut indices = Vec::with_capacity(tri_cnt * 3);
    for ti in 0..tri_cnt {
        let base = ti * 6;
        let i0 = u16::from_le_bytes([ibytes[base], ibytes[base + 1]]);
        let i1 = u16::from_le_bytes([ibytes[base + 2], ibytes[base + 3]]);
        let i2 = u16::from_le_bytes([ibytes[base + 4], ibytes[base + 5]]);
        if usize::from(i0) < vcount && usize::from(i1) < vcount && usize::from(i2) < vcount {
            indices.extend_from_slice(&[i0, i1, i2]);
        }
    }

    AvfxModel { vertices, indices }
}
