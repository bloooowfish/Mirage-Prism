use super::simple::parse_smpl_chunk;
use super::{
    decode_tag, parse_axis_curves, parse_curve_1, parse_curve_3, parse_life_frames, read_bool_any,
    read_f32_le, read_i32_le, read_index_any,
};
use crate::assets::avfx::{
    AvfxBlendMode, AvfxCurve1, AvfxCurve3, AvfxDistortionBinding, AvfxEmitterParams, AvfxFresnel,
    AvfxGeomData, AvfxNormalBinding, AvfxPaletteBinding, AvfxParticleDesc, AvfxParticleKind,
    AvfxReflectionBinding, AvfxSimpleParticle, AvfxTexBinding, AvfxUvSet, ColorVariation,
    bucket_from_avfx_layer,
};

pub(super) struct ParticleRootContext<'a> {
    pub(super) textures: &'a [String],
    pub(super) model_count: usize,
    pub(super) default_draw_layer: i32,
    pub(super) dir_light_source_type: u8,
    pub(super) point_light1_source: u8,
    pub(super) point_light2_source: u8,
    pub(super) soft_particle_fade_range: f32,
}

pub(super) fn parse_ptcl_chunk(
    data: &[u8],
    start: usize,
    end: usize,
    ctx: &ParticleRootContext<'_>,
) -> Option<AvfxParticleDesc> {
    let mut b = PtclBuilder::new(ctx.default_draw_layer);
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
        b.parse_tag(tag.as_str(), data, ps, pe);
        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }
    b.finish(ctx)
}

struct PtclBuilder {
    prvt: i32,
    rmt: i32,
    depth_offset: f32,
    draw_layer: i32,
    has_draw_layer: bool,
    rot_base_dir: i32,
    windmill_uv_type: i32,
    lp_st: i32,
    lp_ed: i32,
    life_frames: f32,
    ptcl_gravity: AvfxCurve1,
    ptcl_air_resistance: AvfxCurve1,
    pos_curves: [AvfxCurve1; 3],
    rot_curves: [AvfxCurve1; 3],
    scl_curves: [AvfxCurve1; 3],
    col_rgb: AvfxCurve3,
    col_a: AvfxCurve1,
    col_scla: AvfxCurve1,
    bri_curve: AvfxCurve1,
    model_index: Option<usize>,
    morph_model_indices: Vec<usize>,
    morph_curve: AvfxCurve1,
    fresnel: AvfxFresnel,
    geom: AvfxGeomData,
    uv_sets: Vec<AvfxUvSet>,
    uv_set_count: Option<u8>,
    tc1: AvfxTexBinding,
    tc2: AvfxTexBinding,
    tc3: AvfxTexBinding,
    tc4: AvfxTexBinding,
    td: AvfxDistortionBinding,
    tn: AvfxNormalBinding,
    tr: AvfxReflectionBinding,
    tp: AvfxPaletteBinding,
    apply_tonemap: bool,
    color_variation: Option<Box<ColorVariation>>,
    soft_particle: bool,
    depth_write: bool,
    depth_test: bool,
    cull_mode: u8,
    lighting_enabled: bool,
    dir_light_flag: bool,
    point_light_flag: bool,
    gbuffer_decal: bool,
    use_simple: bool,
    parsed_simple: Option<AvfxSimpleParticle>,
    scaling_scale: f32,
    ring_fan: f32,
}

