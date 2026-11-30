use super::{EmitItemLink, decode_tag, read_f32_or_i32_le, read_i32_le};

const RECORD_LEN: usize = 312;

/// The last ItEm can be a snapshot of both tables. Only split a verified ItPr prefix.
pub(super) fn split_emit_link_tables<'a>(
    particle_count: Option<usize>,
    emitter_count: Option<usize>,
    particles: &[u8],
    emitters: &'a [u8],
) -> (&'a [u8], bool) {
    let exact = |count: Option<usize>, bytes: &[u8]| {
        count.and_then(|n| n.checked_mul(RECORD_LEN)) == Some(bytes.len())
    };
    if !exact(particle_count, particles) {
        return (emitters, false);
    }
    if exact(emitter_count, emitters) {
        return (emitters, true);
    }
    if let Some(children) = emitters.strip_prefix(particles)
        && exact(emitter_count, children)
    {
        return (children, true);
    }
    (emitters, false)
}

pub(super) fn parse_312b_item_links(data: &[u8], crc_count: u8) -> Vec<EmitItemLink> {
    let mut links = Vec::new();
    for data in data.chunks_exact(RECORD_LEN) {
        let mut enabled = true;
        let mut target = None;
        let mut authored_count = 1;
        let mut ov_enb = false;
        let mut spawn_on_start = false;
        let mut color_inheritance = super::super::ColorInheritance::None;
        let mut variation = 0;
        let mut ov_life = 60.0f32;
        let mut start_frame = 0.0f32;
        let mut create_prob = 100.0f32;
        let mut p = 0;
        let rend = RECORD_LEN;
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
                "PICo" => {
                    color_inheritance = super::super::ColorInheritance::from_tag(
                        read_i32_le(data, sps).unwrap_or(0),
                    );
                }
                "CrTm" => spawn_on_start = read_i32_le(data, sps) == Some(1),
                "CrCn" => authored_count = read_i32_le(data, sps).unwrap_or(1),
                "CrPr" => {
                    create_prob = read_f32_or_i32_le(data, sps)
                        .unwrap_or(100.0)
                        .clamp(0.0, 100.0);
                }
                "StFr" => {
                    start_frame = read_i32_le(data, sps).unwrap_or(0).max(0) as f32;
                }
                "bOvr" => ov_enb = read_i32_le(data, sps).unwrap_or(0) != 0,
                "OvrR" => variation = read_i32_le(data, sps).unwrap_or(0).max(0) as u32,
                "OvrV" => {
                    if let Some(v) = read_i32_le(data, sps) {
                        ov_life = v as f32;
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
            let count = if !spawn_on_start && authored_count <= 0 {
                crc_count
            } else {
                authored_count.clamp(0, 8) as u8
            };
            links.push(EmitItemLink {
                enabled,
                target_idx,
                count,
                color_inheritance,
                spawn_on_start,
                override_life: ov_enb.then_some(ov_life),
                override_variation: variation,
                start_frame,
                create_prob,
            });
        }
    }
    links
}
