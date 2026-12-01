mod links;
mod particle;
mod simple;

use super::model::parse_modl_chunk;
use super::{
    AvfxBinder, AvfxCurve1, AvfxCurve3, AvfxEmitterParams, AvfxModel, AvfxParticleDesc, ParsedAvfx,
};
use links::{parse_312b_item_links, split_emit_link_tables};
use particle::{ParticleRootContext, parse_col_block, parse_ptcl_chunk};

use super::resolve::{
    EmitItemLink, EmitTransform, ParsedEmit, TimelineRoot, resolve_particle_instances,
};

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

pub(super) fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    let b: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(b))
}

pub(super) fn read_f32_le(data: &[u8], off: usize) -> Option<f32> {
    let b: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    let v = f32::from_le_bytes(b);
    v.is_finite().then_some(v)
}

fn read_f32_or_i32_le(data: &[u8], off: usize) -> Option<f32> {
    let raw_i = read_i32_le(data, off)?;
    let raw_f = f32::from_bits(raw_i as u32);
    if raw_f == 0.0 || raw_f.is_normal() {
        Some(raw_f)
    } else {
        Some(raw_i as f32)
    }
}

pub(super) fn read_index_any(data: &[u8], ps: usize, sz: usize) -> Option<usize> {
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

pub(super) fn read_bool_any(data: &[u8], ps: usize, sz: usize) -> Option<bool> {
    if sz >= 4 {
        read_i32_le(data, ps).map(|v| v != 0)
    } else if sz >= 2 {
        read_u16_le(data, ps).map(|v| v != 0)
    } else if sz >= 1 {
        data.get(ps).copied().map(|v| v != 0)
    } else {
        None
    }
}

fn walk_avfx_root(data: &[u8], start: usize, end: usize, out: &mut ParsedAvfx) {
    let mut raw_ptcls: Vec<(usize, usize)> = Vec::new();
    let mut raw_emits: Vec<(usize, usize)> = Vec::new();
    let mut raw_binds: Vec<(usize, usize)> = Vec::new();
    let mut raw_tmlns: Vec<(usize, usize)> = Vec::new();
    let mut raw_schds: Vec<(usize, usize)> = Vec::new();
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
            "DLST" => {
                out.dir_light_source_type = read_index_any(data, payload_start, sz)
                    .and_then(|v| u8::try_from(v).ok())
                    .unwrap_or(0);
            }
            "PL1S" => {
                out.point_light1_source = read_index_any(data, payload_start, sz)
                    .and_then(|v| u8::try_from(v).ok())
                    .unwrap_or(0);
            }
            "PL2S" => {
                out.point_light2_source = read_index_any(data, payload_start, sz)
                    .and_then(|v| u8::try_from(v).ok())
                    .unwrap_or(0);
            }
            "SPFR" => {
                if let Some(v) = read_f32_le(data, payload_start)
                    && v >= 0.0
                {
                    out.soft_particle_fade_range = v;
                }
            }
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
            "Modl" => out
                .models
                .push(parse_modl_chunk(data, payload_start, payload_end)),
            "Ptcl" => raw_ptcls.push((payload_start, payload_end)),
            "Emit" => raw_emits.push((payload_start, payload_end)),
            "Bind" => raw_binds.push((payload_start, payload_end)),
            "TmLn" => raw_tmlns.push((payload_start, payload_end)),
            "Schd" => raw_schds.push((payload_start, payload_end)),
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

    for (bs, be) in raw_binds {
        out.binders.push(parse_bind_chunk(data, bs, be));
    }

    for (ss, se) in raw_schds {
        out.trigger_timelines = parse_schd_chunk(data, ss, se);
    }

    let roots = collect_timeline_roots(data, raw_tmlns, raw_emits.len(), out);

    let ptcl_ctx = ParticleRootContext {
        textures: &out.textures,
        model_count: out.models.len(),
        default_draw_layer,
        dir_light_source_type: out.dir_light_source_type,
        point_light1_source: out.point_light1_source,
        point_light2_source: out.point_light2_source,
        soft_particle_fade_range: out.soft_particle_fade_range,
    };
    let mut raw_parsed: Vec<Option<AvfxParticleDesc>> = Vec::with_capacity(raw_ptcls.len());
    for (ps, pe) in raw_ptcls {
        raw_parsed.push(parse_ptcl_chunk(data, ps, pe, &ptcl_ctx));
    }

    let parsed_emits: Vec<ParsedEmit> = raw_emits
        .into_iter()
        .enumerate()
        .map(|(index, (es, ee))| parse_emit_chunk(data, es, ee, index, &mut out.link_warnings))
        .collect();

    out.sub_emitter_links += parsed_emits
        .iter()
        .flat_map(|emit| &emit.emit_links)
        .filter(|link| link.enabled && link.target_idx < parsed_emits.len())
        .count();
    out.particles.extend(resolve_particle_instances(
        &raw_parsed,
        &parsed_emits,
        &roots,
        &out.binders,
    ));
    populate_emit_models(out);
}

struct TimelineItem {
    bn_no: i32,
    em_no: i32,
    start_frame: i32,
    end_frame: i32,
}

struct ParsedTimeline {
    bn_no: i32,
    loop_start: i32,
    loop_end: i32,
    items: Vec<TimelineItem>,
}

fn collect_timeline_roots(
    data: &[u8],
    raw_tmlns: Vec<(usize, usize)>,
    emit_count: usize,
    out: &mut ParsedAvfx,
) -> Vec<TimelineRoot> {
    let parsed_tmlns: Vec<ParsedTimeline> = raw_tmlns
        .into_iter()
        .map(|(ts, te)| parse_tmln_chunk(data, ts, te))
        .collect();
    let any_persistent = parsed_tmlns
        .iter()
        .any(|tl| tl.loop_end > tl.loop_start || tl.items.iter().any(|it| it.end_frame < 0));
    let mut roots: Vec<TimelineRoot> = Vec::new();
    for (tl_idx, tl) in parsed_tmlns.into_iter().enumerate() {
        out.timeline_is_kill.push(tl.items.is_empty());
        let tl_bit = if tl_idx < 32 { 1u32 << tl_idx } else { 0 };
        if tl.bn_no >= 0 {
            out.timeline_binders.push(tl.bn_no);
        }
        let finite_tl = any_persistent && tl.loop_end <= tl.loop_start;
        for item in tl.items {
            let eff_bn = if item.bn_no >= 0 {
                item.bn_no
            } else {
                tl.bn_no
            };
            if item.em_no < 0 {
                continue;
            }
            let ei = item.em_no as usize;
            let binder = usize::try_from(eff_bn)
                .ok()
                .filter(|&i| i < out.binders.len());
            if ei >= emit_count {
                continue;
            }
            let item_end = (finite_tl && item.end_frame >= 0).then_some(item.end_frame);
            if let Some(existing) = roots
                .iter_mut()
                .find(|r| r.emit_idx == ei && r.binder == binder)
            {
                existing.timeline_mask |= tl_bit;
                existing.start_frame = existing.start_frame.min(item.start_frame);
                existing.end_frame = match (existing.end_frame, item_end) {
                    (None, _) | (_, None) => None,
                    (Some(a), Some(b)) => Some(a.max(b)),
                };
            } else {
                roots.push(TimelineRoot {
                    emit_idx: ei,
                    binder,
                    timeline_mask: tl_bit,
                    start_frame: item.start_frame,
                    end_frame: item_end,
                });
            }
        }
    }
    roots
}

fn populate_emit_models(out: &mut ParsedAvfx) {
    for desc in &mut out.particles {
        if let Ok(mi) = usize::try_from(desc.emit.model_index)
            && let Some(m) = out.models.get(mi)
        {
            copy_model_emit_points(
                m,
                &mut desc.emit.model_positions,
                &mut desc.emit.model_normals,
            );
        }
        if let Some(smpl) = desc.simple.as_mut()
            && let Ok(mi) = usize::try_from(smpl.inject_model_index)
            && let Some(m) = out.models.get(mi)
        {
            copy_model_emit_points(m, &mut smpl.inject_positions, &mut smpl.inject_normals);
        }
    }
}

fn copy_model_emit_points(
    model: &AvfxModel,
    out_positions: &mut Vec<[f32; 3]>,
    out_normals: &mut Vec<[f32; 3]>,
) {
    if !model.emit_vertices.is_empty() {
        out_positions.clone_from(&model.emit_vertices);
        out_normals.clone_from(&model.emit_normals);
    } else if !model.vertices.is_empty() {
        *out_positions = model.vertices.iter().map(|v| v.pos).collect();
        *out_normals = model.vertices.iter().map(|v| v.normal).collect();
    }
}

fn parse_schd_chunk(data: &[u8], start: usize, end: usize) -> Vec<Option<usize>> {
    const RECORD_LEN: usize = 36;
    let mut last_trgr: Option<(usize, usize)> = None;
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
        if tag.as_str() == "Trgr" {
            last_trgr = Some((ps, pe));
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    let Some((tps, tpe)) = last_trgr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut off = tps;
    while off + RECORD_LEN <= tpe {
        let mut enabled = true;
        let mut tl_no = -1i32;
        let mut p = off;
        let rend = off + RECORD_LEN;
        while p + 8 <= rend {
            let tag = decode_tag(&data[p..p + 4]);
            let sz = read_i32_le(data, p + 4).unwrap_or(0).max(0) as usize;
            let sps = p + 8;
            let snext = sps.saturating_add((sz + 3) & !3);
            match tag.as_str() {
                "bEna" | "bEnb" => enabled = read_i32_le(data, sps).unwrap_or(1) != 0,
                "TlNo" => tl_no = read_i32_le(data, sps).unwrap_or(-1),
                _ => {}
            }
            if snext <= p {
                break;
            }
            p = snext;
        }
        out.push(enabled.then(|| usize::try_from(tl_no).ok()).flatten());
        off += RECORD_LEN;
    }
    out
}

fn parse_bind_chunk(data: &[u8], start: usize, end: usize) -> AvfxBinder {
    let mut out = AvfxBinder::default();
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
            "BnVT" => out.variety = read_i32_le(data, ps).unwrap_or(0),
            "BPID" => out.bind_point_id = read_i32_le(data, ps).unwrap_or(-1),
            "bFll" | "bStP" => out.follow_target = read_i32_le(data, ps).unwrap_or(0) != 0,
            "Pos" | "Prop" => {
                // Prop/Pos in Bind may hold `Pos` or direct `X`/`Y`/`Z` axis curves or inner `Pst`
                let mut sp = ps;
                let mut found_axis = false;
                while sp + 8 <= pe {
                    let stag = decode_tag(&data[sp..sp + 4]);
                    let ssz = read_i32_le(data, sp + 4).unwrap_or(0).max(0) as usize;
                    let sps = sp + 8;
                    let spe = (sps + ssz).min(pe);
                    let snext = sps.saturating_add((ssz + 3) & !3);
                    match stag.as_str() {
                        "X" => {
                            out.pos_curves[0] = parse_curve_1(data, sps, spe);
                            found_axis = true;
                        }
                        "Y" => {
                            out.pos_curves[1] = parse_curve_1(data, sps, spe);
                            found_axis = true;
                        }
                        "Z" => {
                            out.pos_curves[2] = parse_curve_1(data, sps, spe);
                            found_axis = true;
                        }
                        "Pos" => {
                            out.pos_curves = parse_axis_curves(data, sps, spe);
                            found_axis = true;
                        }
                        _ => {}
                    }
                    if snext <= sp {
                        break;
                    }
                    sp = snext;
                }
                if !found_axis {
                    out.pos_curves = parse_axis_curves(data, ps, pe);
                }
                out.position = [
                    out.pos_curves[0].eval(0.0, 0.0),
                    out.pos_curves[1].eval(0.0, 0.0),
                    out.pos_curves[2].eval(0.0, 0.0),
                ];
            }
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn parse_tmln_chunk(data: &[u8], start: usize, end: usize) -> ParsedTimeline {
    let mut bn_no = -1i32;
    let mut loop_start = 0i32;
    let mut loop_end = 0i32;
    let mut last_item: Option<(usize, usize)> = None;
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
            "BnNo" => bn_no = read_i32_le(data, ps).unwrap_or(-1),
            "LpSt" => loop_start = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => loop_end = read_i32_le(data, ps).unwrap_or(0),
            "Item" => last_item = Some((ps, pe)),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    let mut items = Vec::new();
    if let Some((ips, ipe)) = last_item {
        const RECORD_LEN: usize = 84;
        let mut off = ips;
        while off + RECORD_LEN <= ipe {
            let mut enabled = true;
            let mut item_bn = -1i32;
            let mut item_em = -1i32;
            let mut start_frame = 0i32;
            let mut end_frame = -1i32;
            let mut p = off;
            let rend = off + RECORD_LEN;
            while p + 8 <= rend {
                let tag = decode_tag(&data[p..p + 4]);
                let sz = read_i32_le(data, p + 4).unwrap_or(0).max(0) as usize;
                let sps = p + 8;
                let snext = sps.saturating_add((sz + 3) & !3);
                match tag.as_str() {
                    "bEna" => enabled = read_i32_le(data, sps).unwrap_or(1) != 0,
                    "BdNo" => item_bn = read_i32_le(data, sps).unwrap_or(-1),
                    "EmNo" => item_em = read_i32_le(data, sps).unwrap_or(-1),
                    "StTm" => start_frame = read_i32_le(data, sps).unwrap_or(0),
                    "EdTm" => end_frame = read_i32_le(data, sps).unwrap_or(-1),
                    _ => {}
                }
                if snext <= p {
                    break;
                }
                p = snext;
            }
            if enabled && item_em >= 0 {
                items.push(TimelineItem {
                    bn_no: item_bn,
                    em_no: item_em,
                    start_frame,
                    end_frame,
                });
            }
            off += RECORD_LEN;
        }
    }
    ParsedTimeline {
        bn_no,
        loop_start,
        loop_end,
        items,
    }
}

fn assign_opt_f32(dst: &mut f32, data: &[u8], off: usize) {
    if let Some(v) = read_f32_le(data, off) {
        *dst = v;
    }
}

pub(super) fn parse_curve_1(data: &[u8], start: usize, end: usize) -> AvfxCurve1 {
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

pub(super) fn parse_curve_3(data: &[u8], start: usize, end: usize) -> AvfxCurve3 {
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

pub(super) fn parse_axis_curves(data: &[u8], start: usize, end: usize) -> [AvfxCurve1; 3] {
    let mut out: [AvfxCurve1; 3] = Default::default();
    let mut act = 0i32;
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
            "ACT" => act = read_i32_le(data, ps).unwrap_or(0),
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
    match act {
        1 => {
            out[1] = out[0].clone();
            out[2] = out[0].clone();
        }
        2 => out[1] = out[0].clone(),
        3 => out[2] = out[0].clone(),
        4 => {
            out[0] = out[1].clone();
            out[2] = out[1].clone();
        }
        5 => out[0] = out[1].clone(),
        6 => out[2] = out[1].clone(),
        7 => {
            out[0] = out[2].clone();
            out[1] = out[2].clone();
        }
        8 => out[0] = out[2].clone(),
        9 => out[1] = out[2].clone(),
        _ => {}
    }
    out
}

pub(super) fn parse_life_frames(data: &[u8], start: usize, end: usize) -> f32 {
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
            return read_f32_or_i32_le(data, ps).unwrap_or(-1.0);
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    -1.0
}

fn parse_emit_chunk(
    data: &[u8],
    start: usize,
    end: usize,
    index: usize,
    warnings: &mut Vec<String>,
) -> ParsedEmit {
    let (mut pr_count, mut em_count) = (None, None);
    let mut lp_st = 0i32;
    let mut lp_ed = 0i32;
    let mut params = AvfxEmitterParams::default();
    let mut last_itpr: Option<(usize, usize)> = None;
    let mut last_item: Option<(usize, usize)> = None;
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
            "EVT" => params.emitter_variety = read_i32_le(data, ps).unwrap_or(0),
            "LpSt" => lp_st = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => lp_ed = read_i32_le(data, ps).unwrap_or(0),
            "Life" => params.life_frames = parse_life_frames(data, ps, pe),
            "CrC" => params.create_count = parse_curve_1(data, ps, pe),
            "CrCR" => params.create_count_rand = parse_curve_1(data, ps, pe),
            "CrI" => params.create_interval = parse_curve_1(data, ps, pe),
            "CrIR" => params.create_interval_rand = parse_curve_1(data, ps, pe),
            "Gra" => params.gravity = parse_curve_1(data, ps, pe),
            "ARs" => params.air_resistance = parse_curve_1(data, ps, pe),
            "ARsR" => params.air_resistance_rand = parse_curve_1(data, ps, pe),
            "Pos" => params.pos_curves = parse_axis_curves(data, ps, pe),
            "Rot" => params.rot_curves = parse_axis_curves(data, ps, pe),
            "Scl" => params.scl_curves = parse_axis_curves(data, ps, pe),
            "Col" => {
                let (rgb, alpha, alpha_scale, brightness) = parse_col_block(data, ps, pe);
                params.color = std::sync::Arc::new(super::EmitterColor {
                    rgb,
                    alpha,
                    alpha_scale,
                    brightness,
                });
            }
            "Data" => {
                let mut sp = ps;
                while sp + 8 <= pe {
                    let stag = decode_tag(&data[sp..sp + 4]);
                    let ssz = read_i32_le(data, sp + 4).unwrap_or(0).max(0) as usize;
                    let sps = sp + 8;
                    let spe = (sps + ssz).min(pe);
                    let snext = sps.saturating_add((ssz + 3) & !3);
                    match stag.as_str() {
                        "DivX" => params.div_x = read_i32_le(data, sps).unwrap_or(1).max(1),
                        "DivY" => params.div_y = read_i32_le(data, sps).unwrap_or(1).max(1),
                        "MdNo" | "MNO" => {
                            params.model_index = read_index_any(data, sps, spe - sps)
                                .and_then(|v| i32::try_from(v).ok())
                                .unwrap_or(-1);
                        }
                        "Rad" | "Rads" => params.radius = parse_curve_1(data, sps, spe),
                        "Len" => params.length = parse_curve_1(data, sps, spe),
                        "IjS" => params.inject_speed = parse_curve_1(data, sps, spe),
                        "IjSR" => params.inject_speed_rand = parse_curve_1(data, sps, spe),
                        "IjA" => params.inject_angle = parse_curve_1(data, sps, spe),
                        "AnZ" => params.angle_z = parse_curve_1(data, sps, spe),
                        _ => {}
                    }
                    if snext <= sp {
                        break;
                    }
                    sp = snext;
                }
            }
            "PrCn" => pr_count = read_index_any(data, ps, pe - ps),
            "EmCn" => em_count = read_index_any(data, ps, pe - ps),
            "ItPr" => last_itpr = Some((ps, pe)),
            "ItEm" => last_item = Some((ps, pe)),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    params.loop_start = lp_st as f32;
    params.loop_end = if lp_ed > lp_st { lp_ed as f32 } else { 0.0 };

    let eval_frame = if lp_ed > lp_st {
        (lp_st as f32 + lp_ed as f32) * 0.5
    } else {
        120.0
    };
    let emit_pos = [
        params.pos_curves[0].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
        params.pos_curves[1].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
        params.pos_curves[2].eval(eval_frame, 0.0).clamp(-4.0, 4.0),
    ];
    let emit_rot = [
        params.rot_curves[0].eval(eval_frame, 0.0),
        params.rot_curves[1].eval(eval_frame, 0.0),
        params.rot_curves[2].eval(eval_frame, 0.0),
    ];
    let emit_scale = [
        params.scl_curves[0]
            .eval(eval_frame, 1.0)
            .abs()
            .clamp(0.05, 6.0),
        params.scl_curves[1]
            .eval(eval_frame, 1.0)
            .abs()
            .clamp(0.05, 6.0),
        params.scl_curves[2]
            .eval(eval_frame, 1.0)
            .abs()
            .clamp(0.05, 6.0),
    ];

    let crc_count = params.create_count.eval(0.0, 1.0).round().clamp(1.0, 8.0) as u8;
    let particle_table = last_itpr.map_or(&[][..], |(s, e)| &data[s..e]);
    let emitter_table = last_item.map_or(&[][..], |(s, e)| &data[s..e]);
    let (children, recognized) =
        split_emit_link_tables(pr_count, em_count, particle_table, emitter_table);
    if !recognized {
        warnings.push(format!("Emit {index}: PrCn={pr_count:?} EmCn={em_count:?}, ItPr={} B ItEm={} B; reading complete records", particle_table.len(), emitter_table.len()));
    }
    let ptcl_links = parse_312b_item_links(particle_table, crc_count);
    let emit_links = parse_312b_item_links(children, crc_count);

    ParsedEmit {
        params,
        static_tf: EmitTransform {
            pos: emit_pos,
            rot: emit_rot,
            scale: emit_scale,
        },
        ptcl_links,
        emit_links,
    }
}

#[cfg(test)]
mod tests;
