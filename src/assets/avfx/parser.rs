use super::model::parse_modl_chunk;
use super::{
    AvfxBinder, AvfxBlendMode, AvfxCurve1, AvfxCurve3, AvfxDistortionBinding, AvfxEmitterParams,
    AvfxFresnel, AvfxGeomData, AvfxNormalBinding, AvfxPaletteBinding, AvfxParticleDesc,
    AvfxParticleKind, AvfxReflectionBinding, AvfxSimpleParticle, AvfxTexBinding, AvfxUvSet,
    ParsedAvfx, bucket_from_avfx_layer,
};

#[derive(Clone, Copy)]
struct EmitItemLink {
    enabled: bool,
    target_idx: usize,
    count: u8,
    override_life: Option<f32>,
    start_frame: f32,
    create_prob: f32,
}

#[derive(Clone, Copy)]
struct EmitTransform {
    pos: [f32; 3],
    rot: [f32; 3],
    scale: [f32; 3],
}

struct ParsedEmit {
    params: AvfxEmitterParams,
    static_tf: EmitTransform,
    ptcl_links: Vec<EmitItemLink>,
    emit_links: Vec<EmitItemLink>,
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

fn read_f32_or_i32_le(data: &[u8], off: usize) -> Option<f32> {
    let raw_i = read_i32_le(data, off)?;
    let raw_f = f32::from_bits(raw_i as u32);
    if raw_f == 0.0 || raw_f.is_normal() {
        Some(raw_f)
    } else {
        Some(raw_i as f32)
    }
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

#[expect(clippy::too_many_lines, reason = "remediation: separate AVFX root decoding from emitter ownership resolution")]
fn walk_avfx_root(data: &[u8], start: usize, end: usize, out: &mut ParsedAvfx) {
    let mut raw_ptcls: Vec<(usize, usize)> = Vec::new();
    let mut raw_emits: Vec<(usize, usize)> = Vec::new();
    let mut raw_binds: Vec<(usize, usize)> = Vec::new();
    let mut raw_tmlns: Vec<(usize, usize)> = Vec::new();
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
            "Bind" => raw_binds.push((payload_start, payload_end)),
            "TmLn" => raw_tmlns.push((payload_start, payload_end)),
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

    let mut emit_binder_map: Vec<Option<usize>> = vec![None; raw_emits.len()];
    let mut timeline_root_emits: Vec<usize> = Vec::new();
    for (ts, te) in raw_tmlns {
        let (bn_no, items) = parse_tmln_chunk(data, ts, te);
        if bn_no >= 0 {
            out.timeline_binders.push(bn_no);
        }
        for (item_bn, item_em) in items {
            let eff_bn = if item_bn >= 0 { item_bn } else { bn_no };
            if item_em >= 0 {
                let ei = item_em as usize;
                if !timeline_root_emits.contains(&ei) {
                    timeline_root_emits.push(ei);
                }
                if eff_bn >= 0
                    && (eff_bn as usize) < out.binders.len()
                    && ei < emit_binder_map.len()
                    && emit_binder_map[ei].is_none()
                {
                    emit_binder_map[ei] = Some(eff_bn as usize);
                }
            }
        }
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

    let parsed_emits: Vec<ParsedEmit> = raw_emits
        .into_iter()
        .map(|(es, ee)| parse_emit_chunk(data, es, ee))
        .collect();

    // Pass 1: apply direct ItPr parameters onto base particles (preserves single-owner steady state)
    for (ei, pe) in parsed_emits.iter().enumerate() {
        let b_idx = emit_binder_map.get(ei).copied().flatten();
        let b_off = b_idx
            .and_then(|bi| out.binders.get(bi))
            .map(|b| b.position)
            .unwrap_or([0.0; 3]);
        for link in &pe.ptcl_links {
            if !link.enabled {
                continue;
            }
            if let Some(Some(desc)) = raw_parsed.get_mut(link.target_idx) {
                apply_emit_to_particle(desc, pe, link, b_idx, b_off);
            }
        }
        out.sub_emitter_links += pe.emit_links.iter().filter(|l| l.enabled).count();
    }

    // Pass 2: recursively propagate ItEm sub-emitter hierarchy (accumulated transforms & start_frame)
    let mut is_child_emit = vec![false; parsed_emits.len()];
    for pe in &parsed_emits {
        for el in &pe.emit_links {
            if el.enabled && el.target_idx < is_child_emit.len() {
                is_child_emit[el.target_idx] = true;
            }
        }
    }
    let mut child_touched = vec![false; raw_parsed.len()];
    let mut extra_particles: Vec<AvfxParticleDesc> = Vec::new();
    let mut visited: Vec<usize> = Vec::with_capacity(8);
    for (ei, pe) in parsed_emits.iter().enumerate() {
        let is_root = if timeline_root_emits.is_empty() {
            !is_child_emit[ei]
        } else {
            timeline_root_emits.contains(&ei) || !is_child_emit[ei]
        };
        if !is_root || pe.emit_links.is_empty() {
            continue;
        }
        visited.clear();
        visited.push(ei);
        expand_sub_emitters(
            &parsed_emits,
            &mut raw_parsed,
            &mut child_touched,
            &mut extra_particles,
            &out.binders,
            &emit_binder_map,
            pe,
            pe.static_tf,
            0.0,
            0,
            &mut visited,
        );
    }

    out.particles.extend(raw_parsed.into_iter().flatten());
    out.particles.extend(extra_particles);
    for desc in &mut out.particles {
        if let Some(smpl) = desc.simple.as_mut()
            && let Ok(mi) = usize::try_from(smpl.inject_model_index)
            && let Some(m) = out.models.get(mi)
        {
            if !m.emit_vertices.is_empty() {
                smpl.inject_positions.clone_from(&m.emit_vertices);
                smpl.inject_normals.clone_from(&m.emit_normals);
            } else if !m.vertices.is_empty() {
                smpl.inject_positions = m.vertices.iter().map(|v| v.pos).collect();
                smpl.inject_normals = m.vertices.iter().map(|v| v.normal).collect();
            }
        }
    }
}

fn apply_emit_to_particle(
    desc: &mut AvfxParticleDesc,
    pe: &ParsedEmit,
    link: &EmitItemLink,
    binder_index: Option<usize>,
    binder_offset: [f32; 3],
) {
    desc.emit_count = link.count.clamp(1, 8);
    for i in 0..3 {
        desc.emit_offset[i] += pe.static_tf.pos[i];
        desc.emit_rot[i] += pe.static_tf.rot[i];
        desc.emit_scale[i] *= pe.static_tf.scale[i];
    }
    if let Some(ov) = link.override_life {
        desc.emit_override_life = Some(ov);
    }
    desc.emit = pe.params.clone();
    desc.emit.start_frame = link.start_frame;
    desc.emit.create_prob = link.create_prob;
    desc.binder_index = binder_index;
    desc.binder_offset = binder_offset;
}

#[expect(clippy::too_many_arguments, reason = "remediation: separate AVFX parent path state from decoded emitter definitions")]
fn expand_sub_emitters(
    parsed_emits: &[ParsedEmit],
    raw_parsed: &mut [Option<AvfxParticleDesc>],
    child_touched: &mut [bool],
    extra_particles: &mut Vec<AvfxParticleDesc>,
    binders: &[AvfxBinder],
    emit_binder_map: &[Option<usize>],
    parent: &ParsedEmit,
    parent_tf: EmitTransform,
    parent_start_frame: f32,
    depth: u8,
    visited: &mut Vec<usize>,
) {
    if depth >= 4 {
        return;
    }
    for el in &parent.emit_links {
        if !el.enabled || el.target_idx >= parsed_emits.len() || visited.contains(&el.target_idx) {
            continue;
        }
        let child = &parsed_emits[el.target_idx];
        let next_depth = depth + 1;
        let next_start = parent_start_frame + el.start_frame;
        let child_b_idx = emit_binder_map.get(el.target_idx).copied().flatten();
        let child_b_off = child_b_idx
            .and_then(|bi| binders.get(bi))
            .map(|b| b.position)
            .unwrap_or([0.0; 3]);
        let combined_tf = EmitTransform {
            pos: [
                parent_tf.pos[0] + child.static_tf.pos[0],
                parent_tf.pos[1] + child.static_tf.pos[1],
                parent_tf.pos[2] + child.static_tf.pos[2],
            ],
            rot: [
                parent_tf.rot[0] + child.static_tf.rot[0],
                parent_tf.rot[1] + child.static_tf.rot[1],
                parent_tf.rot[2] + child.static_tf.rot[2],
            ],
            scale: [
                (parent_tf.scale[0] * child.static_tf.scale[0]).clamp(0.05, 8.0),
                (parent_tf.scale[1] * child.static_tf.scale[1]).clamp(0.05, 8.0),
                (parent_tf.scale[2] * child.static_tf.scale[2]).clamp(0.05, 8.0),
            ],
        };
        for ptcl_link in &child.ptcl_links {
            if !ptcl_link.enabled {
                continue;
            }
            if let Some(Some(base_desc)) = raw_parsed.get_mut(ptcl_link.target_idx) {
                if !child_touched[ptcl_link.target_idx] {
                    child_touched[ptcl_link.target_idx] = true;
                    for i in 0..3 {
                        base_desc.emit_offset[i] += parent_tf.pos[i];
                        base_desc.emit_rot[i] += parent_tf.rot[i];
                        base_desc.emit_scale[i] =
                            (base_desc.emit_scale[i] * parent_tf.scale[i]).clamp(0.05, 8.0);
                    }
                    base_desc.emit.start_frame = next_start + ptcl_link.start_frame;
                    base_desc.emit.sub_emitter_depth = next_depth;
                    if let Some(ov) = el.override_life {
                        base_desc.emit_override_life = Some(ov);
                    }
                } else {
                    let mut cloned = base_desc.clone();
                    cloned.emit = child.params.clone();
                    cloned.emit_count = ptcl_link.count.clamp(1, 8);
                    cloned.emit_offset = combined_tf.pos;
                    cloned.emit_rot = combined_tf.rot;
                    cloned.emit_scale = combined_tf.scale;
                    cloned.emit.start_frame = next_start + ptcl_link.start_frame;
                    cloned.emit.create_prob = ptcl_link.create_prob;
                    cloned.emit.sub_emitter_depth = next_depth;
                    cloned.binder_index = child_b_idx;
                    cloned.binder_offset = child_b_off;
                    if let Some(ov) = ptcl_link.override_life.or(el.override_life) {
                        cloned.emit_override_life = Some(ov);
                    }
                    extra_particles.push(cloned);
                }
            }
        }
        visited.push(el.target_idx);
        expand_sub_emitters(
            parsed_emits,
            raw_parsed,
            child_touched,
            extra_particles,
            binders,
            emit_binder_map,
            child,
            combined_tf,
            next_start,
            next_depth,
            visited,
        );
        visited.pop();
    }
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

fn parse_tmln_chunk(data: &[u8], start: usize, end: usize) -> (i32, Vec<(i32, i32)>) {
    let mut bn_no = -1i32;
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
                    _ => {}
                }
                if snext <= p {
                    break;
                }
                p = snext;
            }
            if enabled && item_em >= 0 {
                items.push((item_bn, item_em));
            }
            off += RECORD_LEN;
        }
    }
    (bn_no, items)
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
    let mut tx_no = -1i32;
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
            "bT1" | "bDT1" => out.affect_t1 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bT2" | "bDT2" => out.affect_t2 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bT3" | "bDT3" => out.affect_t3 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bT4" | "bDT4" => out.affect_t4 = read_i32_le(data, ps).unwrap_or(0) != 0,
            "UvSN" => out.uv_set = read_i32_le(data, ps).unwrap_or(0).max(0) as usize,
            "TBUT" => out.wrap_u = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TBVT" => out.wrap_v = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "DPow" => out.power = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    if tx_no >= 0 {
        out.tex_index = tx_no as usize;
    } else {
        out.enabled = false;
    }
    out
}

