use super::{decode_tag, read_bool_any, read_f32_le, read_i32_le, read_u16_le};
use crate::assets::avfx::AvfxSimpleParticle;

pub(super) fn parse_smpl_chunk(data: &[u8], start: usize, end: usize) -> AvfxSimpleParticle {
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
        if !apply_smpl_motion_tag(&mut out, tag.as_str(), data, ps, pe) {
            apply_smpl_visual_tag(&mut out, tag.as_str(), data, ps, pe);
        }
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    out
}

fn apply_smpl_motion_tag(
    out: &mut AvfxSimpleParticle,
    tag: &str,
    data: &[u8],
    ps: usize,
    pe: usize,
) -> bool {
    match tag {
        "CCnt" => out.create_count = read_i32_le(data, ps).unwrap_or(16).clamp(1, 48) as u16,
        "CrI" => out.create_interval = read_i32_le(data, ps).unwrap_or(2).max(1) as f32,
        "CrIR" => out.create_interval_rand = read_i32_le(data, ps).unwrap_or(0).max(0) as f32,
        "CrIC" => out.create_interval_count = read_i32_le(data, ps).unwrap_or(1).clamp(1, 8) as u8,
        "bCrN" => out.create_new = read_bool_any(data, ps, pe.saturating_sub(ps)).unwrap_or(true),
        "CrIL" => out.life_frames = (read_i32_le(data, ps).unwrap_or(30) as f32).clamp(2.0, 300.0),
        "CrAX" => out.area[0] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
        "CrAY" => out.area[1] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
        "CrAZ" => out.area[2] = read_f32_le(data, ps).unwrap_or(0.0).abs().clamp(0.0, 16.0),
        "CAX" => out.vel_damp[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
        "CAY" => out.vel_damp[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
        "CAZ" => out.vel_damp[2] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.0, 1.0),
        "CGX" => out.gravity[0] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
        "CGY" => out.gravity[1] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
        "CGZ" => out.gravity[2] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
        "VMin" => out.vel_min = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
        "VMax" => out.vel_max = read_f32_le(data, ps).unwrap_or(0.0).clamp(-2.0, 2.0),
        "SIPT" => out.inject_pos_type = read_i32_le(data, ps).unwrap_or(0),
        "SIDT" => out.inject_dir_type = read_i32_le(data, ps).unwrap_or(0),
        "IRD0" => out.inject_rad[0] = read_f32_le(data, ps).unwrap_or(0.0),
        "IRD1" => out.inject_rad[1] = read_f32_le(data, ps).unwrap_or(0.0),
        "IJMN" => out.inject_model_index = read_i32_le(data, ps).unwrap_or(-1),
        _ => return false,
    }
    true
}

fn apply_smpl_visual_tag(
    out: &mut AvfxSimpleParticle,
    tag: &str,
    data: &[u8],
    ps: usize,
    pe: usize,
) {
    match tag {
        "SBX" => out.scale_begin[0] = read_f32_le(data, ps).unwrap_or(0.1).abs().clamp(0.0, 8.0),
        "SBY" => out.scale_begin[1] = read_f32_le(data, ps).unwrap_or(0.1).abs().clamp(0.0, 8.0),
        "SEX" => out.scale_end[0] = read_f32_le(data, ps).unwrap_or(0.2).abs().clamp(0.0, 8.0),
        "SEY" => out.scale_end[1] = read_f32_le(data, ps).unwrap_or(0.2).abs().clamp(0.0, 8.0),
        "SC" => out.scale_curve = read_f32_le(data, ps).unwrap_or(0.5).clamp(0.0, 4.0),
        "SRX0" => out.scale_rand_x[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
        "SRX1" => out.scale_rand_x[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
        "SRY0" => out.scale_rand_y[0] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
        "SRY1" => out.scale_rand_y[1] = read_f32_le(data, ps).unwrap_or(1.0).clamp(0.1, 4.0),
        "bSRL" => {
            out.scale_rand_link = read_bool_any(data, ps, pe.saturating_sub(ps)).unwrap_or(false);
        }
        "bBnP" => {
            out.bind_parent = read_bool_any(data, ps, pe.saturating_sub(ps)).unwrap_or(true);
        }
        "bSnP" => {
            out.scale_on_parent = read_bool_any(data, ps, pe.saturating_sub(ps)).unwrap_or(true);
        }
        "bRUV" => {
            out.random_uv_flip = read_bool_any(data, ps, pe.saturating_sub(ps)).unwrap_or(false);
        }
        "PvtX" => out.pivot[0] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-4.0, 4.0),
        "PvtY" => out.pivot[1] = read_f32_le(data, ps).unwrap_or(0.0).clamp(-4.0, 4.0),
        "RIZ" => out.rot_init_z = read_f32_le(data, ps).unwrap_or(0.0),
        "RBZ" => out.rot_begin_z = read_f32_le(data, ps).unwrap_or(0.0),
        "RAZ" => out.rot_add_z = read_f32_le(data, ps).unwrap_or(0.0),
        "RVZ" => out.rot_vel_z = read_f32_le(data, ps).unwrap_or(0.0),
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
}