impl PtclBuilder {
    fn new(default_draw_layer: i32) -> Self {
        Self {
            prvt: 0,
            rmt: 0,
            depth_offset: 0.0,
            draw_layer: default_draw_layer,
            has_draw_layer: false,
            rot_base_dir: 0,
            windmill_uv_type: 0,
            lp_st: 0,
            lp_ed: 0,
            life_frames: -1.0,
            ptcl_gravity: AvfxCurve1::default(),
            ptcl_air_resistance: AvfxCurve1::default(),
            pos_curves: Default::default(),
            rot_curves: Default::default(),
            scl_curves: Default::default(),
            col_rgb: AvfxCurve3::default(),
            col_a: AvfxCurve1::default(),
            col_scla: AvfxCurve1::default(),
            bri_curve: AvfxCurve1::default(),
            model_index: None,
            morph_model_indices: Vec::new(),
            morph_curve: AvfxCurve1::default(),
            fresnel: AvfxFresnel::default(),
            geom: AvfxGeomData::default(),
            uv_sets: Vec::new(),
            uv_set_count: None,
            tc1: AvfxTexBinding::default(),
            tc2: AvfxTexBinding::default(),
            tc3: AvfxTexBinding::default(),
            tc4: AvfxTexBinding::default(),
            td: AvfxDistortionBinding::default(),
            tn: AvfxNormalBinding::default(),
            tr: AvfxReflectionBinding::default(),
            tp: AvfxPaletteBinding::default(),
            apply_tonemap: false,
            color_variation: None,
            soft_particle: false,
            depth_write: false,
            depth_test: true,
            cull_mode: 0,
            lighting_enabled: false,
            dir_light_flag: false,
            point_light_flag: false,
            gbuffer_decal: false,
            use_simple: false,
            parsed_simple: None,
            scaling_scale: 1.0,
            ring_fan: 1.0,
        }
    }

    fn parse_tag(&mut self, tag: &str, data: &[u8], ps: usize, pe: usize) {
        if self.parse_state_tag(tag, data, ps, pe) {
            return;
        }
        match tag {
            "Pos" => self.pos_curves = parse_axis_curves(data, ps, pe),
            "Rot" => self.rot_curves = parse_axis_curves(data, ps, pe),
            "Scl" => self.scl_curves = parse_axis_curves(data, ps, pe),
            "Col" => {
                (self.col_rgb, self.col_a, self.col_scla, self.bri_curve) =
                    parse_col_block(data, ps, pe);
                self.color_variation = parse_color_variation(data, ps, pe);
            }
            "UvSt" => self.uv_sets.push(parse_uvset_chunk(data, ps, pe)),
            "TC1" => self.tc1 = parse_tex_binding(data, ps, pe),
            "TC2" => self.tc2 = parse_tex_binding(data, ps, pe),
            "TC3" => self.tc3 = parse_tex_binding(data, ps, pe),
            "TC4" => self.tc4 = parse_tex_binding(data, ps, pe),
            "TD" => self.td = parse_td_binding(data, ps, pe),
            "TN" => self.tn = parse_tn_binding(data, ps, pe),
            "TR" => self.tr = parse_tr_binding(data, ps, pe),
            "TP" => self.tp = parse_tp_binding(data, ps, pe),
            "Data" => self.parse_data_block(data, ps, pe),
            _ => {}
        }
    }

    fn parse_state_tag(&mut self, tag: &str, data: &[u8], ps: usize, pe: usize) -> bool {
        let sz = pe.saturating_sub(ps);
        match tag {
            "PrVT" => self.prvt = read_i32_le(data, ps).unwrap_or(0),
            "RMT" => self.rmt = read_i32_le(data, ps).unwrap_or(0),
            "RBDT" => self.rot_base_dir = read_i32_le(data, ps).unwrap_or(0),
            "CulT" => {
                self.cull_mode = match read_i32_le(data, ps).unwrap_or(0) {
                    1 => 1,
                    2 => 2,
                    _ => 0,
                };
            }
            "bATM" => self.apply_tonemap = read_bool_any(data, ps, sz).unwrap_or(false),
            "DsDt" => self.depth_test = read_bool_any(data, ps, sz).unwrap_or(true),
            "DsDw" => self.depth_write = read_bool_any(data, ps, sz).unwrap_or(false),
            "DsSp" => self.soft_particle = read_bool_any(data, ps, sz).unwrap_or(false),
            "bSCt" => self.use_simple = read_bool_any(data, ps, sz).unwrap_or(false),
            "UvSN" => {
                if let Some(cnt) = read_index_any(data, ps, sz) {
                    self.uv_set_count = Some(cnt.min(4) as u8);
                }
            }
            "Smpl" => self.parsed_simple = Some(parse_smpl_chunk(data, ps, pe)),
            "DpOf" => self.depth_offset = read_f32_le(data, ps).unwrap_or(0.0),
            "DrLy" | "PrLy" => {
                if let Some(dl) = read_i32_le(data, ps)
                    && (!self.has_draw_layer || dl != 0)
                {
                    self.draw_layer = dl;
                    self.has_draw_layer = true;
                }
            }
            "LpSt" => self.lp_st = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => self.lp_ed = read_i32_le(data, ps).unwrap_or(0),
            "Life" => self.life_frames = parse_life_frames(data, ps, pe),
            "Gra" => self.ptcl_gravity = parse_curve_1(data, ps, pe),
            "ARs" => self.ptcl_air_resistance = parse_curve_1(data, ps, pe),
            _ => return false,
        }
        true
    }

