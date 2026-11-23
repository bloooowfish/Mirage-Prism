use super::{EmitItemLink, decode_tag, read_f32_or_i32_le, read_i32_le};

pub(super) fn parse_312b_item_links(
    data: &[u8],
    ips: usize,
    ipe: usize,
    crc_count: u8,
) -> Vec<EmitItemLink> {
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
