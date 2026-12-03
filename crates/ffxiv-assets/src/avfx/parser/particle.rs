use super::simple::parse_smpl_chunk;
use super::{
    iter_chunks, parse_axis_curves, parse_curve_1, parse_curve_3, parse_life_frames, read_bool_any,
    read_f32_le, read_i32_le, read_index_any,
};
use crate::assets::avfx::{
    AvfxBlendMode, AvfxCurve1, AvfxCurve3, AvfxDistortionBinding, AvfxGeomData, AvfxNormalBinding,
    AvfxPaletteBinding, AvfxParticleCurves, AvfxParticleDesc, AvfxParticleKind,
    AvfxReflectionBinding, AvfxRenderState, AvfxResolvedInstance, AvfxSimpleParticle,
    AvfxTexBinding, AvfxTextureBindings, AvfxUvSet, ColorVariation, bucket_from_avfx_layer,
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
    for chunk in iter_chunks(data, start, end) {
        b.parse_tag(chunk.tag_str(), data, chunk.start, chunk.end);
    }
    b.finish(ctx)
}

struct PtclBuilder {
    prvt: i32,
    has_draw_layer: bool,
    lp_st: i32,
    lp_ed: i32,
    model_index: Option<usize>,
    uv_set_count: Option<u8>,
    textures: AvfxTextureBindings,
    render: AvfxRenderState,
    curves: AvfxParticleCurves,
    geom: AvfxGeomData,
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
            has_draw_layer: false,
            lp_st: 0,
            lp_ed: 0,
            model_index: None,
            uv_set_count: None,
            textures: AvfxTextureBindings::default(),
            render: AvfxRenderState {
                draw_layer: default_draw_layer,
                ..Default::default()
            },
            curves: AvfxParticleCurves::default(),
            geom: AvfxGeomData::default(),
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
            "Pos" => self.curves.pos = parse_axis_curves(data, ps, pe),
            "Rot" => self.curves.rot = parse_axis_curves(data, ps, pe),
            "Scl" => self.curves.scl = parse_axis_curves(data, ps, pe),
            "Col" => {
                (
                    self.curves.col_rgb,
                    self.curves.col_a,
                    self.curves.col_scla,
                    self.curves.bri,
                ) = parse_col_block(data, ps, pe);
                self.curves.color_variation = parse_color_variation(data, ps, pe);
            }
            "UvSt" => self.textures.uv_sets.push(parse_uvset_chunk(data, ps, pe)),
            "TC1" => self.textures.tc[0].binding = parse_tex_binding(data, ps, pe),
            "TC2" => self.textures.tc[1].binding = parse_tex_binding(data, ps, pe),
            "TC3" => self.textures.tc[2].binding = parse_tex_binding(data, ps, pe),
            "TC4" => self.textures.tc[3].binding = parse_tex_binding(data, ps, pe),
            "TD" => self.textures.td.binding = parse_td_binding(data, ps, pe),
            "TN" => self.textures.tn.binding = parse_tn_binding(data, ps, pe),
            "TR" => self.textures.tr.binding = parse_tr_binding(data, ps, pe),
            "TP" => self.textures.tp.binding = parse_tp_binding(data, ps, pe),
            "Data" => self.parse_data_block(data, ps, pe),
            _ => {}
        }
    }

    fn parse_state_tag(&mut self, tag: &str, data: &[u8], ps: usize, pe: usize) -> bool {
        let sz = pe.saturating_sub(ps);
        match tag {
            "PrVT" => self.prvt = read_i32_le(data, ps).unwrap_or(0),
            "RMT" => self.render.blend_mode = read_i32_le(data, ps).unwrap_or(0),
            "RBDT" => self.render.rot_base_dir = read_i32_le(data, ps).unwrap_or(0),
            "CulT" => {
                self.render.cull_mode = match read_i32_le(data, ps).unwrap_or(0) {
                    1 => 1,
                    2 => 2,
                    _ => 0,
                };
            }
            "bATM" => self.render.apply_tonemap = read_bool_any(data, ps, sz).unwrap_or(false),
            "DsDt" => self.render.depth_test = read_bool_any(data, ps, sz).unwrap_or(true),
            "DsDw" => self.render.depth_write = read_bool_any(data, ps, sz).unwrap_or(false),
            "DsSp" => self.render.soft_particle = read_bool_any(data, ps, sz).unwrap_or(false),
            "bSCt" => self.use_simple = read_bool_any(data, ps, sz).unwrap_or(false),
            "UvSN" => {
                if let Some(cnt) = read_index_any(data, ps, sz) {
                    self.uv_set_count = Some(cnt.min(4) as u8);
                }
            }
            "Smpl" => self.parsed_simple = Some(parse_smpl_chunk(data, ps, pe)),
            "DpOf" => self.render.depth_offset = read_f32_le(data, ps).unwrap_or(0.0),
            "DrLy" | "PrLy" => {
                if let Some(dl) = read_i32_le(data, ps)
                    && (!self.has_draw_layer || dl != 0)
                {
                    self.render.draw_layer = dl;
                    self.has_draw_layer = true;
                }
            }
            "LpSt" => self.lp_st = read_i32_le(data, ps).unwrap_or(0),
            "LpEd" => self.lp_ed = read_i32_le(data, ps).unwrap_or(0),
            "Life" => self.curves.life_frames = parse_life_frames(data, ps, pe),
            "Gra" => self.curves.gravity = parse_curve_1(data, ps, pe),
            "ARs" => self.curves.air_resistance = parse_curve_1(data, ps, pe),
            _ => return false,
        }
        true
    }

    fn parse_data_block(&mut self, data: &[u8], start: usize, end: usize) {
        for chunk in iter_chunks(data, start, end) {
            let tag = chunk.tag_str();
            if !self.parse_data_core_tag(tag, data, chunk.start, chunk.end, chunk.len()) {
                self.parse_data_geom_tag(tag, data, chunk.start, chunk.end);
            }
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
                    self.curves.morph_model_indices.clear();
                    for &b in slice {
                        if b < 0x80 {
                            self.curves.morph_model_indices.push(usize::from(b));
                        }
                    }
                    if let Some(&first) = self.curves.morph_model_indices.first() {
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
            "Moph" => self.curves.morph_curve = parse_curve_1(data, sps, spe),
            "WUvT" => self.render.windmill_uv_type = read_i32_le(data, sps).unwrap_or(0),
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
            "FrsT" => self.render.fresnel.fresnel_type = read_i32_le(data, sps).unwrap_or(0),
            "FrC" => self.render.fresnel.exp_curve = parse_curve_1(data, sps, spe),
            "ColB" | "CEI" => {
                let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                if tag == "ColB" {
                    self.render.fresnel.col_begin_rgb = rgb.clone();
                    self.render.fresnel.col_begin_a = a.clone();
                }
                self.geom.col_begin_rgb = rgb;
                self.geom.col_begin_a = a;
            }
            "ColE" | "CEO" => {
                let (rgb, a, _, _) = parse_col_block(data, sps, spe);
                if tag == "ColE" {
                    self.render.fresnel.col_end_rgb = rgb.clone();
                    self.render.fresnel.col_end_a = a.clone();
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
        self.textures.tc.iter().any(|slot| slot.binding.enabled)
            || self.textures.tn.binding.enabled
            || self.textures.tr.binding.enabled
            || self.textures.tp.binding.enabled
            || (matches!(self.prvt, 5 | 13)
                && self.model_index.is_some()
                && (self.render.fresnel.fresnel_type != 0 || self.prvt == 13))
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

    fn finish(mut self, ctx: &ParticleRootContext<'_>) -> Option<AvfxParticleDesc> {
        if !self.has_renderable_source() {
            return None;
        }
        let textures = ctx.textures;
        let tc = &self.textures.tc;
        let chosen_tex = if tc[0].binding.enabled && tc[0].binding.use_screen_copy {
            String::new()
        } else if tc[0].binding.enabled {
            textures.get(tc[0].binding.tex_index).cloned()?
        } else if tc[1].binding.enabled {
            textures.get(tc[1].binding.tex_index).cloned()?
        } else if tc[2].binding.enabled {
            textures
                .get(tc[2].binding.tex_index)
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let tex_if = |en: bool, idx: usize| en.then(|| textures.get(idx).cloned()).flatten();
        let kind = self.resolve_kind(ctx.model_count)?;
        self.render.scale = [
            self.curves.scl[0].mean_or(0.22).abs().clamp(0.05, 4.0),
            self.curves.scl[1].mean_or(0.22).abs().clamp(0.05, 4.0),
        ];
        self.render.offset = [
            self.curves.pos[0].mean_or(0.0).clamp(-3.0, 3.0),
            self.curves.pos[1].mean_or(0.0).clamp(-3.0, 3.0),
            self.curves.pos[2].mean_or(0.0).clamp(-3.0, 3.0),
        ];
        let c0 = self.curves.col_rgb.eval(0.0, [1.0, 0.94, 0.85]);
        self.render.color = [
            c0[0].clamp(0.0, 2.0),
            c0[1].clamp(0.0, 2.0),
            c0[2].clamp(0.0, 2.0),
        ];
        self.render.brightness = self.curves.bri.mean_or(1.0).clamp(0.05, 12.0);
        let blend_kind = AvfxBlendMode::from_rmt(self.render.blend_mode);
        self.render.blend_kind = blend_kind;
        self.render.additive =
            matches!(blend_kind, AvfxBlendMode::Additive | AvfxBlendMode::Screen);
        self.curves.loop_start_frames = self.lp_st.max(0) as f32;
        self.curves.loop_end_frames = if self.lp_ed > self.lp_st {
            self.lp_ed as f32
        } else {
            0.0
        };
        self.render.count = default_particle_count(
            kind,
            self.prvt,
            self.curves.life_frames,
            self.parsed_simple.is_some(),
        );
        // Retail `sub_1403A96D0:289-385`: `bLgt` enables directional shading while root
        // `PL1S`/`PL2S` determine active point-light slots (`0..=2`).
        self.render.dir_light_enabled = self.lighting_enabled || self.dir_light_flag;
        let has_root_point_lights = ctx.point_light1_source != 0 || ctx.point_light2_source != 0;
        self.render.point_light_enabled =
            (self.lighting_enabled || self.point_light_flag) && has_root_point_lights;
        self.render.dir_light_source_type = ctx.dir_light_source_type;
        self.render.point_light1_source = ctx.point_light1_source;
        self.render.point_light2_source = ctx.point_light2_source;
        self.render.soft_particle_fade_range = ctx.soft_particle_fade_range;
        self.render.render_bucket = bucket_from_avfx_layer(self.render.draw_layer);

        self.textures.uv_set_count = self
            .uv_set_count
            .unwrap_or_else(|| self.textures.uv_sets.len().min(4) as u8);
        self.textures.tc[0].path = (!chosen_tex.is_empty()).then_some(chosen_tex);
        for slot in &mut self.textures.tc[1..] {
            slot.path = tex_if(slot.binding.enabled, slot.binding.tex_index);
        }
        self.textures.td.path = tex_if(
            self.textures.td.binding.enabled,
            self.textures.td.binding.tex_index,
        );
        self.textures.tn.path = tex_if(
            self.textures.tn.binding.enabled,
            self.textures.tn.binding.tex_index,
        );
        self.textures.tr.path = tex_if(
            self.textures.tr.binding.enabled && !self.textures.tr.binding.use_screen_copy,
            self.textures.tr.binding.tex_index,
        );
        self.textures.tp.path = tex_if(
            self.textures.tp.binding.enabled,
            self.textures.tp.binding.tex_index,
        );
        self.curves
            .morph_model_indices
            .retain(|&mi| mi < ctx.model_count);

        Some(AvfxParticleDesc {
            kind,
            textures: self.textures,
            render: self.render,
            curves: self.curves,
            resolved: AvfxResolvedInstance::default(),
            geom: self.geom,
            simple: if self.use_simple {
                self.parsed_simple
            } else {
                None
            },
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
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
    }
    out
}

fn parse_tex_binding(data: &[u8], start: usize, end: usize) -> AvfxTexBinding {
    let mut out = AvfxTexBinding::default();
    let mut tx_no: Option<usize> = None;
    let mut tlst_no: Option<usize> = None;
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "UvSN" => out.uv_set = read_i32_le(data, ps).unwrap_or(0).max(0) as usize,
            "TBUT" => out.wrap_u = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TBVT" => out.wrap_v = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "NPow" => out.power = parse_curve_1(data, ps, pe),
            _ => {}
        }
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "bUSC" => out.use_screen_copy = read_i32_le(data, ps).unwrap_or(0) != 0,
            "TCCT" => out.color_op = read_i32_le(data, ps).unwrap_or(0),
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "Rate" => out.rate = parse_curve_1(data, ps, pe),
            _ => {}
        }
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
            "bEna" => out.enabled = read_i32_le(data, ps).unwrap_or(0) != 0,
            "TBT" => out.border_type = read_i32_le(data, ps).unwrap_or(0).clamp(0, 2) as u8,
            "TxNo" => tx_no = read_i32_le(data, ps).unwrap_or(-1),
            "POff" => out.offset = parse_curve_1(data, ps, pe),
            _ => {}
        }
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
    for chunk in iter_chunks(data, start, end) {
        if let Some(channel) = ["RanR", "RanG", "RanB", "RanA"]
            .iter()
            .position(|k| *k == chunk.tag_str())
        {
            let mode = iter_chunks(data, chunk.start, chunk.end)
                .find_map(|sub| {
                    (sub.tag_str() == "RanT").then(|| read_i32_le(data, sub.start).unwrap_or(0))
                })
                .unwrap_or(0);
            if (0..=5).contains(&mode) {
                let random = variation.get_or_insert_with(|| Box::new(ColorVariation::default()));
                random.channels[channel] =
                    Some((mode as u8, parse_curve_1(data, chunk.start, chunk.end)));
            }
        }
    }
    variation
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
    for chunk in iter_chunks(data, start, end) {
        let ps = chunk.start;
        let pe = chunk.end;
        match chunk.tag_str() {
            "RGB" => rgb = parse_curve_3(data, ps, pe),
            "A" => alpha = parse_curve_1(data, ps, pe),
            "SclA" => scla = parse_curve_1(data, ps, pe),
            "Bri" => bri = parse_curve_1(data, ps, pe),
            _ => {}
        }
    }
    (rgb, alpha, scla, bri)
}