    fn parse_data_block(&mut self, data: &[u8], start: usize, end: usize) {
        let mut sp = start;
        while sp + 8 <= end {
            let stag = decode_tag(&data[sp..sp + 4]);
            let ssz_i = read_i32_le(data, sp + 4).unwrap_or(0);
            if ssz_i < 0 {
                break;
            }
            let ssz = ssz_i as usize;
            let sps = sp + 8;
            let spe = (sps + ssz).min(end);
            let snext = sps.saturating_add((ssz + 3) & !3);
            if !self.parse_data_core_tag(stag.as_str(), data, sps, spe, ssz) {
                self.parse_data_geom_tag(stag.as_str(), data, sps, spe);
            }
            if snext <= sp {
                break;
            }
            sp = snext;
        }
    }

    fn parse_data_core_tag(
        &mut self,
        tag: &str,
        data: &[u8],
        sps: usize,
        spe: usize,
        ssz: usize,
    ) -> bool {
        match tag {
            "MdNo" => {
                // Retail `0x1403A2FAB`: `PrVT=5` Model `Data.MdNo` stores 1..=8 raw signed-byte
                // model indices (`i8 >= 0`) for morph targets.
                let slice = data.get(sps..spe).unwrap_or_default();
                if self.prvt == 5 && (1..=8).contains(&slice.len()) {
                    self.morph_model_indices.clear();
                    for &b in slice {
                        if b < 0x80 {
                            self.morph_model_indices.push(usize::from(b));
                        }
                    }
                    if let Some(&first) = self.morph_model_indices.first() {
                        self.model_index = Some(first);
                    }
                } else if let Some(mi) = read_index_any(data, sps, ssz) {
                    self.model_index = Some(mi);
                }
            }
            "MNO" => {
                if let Some(mi) = read_index_any(data, sps, ssz) {
                    self.model_index = Some(mi);
                }
            }
            "Moph" => self.morph_curve = parse_curve_1(data, sps, spe),
            "WUvT" => self.windmill_uv_type = read_i32_le(data, sps).unwrap_or(0),
            "bLgt" => self.lighting_enabled |= read_bool_any(data, sps, ssz).unwrap_or(false),
            "DLT" => self.dir_light_flag |= read_i32_le(data, sps).unwrap_or(0) != 0,
            "PLT" => self.point_light_flag |= read_i32_le(data, sps).unwrap_or(0) != 0,
            "DDTT" => self.gbuffer_decal = read_bool_any(data, sps, ssz).unwrap_or(false),
            "SS" => {
                if let Some(v) = read_f32_le(data, sps)
                    && v > 0.0
                {
                    self.scaling_scale = v.clamp(0.05, 16.0);
                }
            }
            "RF" => {
                if let Some(v) = read_f32_le(data, sps) {
                    self.ring_fan = v.clamp(0.05, std::f32::consts::TAU);
                }
            }
            "FrsT" => self.fresnel.fresnel_type = read_i32_le(data, sps).unwrap_or(0),
            "FrC" => self.fresnel.exp_curve = parse_curve_1(data, sps, spe),
            "ColB" | "CEI" => {
                let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                if tag == "ColB" {
                    self.fresnel.col_begin_rgb = rgb.clone();
                    self.fresnel.col_begin_a = a.clone();
                }
                self.geom.col_begin_rgb = rgb;
                self.geom.col_begin_a = a;
            }
            "ColE" | "CEO" => {
                let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                if tag == "ColE" {
                    self.fresnel.col_end_rgb = rgb.clone();
                    self.fresnel.col_end_a = a.clone();
                }
                self.geom.col_end_rgb = rgb;
                self.geom.col_end_a = a;
            }
            _ => return false,
        }
        true
    }

