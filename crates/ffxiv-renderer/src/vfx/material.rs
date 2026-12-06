use crate::assets::avfx::{AvfxBlendMode, AvfxParticleDesc, AvfxUvSet};
fn eval_uv_set(uv_sets: &[AvfxUvSet], idx: usize, frame: f32) -> [f32; 4] {
    let Some(uv) = uv_sets.get(idx) else {
        return [1.0, 1.0, 0.0, 0.0];
    };
    let sx = uv.scale_x.eval(frame, 1.0);
    let sy = uv.scale_y.eval(frame, 1.0);
    let ox = uv.scroll_x.eval(frame, 0.0);
    let oy = uv.scroll_y.eval(frame, 0.0);
    [sx, sy, ox, oy]
}

pub(super) fn blend_sort_rank(kind: AvfxBlendMode) -> u8 {
    match kind {
        AvfxBlendMode::Opaque | AvfxBlendMode::Alpha => 0,
        AvfxBlendMode::Multiply
        | AvfxBlendMode::InverseDestination
        | AvfxBlendMode::Min
        | AvfxBlendMode::Max => 1,
        AvfxBlendMode::Subtract => 2,
        AvfxBlendMode::Screen => 3,
        AvfxBlendMode::Additive => 4,
    }
}

fn eval_uv_rot(uv_sets: &[AvfxUvSet], idx: usize, frame: f32) -> (f32, f32) {
    let Some(uv) = uv_sets.get(idx) else {
        return (1.0, 0.0);
    };
    let (s, c) = uv.rot.eval(frame, 0.0).sin_cos();
    (c, s)
}

pub(crate) fn eval_fresnel_params(
    desc: &AvfxParticleDesc,
    frame: f32,
    is_model: bool,
) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let blend_enc = match desc.render.blend_kind {
        AvfxBlendMode::Alpha
        | AvfxBlendMode::Opaque
        | AvfxBlendMode::Min
        | AvfxBlendMode::Max
        | AvfxBlendMode::InverseDestination => 0.0,
        AvfxBlendMode::Additive | AvfxBlendMode::Subtract => 1.0,
        AvfxBlendMode::Screen => 2.0,
        AvfxBlendMode::Multiply => 3.0,
    };
    let fresnel = &desc.render.fresnel;
    if is_model && fresnel.fresnel_type != 0 {
        let exp = fresnel.exp_curve.eval(frame, 1.0).clamp(0.05, 16.0);
        let c_b = fresnel.col_begin_rgb.eval(frame, [1.0, 1.0, 1.0]);
        let a_b = fresnel.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
        let c_e = fresnel.col_end_rgb.eval(frame, [1.0, 1.0, 1.0]);
        let a_e = fresnel.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
        // Retail `lerp(edge, center, pow(|N.V|, exp))`: ColB at |N.V|=0 (edge), ColE at |N.V|=1 (center).
        (
            [c_b[0].max(0.0), c_b[1].max(0.0), c_b[2].max(0.0), a_b],
            [c_e[0].max(0.0), c_e[1].max(0.0), c_e[2].max(0.0), a_e],
            [exp, 1.0, blend_enc, 0.0],
        )
    } else {
        ([1.0; 4], [1.0; 4], [1.0, 0.0, blend_enc, 0.0])
    }
}

pub(super) struct FxParamsEval {
    pub(super) uv1_st: [f32; 4],
    pub(super) uv2_st: [f32; 4],
    pub(super) uvd_st: [f32; 4],
    pub(super) uv_rot: [f32; 4],
    pub(super) fx_params: [f32; 4],
}

pub(super) fn eval_fx_params(
    desc: &AvfxParticleDesc,
    has_tc2: bool,
    has_td: bool,
    frame: f32,
    is_model: bool,
) -> FxParamsEval {
    let tc1 = &desc.textures.tc[0].binding;
    let tc2 = &desc.textures.tc[1].binding;
    let td = &desc.textures.td.binding;
    let uv1_st = eval_uv_set(&desc.textures.uv_sets, tc1.uv_set, frame);
    let uv2_st = eval_uv_set(&desc.textures.uv_sets, tc2.uv_set, frame);
    let uvd_st = eval_uv_set(&desc.textures.uv_sets, td.uv_set, frame);
    let (cos1, sin1) = eval_uv_rot(&desc.textures.uv_sets, tc1.uv_set, frame);
    let (cos2, sin2) = eval_uv_rot(&desc.textures.uv_sets, tc2.uv_set, frame);

    let tc2_mode = if tc2.enabled && has_tc2 {
        if tc2.color_op == 2 {
            2.0
        } else if tc2.color_op != 0 {
            1.0
        } else {
            3.0
        }
    } else {
        0.0
    };
    let dist_power = if td.enabled && has_td {
        (td.power.eval(frame, 0.08).abs() * 0.18).clamp(0.0, 0.35)
    } else {
        0.0
    };
    let mut dist_flags = 0u32;
    if td.affect_t1 {
        dist_flags |= 1;
    }
    if td.affect_t2 {
        dist_flags |= 2;
    }
    if desc.render.additive {
        dist_flags |= 4;
    }
    if is_model {
        dist_flags |= 8;
    }
    let mut c2a_flags = 0u32;
    if tc1.color_to_alpha {
        c2a_flags |= 16;
    } else if desc.render.additive && tc1.alpha_op == 0 {
        c2a_flags |= 1;
    }
    if tc2.color_to_alpha {
        c2a_flags |= 2;
    }
    if tc2.enabled && tc2.alpha_op == 0 {
        c2a_flags |= 4;
    }
    if tc1.color_op == 0 {
        c2a_flags |= 8;
    }
    FxParamsEval {
        uv1_st,
        uv2_st,
        uvd_st,
        uv_rot: [cos1, sin1, cos2, sin2],
        fx_params: [tc2_mode, dist_power, dist_flags as f32, c2a_flags as f32],
    }
}

/// Curve values of one UV set at one frame. Quads evaluate them once and map every corner
/// offset with [`UvSetEval::apply`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct UvSetEval {
    /// `(scale_x, scale_y, scroll_x, scroll_y, sin, cos)`; `None` when the set is missing.
    params: Option<[f32; 6]>,
}

impl UvSetEval {
    pub(super) fn new(uv_sets: &[AvfxUvSet], idx: usize, frame: f32) -> Self {
        let params = uv_sets.get(idx).map(|uv| {
            let sx = uv.scale_x.eval(frame, 1.0);
            let sy = uv.scale_y.eval(frame, 1.0);
            let ox = uv.scroll_x.eval(frame, 0.0);
            let oy = uv.scroll_y.eval(frame, 0.0);
            let rot = uv.rot.eval(frame, 0.0);
            let (sin_r, cos_r) = rot.sin_cos();
            [sx, sy, ox, oy, sin_r, cos_r]
        });
        Self { params }
    }

    /// UV of the corner offset `(du, dv)` (each in `-0.5..=0.5`).
    pub(super) fn apply(&self, du: f32, dv: f32) -> [f32; 2] {
        let Some([sx, sy, ox, oy, sin_r, cos_r]) = self.params else {
            return [du + 0.5, dv + 0.5];
        };
        let x = du * sx;
        let y = dv * sy;
        [
            cos_r * x - sin_r * y + 0.5 + ox,
            sin_r * x + cos_r * y + 0.5 + oy,
        ]
    }
}