fn parse_tn_binding(data: &[u8], start: usize, end: usize) -> AvfxNormalBinding {
    let mut out = AvfxNormalBinding::default();
    let mut tx_no = -1i32;
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz = read_i32_le(data, pos + 4).unwrap_or(0).max(0) as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);
        match tag.as_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "UvSN" => out.uv_set = read_i32_le(data, ps).unwrap_or(0).max(0) as usize,
            "TBUT" => out.wrap_u = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TBVT" => out.wrap_v = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "NPow" => out.power = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    if tx_no >= 0 {
        out.tex_index = tx_no as usize;
    } else {
        out.enabled = false;
    }
    out
}

fn parse_tr_binding(data: &[u8], start: usize, end: usize) -> AvfxReflectionBinding {
    let mut out = AvfxReflectionBinding::default();
    let mut tx_no = -1i32;
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz = read_i32_le(data, pos + 4).unwrap_or(0).max(0) as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);
        match tag.as_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bUSC" => out.use_screen_copy = read_i32_le(data, ps).unwrap_or(0) != 0,
            "TCCT" => out.color_op = read_i32_le(data, ps).unwrap_or(0),
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "Rate" => out.rate = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    if tx_no >= 0 {
        out.tex_index = tx_no as usize;
    } else if !out.use_screen_copy {
        out.enabled = false;
    }
    out
}