    fn parse_data_geom_tag(&mut self, tag: &str, data: &[u8], sps: usize, spe: usize) {
        let ssz = spe.saturating_sub(sps);
        match tag {
            "PnC" => {
                self.geom.point_count = read_i32_le(data, sps).unwrap_or(16).clamp(2, 64) as u16;
            }
            "bSpl" => self.geom.spline = read_bool_any(data, sps, ssz).unwrap_or(false),
            "bLcl" => self.geom.local = read_bool_any(data, sps, ssz).unwrap_or(false),
            "Wd" | "Wdt" | "WID" => self.geom.width = parse_curve_1(data, sps, spe),
            "WdB" | "WB" => self.geom.width_begin = parse_curve_1(data, sps, spe),
            "WdC" => self.geom.width_center = parse_curve_1(data, sps, spe),
            "WdE" => self.geom.width_end = parse_curve_1(data, sps, spe),
            "Len" => self.geom.length = parse_curve_1(data, sps, spe),
            "Sft" => self.geom.soft_random = parse_curve_1(data, sps, spe),
            "PCnU" => {
                self.geom.disc_parts_u = read_i32_le(data, sps).unwrap_or(1).clamp(1, 16) as u16;
            }
            "PCnV" => {
                self.geom.disc_parts_v = read_i32_le(data, sps).unwrap_or(24).clamp(4, 64) as u16;
            }
            "Ang" => self.geom.disc_angle = parse_curve_1(data, sps, spe),
            "RB" => self.geom.disc_radius_begin = parse_curve_1(data, sps, spe),
            "RE" => self.geom.disc_radius_end = parse_curve_1(data, sps, spe),
            "HBI" => self.geom.disc_hbi = parse_curve_1(data, sps, spe),
            "HEI" => self.geom.disc_hei = parse_curve_1(data, sps, spe),
            "HBO" => self.geom.disc_hbo = parse_curve_1(data, sps, spe),
            _ => {}
        }
    }

    fn has_renderable_source(&self) -> bool {
        self.tc1.enabled
            || self.tc2.enabled
            || self.tc3.enabled
            || self.tc4.enabled
            || self.tn.enabled
            || self.tr.enabled
            || self.tp.enabled
            || (matches!(self.prvt, 5 | 13)
                && self.model_index.is_some()
                && (self.fresnel.fresnel_type != 0 || self.prvt == 13))
            || matches!(self.prvt, 3 | 4 | 6 | 11 | 12)
    }

    fn resolve_kind(&self, model_count: usize) -> Option<AvfxParticleKind> {
        Some(match self.prvt {
            2 => AvfxParticleKind::Windmill,
            3 => AvfxParticleKind::Line,
            4 => AvfxParticleKind::Laser,
            5 | 13 => match self.model_index {
                Some(mi) if mi < model_count => AvfxParticleKind::Model {
                    model_index: mi,
                    is_light_model: self.prvt == 13,
                },
                _ => return None,
            },
            6 => AvfxParticleKind::Polyline,
            8 => AvfxParticleKind::Quad,
            10 => AvfxParticleKind::Decal {
                gbuffer_decal: self.gbuffer_decal,
                scaling_scale: self.scaling_scale.to_bits(),
            },
            11 => AvfxParticleKind::DecalRing {
                scaling_scale: self.scaling_scale.to_bits(),
                ring_fan: self.ring_fan.to_bits(),
            },
            12 => AvfxParticleKind::Disc,
            _ => AvfxParticleKind::Billboard,
        })
    }

