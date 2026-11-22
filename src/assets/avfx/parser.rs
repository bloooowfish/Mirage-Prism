use super::model::parse_modl_chunk;
use super::{
    AvfxBlendMode, AvfxCurve1, AvfxCurve3, AvfxDistortionBinding, AvfxFresnel, AvfxParticleDesc,
    AvfxParticleKind, AvfxTexBinding, AvfxUvSet, ParsedAvfx, bucket_from_avfx_layer,
};

struct EmitItemLink {
    enabled: bool,
    target_ptcl: usize,
    count: u8,
    override_life: Option<f32>,
}

struct EmitTransform {
    pos: [f32; 3],
    rot: [f32; 3],
    scale: [f32; 3],
}

/// Decodes an FFXIV `.avfx` chunk container into textures, embedded 3D `Modl` meshes, and animated emitters.
pub fn parse_avfx(data: &[u8]) -> ParsedAvfx {
    let mut out = ParsedAvfx::default();
    walk_avfx_root(data, 0, data.len(), &mut out);
    out
}

pub(super) fn decode_tag(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(4);
    for &b in bytes.iter().rev() {
        if b != 0 && b.is_ascii_graphic() {
            s.push(b as char);
        }
    }
    s
}

pub(super) fn read_i32_le(data: &[u8], off: usize) -> Option<i32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(b))
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(b))
}

fn read_f32_le(data: &[u8], off: usize) -> Option<f32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    let v = f32::from_le_bytes(b);
    v.is_finite().then_some(v)
}

fn read_index_any(data: &[u8], ps: usize, sz: usize) -> Option<usize> {
    if sz >= 4 {
        read_i32_le(data, ps).and_then(|v| (v >= 0).then_some(v as usize))
    } else if sz >= 2 {
        read_u16_le(data, ps).map(usize::from)
    } else if sz >= 1 {
        data.get(ps).copied().map(usize::from)
    } else {
        None
    }
}

fn walk_avfx_root(data: &[u8], start: usize, end: usize, out: &mut ParsedAvfx) {
    let mut raw_ptcls: Vec<(usize, usize)> = Vec::new();
    let mut raw_emits: Vec<(usize, usize)> = Vec::new();
    let mut default_draw_layer = 0i32;
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let Some(sz_i) = read_i32_le(data, pos + 4) else {
            break;
        };
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let payload_start = pos + 8;
        let payload_end = (payload_start + sz).min(end);
        let padded = (sz + 3) & !3;
        let next_pos = payload_start.saturating_add(padded);

        match tag.as_str() {
            "AVFX" => walk_avfx_root(data, payload_start, payload_end, out),
            "DwLy" => default_draw_layer = read_i32_le(data, payload_start).unwrap_or(0),
            "Tex" => {
                let raw = &data[payload_start..payload_end];
                let end_nul = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                if let Ok(s) = std::str::from_utf8(&raw[..end_nul]) {
                    let clean = s.trim().replace('\\', "/");
                    if !clean.is_empty() {
                        out.textures.push(clean);
                    }
                }
            }
            "Modl" => out.models.push(parse_modl_chunk(data, payload_start, payload_end)),
            "Ptcl" => raw_ptcls.push((payload_start, payload_end)),
            "Emit" => raw_emits.push((payload_start, payload_end)),
            "RvPx" => assign_opt_f32(&mut out.revised_pos[0], data, payload_start),
            "RvPy" => assign_opt_f32(&mut out.revised_pos[1], data, payload_start),
            "RvPz" => assign_opt_f32(&mut out.revised_pos[2], data, payload_start),
            "RvRx" => assign_opt_f32(&mut out.revised_rot[0], data, payload_start),
            "RvRy" => assign_opt_f32(&mut out.revised_rot[1], data, payload_start),
            "RvRz" => assign_opt_f32(&mut out.revised_rot[2], data, payload_start),
            "RvSx" => assign_opt_f32(&mut out.revised_scale[0], data, payload_start),
            "RvSy" => assign_opt_f32(&mut out.revised_scale[1], data, payload_start),
            "RvSz" => assign_opt_f32(&mut out.revised_scale[2], data, payload_start),
            "RvR" => assign_opt_f32(&mut out.revised_color[0], data, payload_start),
            "RvG" => assign_opt_f32(&mut out.revised_color[1], data, payload_start),
            "RvB" => assign_opt_f32(&mut out.revised_color[2], data, payload_start),
            _ => {}
        }

        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    let mut raw_parsed: Vec<Option<AvfxParticleDesc>> = Vec::with_capacity(raw_ptcls.len());
    for (ps, pe) in raw_ptcls {
        raw_parsed.push(parse_ptcl_chunk(
            data,
            ps,
            pe,
            &out.textures,
            out.models.len(),
            default_draw_layer,
        ));
    }

    for (es, ee) in raw_emits {
        let (tf, links) = parse_emit_chunk(data, es, ee);
        for link in links {
            if !link.enabled {
                continue;
            }
            if let Some(Some(desc)) = raw_parsed.get_mut(link.target_ptcl) {
                desc.emit_count = link.count.clamp(1, 8);
                for i in 0..3 {
                    desc.emit_offset[i] += tf.pos[i];
                    desc.emit_rot[i] += tf.rot[i];
                    desc.emit_scale[i] *= tf.scale[i];
                }
                if let Some(ov) = link.override_life {
                    desc.emit_override_life = Some(ov);
                }
            }
        }
    }

    out.particles.extend(raw_parsed.into_iter().flatten());
}