fn parse_tp_binding(data: &[u8], start: usize, end: usize) -> AvfxPaletteBinding {
    let mut out = AvfxPaletteBinding::default();
    let mut tx_no = -1i32;
    let mut pos = start;
    while pos + 8 <= end {
        let tag = decode_tag(&data[pos..pos + 4]);
        let sz = read_i32_le(data, pos + 4).unwrap_or(0).max(0) as usize;
        let ps = pos + 8;
        let pe = (ps + sz).min(end);
        let next_pos = ps.saturating_add((sz + 3) & !3);
        match tag.as_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "TBT" => out.border_type = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "POff" => out.offset = parse_curve_1(data, ps, pe),
            _ => {}
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    if tx_no >= 0 {
        out.tex_index = tx_no as usize;
    } else {
        out.enabled = false;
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
            return read_f32_or_i32_le(data, ps).unwrap_or(-1.0);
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

fn parse_312b_item_links(data: &[u8], ips: usize, ipe: usize, crc_count: u8) -> Vec<EmitItemLink> {
    const RECORD_LEN: usize = 312;
    let mut links = Vec::new();
    let mut off = ips;
    while off + RECORD_LEN <= ipe {
        let mut enabled = true;
        let mut target = None;
        let mut count = 1u8;
        let mut ov_enb = false;
        let mut ov_life = 60.0f32;
        let mut start_frame = 0.0f32;
        let mut create_prob = 100.0f32;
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
                "CrPr" => {
                    create_prob = read_f32_or_i32_le(data, sps)
                        .unwrap_or(100.0)
                        .clamp(0.0, 100.0);
                }
                "StFr" => {
                    start_frame = read_i32_le(data, sps).unwrap_or(0).max(0) as f32;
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
        if let Some(target_idx) = target {
            links.push(EmitItemLink {
                enabled,
                target_idx,
                count,
                override_life: ov_enb.then_some(ov_life),
                start_frame,
                create_prob,
            });
        }
        off += RECORD_LEN;
    }
    links
}

fn parse_emit_chunk(data: &[u8], start: usize, end: usize) -> ParsedEmit {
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
                let (rgb, a, _, _) = parse_col_block(data, ps, pe);
                params.col_rgb = rgb;
                params.col_a = a;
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
    let ptcl_links = last_itpr
        .map(|(ips, ipe)| parse_312b_item_links(data, ips, ipe, crc_count))
        .unwrap_or_default();
    let emit_links = last_item
        .map(|(ies, iee)| parse_312b_item_links(data, ies, iee, crc_count))
        .unwrap_or_default();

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

#[expect(clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: the retail particle tag decoder covers bindings and geometry variants")]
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
    let mut rot_base_dir = 0i32;
    let mut windmill_uv_type = 0i32;
    let mut lp_st = 0i32;
    let mut lp_ed = 0i32;
    let mut life_frames = -1.0f32;
    let mut ptcl_gravity = AvfxCurve1::default();
    let mut ptcl_air_resistance = AvfxCurve1::default();
    let mut pos_curves: [AvfxCurve1; 3] = Default::default();
    let mut rot_curves: [AvfxCurve1; 3] = Default::default();
    let mut scl_curves: [AvfxCurve1; 3] = Default::default();
    let mut col_rgb = AvfxCurve3::default();
    let mut col_a = AvfxCurve1::default();
    let mut col_scla = AvfxCurve1::default();
    let mut bri_curve = AvfxCurve1::default();
    let mut model_index: Option<usize> = None;
    let mut fresnel = AvfxFresnel::default();
    let mut geom = AvfxGeomData::default();
    let mut uv_sets = Vec::new();
    let mut tc1 = AvfxTexBinding::default();
    let mut tc2 = AvfxTexBinding::default();
    let mut tc3 = AvfxTexBinding::default();
    let mut tc4 = AvfxTexBinding::default();
    let mut td = AvfxDistortionBinding::default();
    let mut tn = AvfxNormalBinding::default();
    let mut tr = AvfxReflectionBinding::default();
    let mut tp = AvfxPaletteBinding::default();
    let mut apply_tonemap = false;
    let mut soft_particle = false;
    let mut cull_mode = 0u8;
    let mut dir_light_enabled = false;
    let mut point_light_enabled = false;
    let mut gbuffer_decal = false;
    let mut use_simple = false;
    let mut parsed_simple: Option<AvfxSimpleParticle> = None;
    let mut scaling_scale = 1.0f32;
    let mut ring_fan = 1.0f32;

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
            "RBDT" => rot_base_dir = read_i32_le(data, ps).unwrap_or(0),
            "CulT" => {
                cull_mode = match read_i32_le(data, ps).unwrap_or(0) {
                    1 => 1,
                    2 => 2,
                    _ => 0, // 0 = None, 3 = Max/None (double-sided sheets)
                };
            }
            "bATM" => apply_tonemap = read_i32_le(data, ps).unwrap_or(0) != 0,
            "DsSp" => soft_particle = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bSCt" => use_simple = read_i32_le(data, ps).unwrap_or(0) != 0,
            "Smpl" => parsed_simple = Some(parse_smpl_chunk(data, ps, pe)),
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
            "Gra" => ptcl_gravity = parse_curve_1(data, ps, pe),
            "ARs" => ptcl_air_resistance = parse_curve_1(data, ps, pe),
            "Pos" => pos_curves = parse_axis_curves(data, ps, pe),
            "Rot" => rot_curves = parse_axis_curves(data, ps, pe),
            "Scl" => scl_curves = parse_axis_curves(data, ps, pe),
            "Col" => (col_rgb, col_a, col_scla, bri_curve) = parse_col_block(data, ps, pe),
            "UvSt" => uv_sets.push(parse_uvset_chunk(data, ps, pe)),
            "TC1" => tc1 = parse_tex_binding(data, ps, pe),
            "TC2" => tc2 = parse_tex_binding(data, ps, pe),
            "TC3" => tc3 = parse_tex_binding(data, ps, pe),
            "TC4" => tc4 = parse_tex_binding(data, ps, pe),
            "TD" => td = parse_td_binding(data, ps, pe),
            "TN" => tn = parse_tn_binding(data, ps, pe),
            "TR" => tr = parse_tr_binding(data, ps, pe),
            "TP" => tp = parse_tp_binding(data, ps, pe),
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
                        "WUvT" => windmill_uv_type = read_i32_le(data, sps).unwrap_or(0),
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
                        "RF" => {
                            if let Some(v) = read_f32_le(data, sps) {
                                ring_fan = v.clamp(0.05, std::f32::consts::TAU);
                            }
                        }
                        "FrsT" => fresnel.fresnel_type = read_i32_le(data, sps).unwrap_or(0),
                        "FrC" => fresnel.exp_curve = parse_curve_1(data, sps, spe),
                        "ColB" | "CEI" => {
                            let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                            if stag == "ColB" {
                                fresnel.col_begin_rgb = rgb.clone();
                                fresnel.col_begin_a = a.clone();
                            }
                            geom.col_begin_rgb = rgb;
                            geom.col_begin_a = a;
                        }
                        "ColE" | "CEO" => {
                            let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                            if stag == "ColE" {
                                fresnel.col_end_rgb = rgb.clone();
                                fresnel.col_end_a = a.clone();
                            }
                            geom.col_end_rgb = rgb;
                            geom.col_end_a = a;
                        }
                        "PnC" => {
                            geom.point_count =
                                read_i32_le(data, sps).unwrap_or(16).clamp(2, 64) as u16;
                        }
                        "bSpl" => geom.spline = read_i32_le(data, sps).unwrap_or(0) != 0,
                        "bLcl" => geom.local = read_i32_le(data, sps).unwrap_or(0) != 0,
                        "Wd" | "Wdt" | "WID" => geom.width = parse_curve_1(data, sps, spe),
                        "WdB" | "WB" => geom.width_begin = parse_curve_1(data, sps, spe),
                        "WdC" => geom.width_center = parse_curve_1(data, sps, spe),
                        "WdE" => geom.width_end = parse_curve_1(data, sps, spe),
                        "Len" => geom.length = parse_curve_1(data, sps, spe),
                        "Sft" => geom.soft_random = parse_curve_1(data, sps, spe),
                        "PCnU" => {
                            geom.disc_parts_u =
                                read_i32_le(data, sps).unwrap_or(1).clamp(1, 16) as u16;
                        }
                        "PCnV" => {
                            geom.disc_parts_v =
                                read_i32_le(data, sps).unwrap_or(24).clamp(4, 64) as u16;
                        }
                        "Ang" => geom.disc_angle = parse_curve_1(data, sps, spe),
                        "RB" => geom.disc_radius_begin = parse_curve_1(data, sps, spe),
                        "RE" => geom.disc_radius_end = parse_curve_1(data, sps, spe),
                        "HBI" => geom.disc_hbi = parse_curve_1(data, sps, spe),
                        "HEI" => geom.disc_hei = parse_curve_1(data, sps, spe),
                        "HBO" => geom.disc_hbo = parse_curve_1(data, sps, spe),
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

    let has_any_tex = tc1.enabled
        || tc2.enabled
        || tc3.enabled
        || tc4.enabled
        || tn.enabled
        || tr.enabled
        || tp.enabled
        || (matches!(prvt, 5 | 13)
            && model_index.is_some()
            && (fresnel.fresnel_type != 0 || prvt == 13))
        || matches!(prvt, 3 | 4 | 6 | 11 | 12);
    if !has_any_tex {
        return None;
    }

    let chosen_tex = if tc1.enabled && tc1.use_screen_copy {
        String::new()
    } else if tc1.enabled {
        textures.get(tc1.tex_index).cloned()?
    } else if tc2.enabled {
        textures.get(tc2.tex_index).cloned()?
    } else if tc3.enabled {
        textures.get(tc3.tex_index).cloned().unwrap_or_default()
    } else {
        String::new()
    };
    let tc2_texture_path = tc2.enabled.then(|| textures.get(tc2.tex_index).cloned()).flatten();
    let tc3_texture_path = tc3.enabled.then(|| textures.get(tc3.tex_index).cloned()).flatten();
    let tc4_texture_path = tc4.enabled.then(|| textures.get(tc4.tex_index).cloned()).flatten();
    let td_texture_path = td.enabled.then(|| textures.get(td.tex_index).cloned()).flatten();
    let tn_texture_path = tn.enabled.then(|| textures.get(tn.tex_index).cloned()).flatten();
    let tr_texture_path = if tr.enabled && !tr.use_screen_copy {
        textures.get(tr.tex_index).cloned()
    } else {
        None
    };
    let tp_texture_path = tp.enabled.then(|| textures.get(tp.tex_index).cloned()).flatten();

    let kind = match prvt {
        2 => AvfxParticleKind::Windmill,
        3 => AvfxParticleKind::Line,
        4 => AvfxParticleKind::Laser,
        5 | 13 => match model_index {
            Some(mi) if mi < model_count => AvfxParticleKind::Model {
                model_index: mi,
                is_light_model: prvt == 13,
            },
            _ => return None,
        },
        6 => AvfxParticleKind::Polyline,
        8 => AvfxParticleKind::Quad,
        10 => AvfxParticleKind::Decal {
            gbuffer_decal,
            scaling_scale: scaling_scale.to_bits(),
        },
        11 => AvfxParticleKind::DecalRing {
            scaling_scale: scaling_scale.to_bits(),
            ring_fan: ring_fan.to_bits(),
        },
        12 => AvfxParticleKind::Disc,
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
        AvfxParticleKind::Model { .. }
        | AvfxParticleKind::Decal { .. }
        | AvfxParticleKind::DecalRing { .. } => 1,
        AvfxParticleKind::Windmill => {
            if life_frames <= 1.0 && parsed_simple.is_none() {
                1
            } else {
                3
            }
        }
        _ => {
            if prvt == 1 {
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
        tc3_texture_path,
        tc4_texture_path,
        td_texture_path,
        tn_texture_path,
        tr_texture_path,
        tp_texture_path,
        tc1,
        tc2,
        tc3,
        tc4,
        td,
        tn,
        tr,
        tp,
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
        rot_base_dir,
        windmill_uv_type,
        count,
        blend_mode: rmt,
        blend_kind,
        fresnel,
        life_frames,
        loop_end_frames,
        ptcl_gravity,
        ptcl_air_resistance,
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
        emit: AvfxEmitterParams::default(),
        geom,
        simple: if use_simple { parsed_simple } else { None },
        binder_index: None,
        binder_offset: [0.0; 3],
    })
}

fn parse_smpl_chunk(data: &[u8], start: usize, end: usize) -> AvfxSimpleParticle {
    let mut out = AvfxSimpleParticle::default();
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
            "CCnt" => out.create_count = read_i32_le(data, ps).unwrap_or(16).clamp(1, 48) as u16,
            "CrI" => out.create_interval = read_i32_le(data, ps).unwrap_or(2).max(1) as f32,
            "CrIR" => out.create_interval_rand = read_i32_le(data, ps).unwrap_or(0).max(0) as f32,
            "CrIC" => {
                out.create_interval_count = read_i32_le(data, ps).unwrap_or(1).clamp(1, 8) as u8;
            }
            "CrIL" => {
                out.life_frames = (read_i32_le(data, ps).unwrap_or(30) as f32).clamp(2.0, 300.0);
            }
            "CrAX" => out.area[0] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
            "CrAY" => out.area[1] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
            "CrAZ" => out.area[2] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
            "CAX" => out.vel_damp[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
            "CAY" => out.vel_damp[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
            "CAZ" => out.vel_damp[2] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
            "CGX" => out.gravity[0] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
            "CGY" => out.gravity[1] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
            "CGZ" => out.gravity[2] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
            "SBX" => out.scale_begin[0] = read_f32_le(data, ps).unwrap_or(0.1).abs().clamp(0.0, 8.0),
            "SBY" => out.scale_begin[1] = read_f32_le(data, ps).unwrap_or(0.1).abs().clamp(0.0, 8.0),
            "SEX" => out.scale_end[0] = read_f32_le(data, ps).unwrap_or(0.2).abs().clamp(0.0, 8.0),
            "SEY" => out.scale_end[1] = read_f32_le(data, ps).unwrap_or(0.2).abs().clamp(0.0, 8.0),
            "SC" => out.scale_curve = read_f32_le(data, ps).unwrap_or(0.5).clamp(0.0, 4.0),
            "SRX0" => out.scale_rand_x[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
            "SRX1" => out.scale_rand_x[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
            "SRY0" => out.scale_rand_y[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
            "SRY1" => out.scale_rand_y[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
            "RBZ" => out.rot_begin_z = read_f32_le(data, ps).unwrap_or(0.0),
            "RAZ" => out.rot_add_z = read_f32_le(data, ps).unwrap_or(0.0),
            "RVZ" => out.rot_vel_z = read_f32_le(data, ps).unwrap_or(0.0),
            "VMin" => out.vel_min = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
            "VMax" => out.vel_max = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
            "SIDT" => out.inject_dir_type = read_i32_le(data, ps).unwrap_or(0),
            "IRD0" => out.inject_rad[0] = read_f32_le(data, ps).unwrap_or(0.0),
            "IRD1" => out.inject_rad[1] = read_f32_le(data, ps).unwrap_or(0.0),
            "IJMN" => out.inject_model_index = read_i32_le(data, ps).unwrap_or(-1),
            "UvCU" => out.uv_cell_u = read_i32_le(data, ps).unwrap_or(1).clamp(1, 16) as u8,
            "UvCV" => out.uv_cell_v = read_i32_le(data, ps).unwrap_or(1).clamp(1, 16) as u8,
            "UvIv" => out.uv_interval = (read_i32_le(data, ps).unwrap_or(1) as f32).max(1.0),
            "Cols" if pe.saturating_sub(ps) >= 16 => {
                for i in 0..4 {
                    let b = ps + i * 4;
                    out.colors[i] = [
                        f32::from(data[b]) / 255.0,
                        f32::from(data[b + 1]) / 255.0,
                        f32::from(data[b + 2]) / 255.0,
                        f32::from(data[b + 3]) / 255.0,
                    ];
                }
            }
            "Frms" if pe.saturating_sub(ps) >= 8 => {
                for i in 0..4 {
                    out.frames[i] = f32::from(read_u16_le(data, ps + i * 2).unwrap_or(0));
                }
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