    fn finish(self, ctx: &ParticleRootContext<'_>) -> Option<AvfxParticleDesc> {
        if !self.has_renderable_source() {
            return None;
        }
        let textures = ctx.textures;
        let chosen_tex = if self.tc1.enabled && self.tc1.use_screen_copy {
            String::new()
        } else if self.tc1.enabled {
            textures.get(self.tc1.tex_index).cloned()?
        } else if self.tc2.enabled {
            textures.get(self.tc2.tex_index).cloned()?
        } else if self.tc3.enabled {
            textures
                .get(self.tc3.tex_index)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let tex_if = |en: bool, idx: usize| en.then(|| textures.get(idx).cloned()).flatten();
        let kind = self.resolve_kind(ctx.model_count)?;
        let scale = [
            self.scl_curves[0].mean_or(0.22).abs().clamp(0.05, 4.0),
            self.scl_curves[1].mean_or(0.22).abs().clamp(0.05, 4.0),
        ];
        let offset = [
            self.pos_curves[0].mean_or(0.0).clamp(-3.0, 3.0),
            self.pos_curves[1].mean_or(0.0).clamp(-3.0, 3.0),
            self.pos_curves[2].mean_or(0.0).clamp(-3.0, 3.0),
        ];
        let c0 = self.col_rgb.eval(0.0, [1.0, 0.94, 0.85]);
        let color = [
            c0[0].clamp(0.0, 2.0),
            c0[1].clamp(0.0, 2.0),
            c0[2].clamp(0.0, 2.0),
        ];
        let brightness = self.bri_curve.mean_or(1.0).clamp(0.05, 12.0);
        let blend_kind = AvfxBlendMode::from_rmt(self.rmt);
        let additive = matches!(blend_kind, AvfxBlendMode::Additive | AvfxBlendMode::Screen);
        let loop_end_frames = if self.lp_ed > self.lp_st {
            self.lp_ed as f32
        } else {
            0.0
        };
        let count = default_particle_count(
            kind,
            self.prvt,
            self.life_frames,
            self.parsed_simple.is_some(),
        );
        // Retail `sub_1403A96D0:289-385`: `bLgt` enables directional shading while root
        // `PL1S`/`PL2S` determine active point-light slots (`0..=2`).
        let dir_light_enabled = self.lighting_enabled || self.dir_light_flag;
        let has_root_point_lights = ctx.point_light1_source != 0 || ctx.point_light2_source != 0;
        let point_light_enabled =
            (self.lighting_enabled || self.point_light_flag) && has_root_point_lights;

        let uv_set_count = self
            .uv_set_count
            .unwrap_or_else(|| self.uv_sets.len().min(4) as u8);

        Some(AvfxParticleDesc {
            kind,
            texture_path: chosen_tex,
            tc2_texture_path: tex_if(self.tc2.enabled, self.tc2.tex_index),
            tc3_texture_path: tex_if(self.tc3.enabled, self.tc3.tex_index),
            tc4_texture_path: tex_if(self.tc4.enabled, self.tc4.tex_index),
            td_texture_path: tex_if(self.td.enabled, self.td.tex_index),
            tn_texture_path: tex_if(self.tn.enabled, self.tn.tex_index),
            tr_texture_path: tex_if(
                self.tr.enabled && !self.tr.use_screen_copy,
                self.tr.tex_index,
            ),
            tp_texture_path: tex_if(self.tp.enabled, self.tp.tex_index),
            tc1: self.tc1,
            tc2: self.tc2,
            tc3: self.tc3,
            tc4: self.tc4,
            td: self.td,
            tn: self.tn,
            tr: self.tr,
            tp: self.tp,
            uv_sets: self.uv_sets,
            uv_set_count,
            scale,
            offset,
            color,
            brightness,
            additive,
            apply_tonemap: self.apply_tonemap,
            soft_particle: self.soft_particle,
            soft_particle_fade_range: ctx.soft_particle_fade_range,
            cull_mode: self.cull_mode,
            dir_light_enabled,
            point_light_enabled,
            dir_light_source_type: ctx.dir_light_source_type,
            point_light1_source: ctx.point_light1_source,
            point_light2_source: ctx.point_light2_source,
            depth_offset: self.depth_offset,
            depth_test: self.depth_test,
            depth_write: self.depth_write,
            draw_layer: self.draw_layer,
            render_bucket: bucket_from_avfx_layer(self.draw_layer),
            rot_base_dir: self.rot_base_dir,
            windmill_uv_type: self.windmill_uv_type,
            count,
            blend_mode: self.rmt,
            blend_kind,
            fresnel: self.fresnel,
            morph_model_indices: self
                .morph_model_indices
                .into_iter()
                .filter(|&mi| mi < ctx.model_count)
                .collect(),
            morph_curve: self.morph_curve,
            life_frames: self.life_frames,
            loop_end_frames,
            ptcl_gravity: self.ptcl_gravity,
            ptcl_air_resistance: self.ptcl_air_resistance,
            pos_curves: self.pos_curves,
            rot_curves: self.rot_curves,
            scl_curves: self.scl_curves,
            col_rgb: self.col_rgb,
            col_a: self.col_a,
            col_scla: self.col_scla,
            bri_curve: self.bri_curve,
            emit_count: 1,
            parent_colors: Vec::new(),
            color_variation: self.color_variation,
            spawn_on_start: false,
            initial_age_frames: 0.,
            loop_start_frames: self.lp_st.max(0) as f32,
            emit_parent: glam::Mat4::IDENTITY,
            emit_offset: [0.0; 3],
            emit_rot: [0.0; 3],
            emit_scale: [1.0, 1.0, 1.0],
            emit_override_life: None,
            emit_override_variation: 0,
            emit: AvfxEmitterParams::default(),
            geom: self.geom,
            simple: if self.use_simple {
                self.parsed_simple
            } else {
                None
            },
            binder_index: None,
            binder_offset: [0.0; 3],
            timeline_mask: 0,
        })
    }
}

fn default_particle_count(
    kind: AvfxParticleKind,
    prvt: i32,
    life_frames: f32,
    has_simple: bool,
) -> u8 {
    match kind {
        AvfxParticleKind::Model { .. }
        | AvfxParticleKind::Decal { .. }
        | AvfxParticleKind::DecalRing { .. } => 1,
        AvfxParticleKind::Windmill => {
            if life_frames <= 1.0 && !has_simple {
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
    }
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

fn parse_color_variation(data: &[u8], start: usize, end: usize) -> Option<Box<ColorVariation>> {
    let mut variation = None;
    for (tag, ps, pe) in color_children(data, start, end) {
        if let Some(channel) = ["RanR", "RanG", "RanB", "RanA"]
            .iter()
            .position(|k| *k == tag)
        {
            let mode = color_children(data, ps, pe)
                .find_map(|(k, p, _)| (k == "RanT").then(|| read_i32_le(data, p).unwrap_or(0)))
                .unwrap_or(0);
            if (0..=5).contains(&mode) {
                let random = variation.get_or_insert_with(|| Box::new(ColorVariation::default()));
                random.channels[channel] = Some((mode as u8, parse_curve_1(data, ps, pe)));
            }
        }
    }
    variation
}

fn color_children(
    data: &[u8],
    mut start: usize,
    end: usize,
) -> impl Iterator<Item = (String, usize, usize)> + '_ {
    std::iter::from_fn(move || {
        if start + 8 > end {
            return None;
        }
        let len = usize::try_from(read_i32_le(data, start + 4)?).ok()?;
        let tag = decode_tag(data.get(start..start + 4)?);
        let payload = start + 8;
        let stop = payload.checked_add(len)?;
        if stop > end {
            return None;
        }
        start = payload.checked_add((len + 3) & !3)?;
        Some((tag, payload, stop))
    })
}

pub(super) fn parse_col_block(
    data: &[u8],
    start: usize,
    end: usize,
) -> (AvfxCurve3, AvfxCurve1, AvfxCurve1, AvfxCurve1) {
    let mut rgb = AvfxCurve3::default();
    let mut alpha = AvfxCurve1::default();
    let mut scla = AvfxCurve1::default();
    let mut bri = AvfxCurve1::default();
    for (tag, ps, pe) in color_children(data, start, end) {
        match tag.as_str() {
            "RGB" => rgb = parse_curve_3(data, ps, pe),
            "A" => alpha = parse_curve_1(data, ps, pe),
            "SclA" => scla = parse_curve_1(data, ps, pe),
            "Bri" => bri = parse_curve_1(data, ps, pe),
            _ => {}
        }
    }
    (rgb, alpha, scla, bri)
}