fn assign_opt_f32(dst: &mut f32, data: &[u8], off: usize) {
    if let Some(v) = read_f32_le(data, off) {
        *dst = v;
    }
}

fn parse_curve_1(data: &[u8], start: usize, end: usize) -> AvfxCurve1 {
    let mut out = AvfxCurve1::default();
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let Some(sz_i) = read_i32_le(data, pos + 4) else {
            break;
        };
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);

        if tag == "BvPo" {
            out.bv_post = read_i32_le(data, ps).unwrap_or(0);
        } else if tag == "Keys" {
            let count = sz / 16;
            out.keys.reserve(count);
            for i in 0..count {
                let k = ps + i * 16;
                if k + 16 <= pe {
                    let t = read_u16_le(data, k).unwrap_or(0) as f32;
                    let v = read_f32_le(data, k + 12).unwrap_or(1.0);
                    out.keys.push((t, v));
                }
            }
        }

        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_curve_3(data: &[u8], start: usize, end: usize) -> AvfxCurve3 {
    let mut out = AvfxCurve3::default();
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let Some(sz_i) = read_i32_le(data, pos + 4) else {
            break;
        };
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);

        if tag == "BvPo" {
            out.bv_post = read_i32_le(data, ps).unwrap_or(0);
        } else if tag == "Keys" {
            let count = sz / 16;
            out.keys.reserve(count);
            for i in 0..count {
                let k = ps + i * 16;
                if k + 16 <= pe {
                    let t = read_u16_le(data, k).unwrap_or(0) as f32;
                    let x = read_f32_le(data, k + 4).unwrap_or(1.0);
                    let y = read_f32_le(data, k + 8).unwrap_or(1.0);
                    let z = read_f32_le(data, k + 12).unwrap_or(1.0);
                    out.keys.push((t, [x, y, z]));
                }
            }
        }

        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_axis_curves(data: &[u8], start: usize, end: usize) -> [AvfxCurve1; 3] {
    let mut out: [AvfxCurve1; 3] = Default::default();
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
        match tag.as_str() {
            "X" => out[0] = parse_curve_1(data, ps, pe),
            "Y" => out[1] = parse_curve_1(data, ps, pe),
            "Z" => out[2] = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_uvset_chunk(data: &[u8], start: usize, end: usize) -> AvfxUvSet {
    let mut out = AvfxUvSet::default();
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
        match tag.as_str() {
            "Scl" => {
                let axes = parse_axis_curves(data, ps, pe);
                out.scale_x = axes[0].clone();
                out.scale_y = axes[1].clone();
            }
            "Scr" => {
                let axes = parse_axis_curves(data, ps, pe);
                out.scroll_x = axes[0].clone();
                out.scroll_y = axes[1].clone();
            }
            "Rot" => out.rot = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_tex_binding(data: &[u8], start: usize, end: usize) -> AvfxTexBinding {
    let mut out = AvfxTexBinding::default();
    let mut tx_no: Option<usize> = None;
    let mut tlst_no: Option<usize> = None;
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
        match tag.as_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bUSC" => out.use_screen_copy = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bC2A" => out.color_to_alpha = read_i32_le(data, ps).unwrap_or(0) != 0,
            "UvSN" => out.uv_set = read_i32_le(data, ps).unwrap_or(0).max(0) as usize,
            "TCCT" => out.color_op = read_i32_le(data, ps).unwrap_or(0),
            "TCAT" => out.alpha_op = read_i32_le(data, ps).unwrap_or(0),
            "TBUT" => out.wrap_u = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TBVT" => out.wrap_v = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => {
                if let Some(idx) = read_i32_le(data, ps)
                    && idx >= 0
                {
                    tx_no = Some(idx as usize);
                }
            }
            "TLst" => {
                if tlst_no.is_none() && ps < pe && data[ps] != 0xFF {
                    tlst_no = Some(usize::from(data[ps]));
                }
            }
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    if let Some(idx) = tx_no.or(tlst_no) {
        out.tex_index = idx;
    } else if !out.use_screen_copy {
        out.enabled = false;
    }
    out
}

fn parse_td_binding(data: &[u8], start: usize, end: usize) -> AvfxDistortionBinding {
    let mut out = AvfxDistortionBinding::default();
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
        match tag.as_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bT1" => out.affect_t1 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bT2" => out.affect_t2 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "UvSN" => out.uv_set = read_i32_le(data, ps).unwrap_or(0).max(0) as usize,
            "TBUT" => out.wrap_u = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TBVT" => out.wrap_v = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => {
                if let Some(idx) = read_i32_le(data, ps)
                    && idx >= 0
                {
                    out.tex_index = idx as usize;
                } else {
                    out.enabled = false;
                }
            }
            "DPow" => out.power = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_life_frames(data: &[u8], start: usize, end: usize) -> f32 {
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz_i = read_i32_le(data, pos + 4).unwrap_or(0);
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let next_pos = ps.saturating_add((sz + 3) & !3);
        if tag == "Val" {
            return read_f32_le(data, ps)
                .or_else(|| read_i32_le(data, ps).map(|i| i as f32))
                .unwrap_or(-1.0);
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    -1.0
}

fn parse_col_block(
    data: &[u8],
    start: usize,
    end: usize,
) -> (AvfxCurve3, AvfxCurve1, AvfxCurve1, AvfxCurve1) {
    let mut rgb = AvfxCurve3::default();
    let mut alpha = AvfxCurve1::default();
    let mut scla = AvfxCurve1::default();
    let mut bri = AvfxCurve1::default();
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
        match tag.as_str() {
            "RGB" => rgb = parse_curve_3(data, ps, pe),
            "A" => alpha = parse_curve_1(data, ps, pe),
            "SclA" => scla = parse_curve_1(data, ps, pe),
            "Bri" => bri = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    (rgb, alpha, scla, bri)
}

fn parse_emit_chunk(data: &[u8], start: usize, end: usize) -> (EmitTransform, Vec<EmitItemLink>) {
    let mut lp_st = 0i32;
    let mut lp_ed = 0i32;
    let mut pos_curves: [AvfxCurve1; 3] = Default::default();
    let mut rot_curves: [AvfxCurve1; 3] = Default::default();
    let mut scl_curves: [AvfxCurve1; 3] = Default::default();
    let mut emit_crc = 1.0f32;
    let mut last_itpr: Option<(usize, usize)> = None;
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
        match tag.as_str() {
            "LpSt" => lp_st = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => lp_ed = read_i32_le(data, ps).unwrap_or(0),
            "CrC" => emit_crc = parse_curve_1(data, ps, pe).eval(0.0, 1.0),
            "Pos" => pos_curves = parse_axis_curves(data, ps, pe),
            "Rot" => rot_curves = parse_axis_curves(data, ps, pe),
            "Scl" => scl_curves = parse_axis_curves(data, ps, pe),
            "ItPr" => last_itpr = Some((ps, pe)),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    let eval_frame = if lp_ed > lp_st {
        (lp_st as f32 + lp_ed as f32) * 0.5
    } else {
        120.0
    };
    let emit_pos = [
        pos_curves[0].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
        pos_curves[1].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
        pos_curves[2].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
    ];
    let emit_rot = [
        rot_curves[0].eval(eval_frame, 0.0),
        rot_curves[1].eval(eval_frame, 0.0),
        rot_curves[2].eval(eval_frame, 0.0),
    ];
    let emit_scale = [
        scl_curves[0].eval(eval_frame, 1.0).abs().clamp(0.05, 6.0),
        scl_curves[1].eval(eval_frame, 1.0).abs().clamp(0.05, 6.0),
        scl_curves[2].eval(eval_frame, 1.0).abs().clamp(0.05, 6.0),
    ];

    let mut links = Vec::new();
    let crc_count = emit_crc.round().clamp(1.0, 8.0) as u8;
    if let Some((ips, ipe)) = last_itpr {
        const RECORD_LEN: usize = 312;
        let mut off = ips;
        while off + RECORD_LEN <= ipe {
            let mut enabled = true;
            let mut target = None;
            let mut count = 1u8;
            let mut ov_enb = false;
            let mut ov_life = 60.0f32;
            let mut p = off;
            let rend = off + RECORD_LEN;
            while p + 8 <= rend {
                let tag = decode_tag(&data[p..p + 4]);
                let sz_i = read_i32_le(data, p + 4).unwrap_or(0);
                if sz_i < 0 {
                    break;
                }
                let sz = sz_i as usize;
                let sps = p + 8;
                let snext = sps.saturating_add((sz + 3) & !3);
                match tag.as_str() {
                    "bEnb" => enabled = read_i32_le(data, sps).unwrap_or(1) != 0,
                    "TgtB" => {
                        if let Some(t) = read_i32_le(data, sps)
                            && t >= 0
                        {
                            target = Some(t as usize);
                        }
                    }
                    "CrCn" => {
                        let raw = read_i32_le(data, sps).unwrap_or(1);
                        count = if raw <= 0 {
                            crc_count
                        } else {
                            raw.clamp(1, 8) as u8
                        };
                    }
                    "bOvr" => ov_enb = read_i32_le(data, sps).unwrap_or(0) != 0,
                    "OvrV" => {
                        if let Some(v) = read_i32_le(data, sps) {
                            ov_life = (v as f32).max(4.0);
                        }
                    }
                    _ => {}
                }
                if snext <= p {
                    break;
                }
                p = snext;
            }
            if let Some(target_ptcl) = target {
                links.push(EmitItemLink {
                    enabled,
                    target_ptcl,
                    count,
                    override_life: ov_enb.then_some(ov_life),
                });
            }
            off += RECORD_LEN;
        }
    }
    (
        EmitTransform {
            pos: emit_pos,
            rot: emit_rot,
            scale: emit_scale,
        },
        links,
    )
}

fn parse_ptcl_chunk(
    data: &[u8],
    start: usize,
    end: usize,
    textures: &[String],
    model_count: usize,
    default_draw_layer: i32,
) -> Option<AvfxParticleDesc> {
    let mut prvt = 0i32;
    let mut rmt = 0i32;
    let mut depth_offset = 0.0f32;
    let mut draw_layer = default_draw_layer;
    let mut has_draw_layer = false;
    let mut lp_st = 0i32;
    let mut lp_ed = 0i32;
    let mut life_frames = -1.0f32;
    let mut pos_curves: [AvfxCurve1; 3] = Default::default();
    let mut rot_curves: [AvfxCurve1; 3] = Default::default();
    let mut scl_curves: [AvfxCurve1; 3] = Default::default();
    let mut col_rgb = AvfxCurve3::default();
    let mut col_a = AvfxCurve1::default();
    let mut col_scla = AvfxCurve1::default();
    let mut bri_curve = AvfxCurve1::default();
    let mut model_index: Option<usize> = None;
    let mut fresnel = AvfxFresnel::default();
    let mut uv_sets = Vec::new();
    let mut tc1 = AvfxTexBinding::default();
    let mut tc2 = AvfxTexBinding::default();
    let mut td = AvfxDistortionBinding::default();
    let mut apply_tonemap = false;
    let mut soft_particle = false;
    let mut cull_mode = 0u8;
    let mut dir_light_enabled = false;
    let mut point_light_enabled = false;
    let mut gbuffer_decal = false;
    let mut scaling_scale = 1.0f32;

    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz_i = read_i32_le(data, pos + 4)?;
        if sz_i < 0 {
            break;
        }
        let sz = sz_i as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);

        match tag.as_str() {
            "PrVT" => prvt = read_i32_le(data, ps).unwrap_or(0),
            "RMT" => rmt = read_i32_le(data, ps).unwrap_or(0),
            "CulT" => cull_mode = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "bATM" => apply_tonemap = read_i32_le(data, ps).unwrap_or(0) != 0,
            "DsSp" => soft_particle = read_i32_le(data, ps).unwrap_or(0) != 0,
            "DpOf" => depth_offset = read_f32_le(data, ps).unwrap_or(0.0),
            "DrLy" | "PrLy" => {
                if let Some(dl) = read_i32_le(data, ps)
                    && (!has_draw_layer || dl != 0)
                {
                    draw_layer = dl;
                    has_draw_layer = true;
                }
            }
            "LpSt" => lp_st = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => lp_ed = read_i32_le(data, ps).unwrap_or(0),
            "Life" => life_frames = parse_life_frames(data, ps, pe),
            "Pos" => pos_curves = parse_axis_curves(data, ps, pe),
            "Rot" => rot_curves = parse_axis_curves(data, ps, pe),
            "Scl" => scl_curves = parse_axis_curves(data, ps, pe),
            "Col" => (col_rgb, col_a, col_scla, bri_curve) = parse_col_block(data, ps, pe),
            "UvSt" => uv_sets.push(parse_uvset_chunk(data, ps, pe)),
            "TC1" => tc1 = parse_tex_binding(data, ps, pe),
            "TC2" => tc2 = parse_tex_binding(data, ps, pe),
            "TD" => td = parse_td_binding(data, ps, pe),
            "Data" => {
                let mut sp = ps;
                while sp + 8 <= pe {
                    let stag = decode_tag(&data[sp..sp + 4]);
                    let ssz_i = read_i32_le(data, sp + 4).unwrap_or(0);
                    if ssz_i < 0 {
                        break;
                    }
                    let ssz = ssz_i as usize;
                    let sps = sp + 8;
                    let spe = (sps + ssz).min(pe);
                    let snext = sps.saturating_add((ssz + 3) & !3);
                    match stag.as_str() {
                        "MdNo" | "MNO" => {
                            if let Some(mi) = read_index_any(data, sps, ssz) {
                                model_index = Some(mi);
                            }
                        }
                        "bLgt" => {
                            let v = read_i32_le(data, sps).unwrap_or(0) != 0;
                            dir_light_enabled |= v;
                            point_light_enabled |= v;
                        }
                        "DLT" => dir_light_enabled |= read_i32_le(data, sps).unwrap_or(0) != 0,
                        "PLT" => point_light_enabled |= read_i32_le(data, sps).unwrap_or(0) != 0,
                        "DDTT" => gbuffer_decal = read_i32_le(data, sps).unwrap_or(0) != 0,
                        "SS" => {
                            if let Some(v) = read_f32_le(data, sps)
                                && v > 0.0
                            {
                                scaling_scale = v.clamp(0.05, 16.0);
                            }
                        }
                        "FrsT" => fresnel.fresnel_type = read_i32_le(data, sps).unwrap_or(0),
                        "FrC" => fresnel.exp_curve = parse_curve_1(data, sps, spe),
                        "ColB" => {
                            let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                            fresnel.col_begin_rgb = rgb;
                            fresnel.col_begin_a = a;
                        }
                        "ColE" => {
                            let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                            fresnel.col_end_rgb = rgb;
                            fresnel.col_end_a = a;
                        }
                        _ => {}
                    }
                    if snext <= sp {
                        break;
                    }
                    sp = snext;
                }
            }
            _ => {}
        }

        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    if !tc1.enabled && !tc2.enabled {
        return None;
    }

    let chosen_tex = if tc1.enabled && tc1.use_screen_copy {
        Some(String::new())
    } else if tc1.enabled {
        textures.get(tc1.tex_index).cloned()
    } else if tc2.enabled {
        textures.get(tc2.tex_index).cloned()
    } else {
        None
    }?;
    let tc2_texture_path = if tc2.enabled {
        textures.get(tc2.tex_index).cloned()
    } else {
        None
    };
    let td_texture_path = if td.enabled {
        textures.get(td.tex_index).cloned()
    } else {
        None
    };

    let kind = match prvt {
        5 | 13 => match model_index {
            Some(mi) if mi < model_count => AvfxParticleKind::Model {
                model_index: mi,
                is_light_model: prvt == 13,
            },
            _ => return None,
        },
        10 | 11 => AvfxParticleKind::Decal {
            gbuffer_decal,
            scaling_scale: scaling_scale.to_bits(),
        },
        2 => AvfxParticleKind::Windmill,
        8 => AvfxParticleKind::Quad,
        _ => AvfxParticleKind::Billboard,
    };

    let scale = [
        scl_curves[0].mean_or(0.22).abs().clamp(0.05, 4.0),
        scl_curves[1].mean_or(0.22).abs().clamp(0.05, 4.0),
    ];
    let offset = [
        pos_curves[0].mean_or(0.0).clamp(-3.0, 3.0),
        pos_curves[1].mean_or(0.0).clamp(-3.0, 3.0),
        pos_curves[2].mean_or(0.0).clamp(-3.0, 3.0),
    ];
    let c0 = col_rgb.eval(0.0, [1.0, 0.94, 0.85]);
    let color = [
        c0[0].clamp(0.0, 2.0),
        c0[1].clamp(0.0, 2.0),
        c0[2].clamp(0.0, 2.0),
    ];
    let brightness = bri_curve.mean_or(1.0).clamp(0.05, 12.0);
    let blend_kind = match rmt {
        0 | 1 => AvfxBlendMode::Alpha,
        2 => AvfxBlendMode::Additive,
        3 => AvfxBlendMode::Subtract,
        4 => AvfxBlendMode::Screen,
        5 => AvfxBlendMode::Multiply,
        _ => AvfxBlendMode::Additive,
    };
    let additive = matches!(blend_kind, AvfxBlendMode::Additive | AvfxBlendMode::Screen);
    let loop_end_frames = if lp_ed > lp_st { lp_ed as f32 } else { 0.0 };
    let count = match kind {
        AvfxParticleKind::Model { .. } | AvfxParticleKind::Decal { .. } => 1,
        _ => {
            if prvt == 1 || prvt == 2 {
                3
            } else {
                1
            }
        }
    };

    Some(AvfxParticleDesc {
        kind,
        texture_path: chosen_tex,
        tc2_texture_path,
        td_texture_path,
        tc1,
        tc2,
        td,
        uv_sets,
        scale,
        offset,
        color,
        brightness,
        additive,
        apply_tonemap,
        soft_particle,
        cull_mode,
        dir_light_enabled,
        point_light_enabled,
        depth_offset,
        draw_layer,
        render_bucket: bucket_from_avfx_layer(draw_layer),
        count,
        blend_mode: rmt,
        blend_kind,
        fresnel,
        life_frames,
        loop_end_frames,
        pos_curves,
        rot_curves,
        scl_curves,
        col_rgb,
        col_a,
        col_scla,
        bri_curve,
        emit_count: 1,
        emit_offset: [0.0; 3],
        emit_rot: [0.0; 3],
        emit_scale: [1.0, 1.0, 1.0],
        emit_override_life: None,
    })
}
