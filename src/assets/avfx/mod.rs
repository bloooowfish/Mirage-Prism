mod model;
mod parser;

pub use parser::parse_avfx;

/// Linear keyframed scalar curve extracted from an `.avfx` chunk (`KeyC` + `Keys` + `BvPo`).
#[derive(Clone, Debug, Default)]
pub struct AvfxCurve1 {
    pub bv_post: i32,
    pub keys: Vec<(f32, f32)>,
}

impl AvfxCurve1 {
    pub fn eval(&self, frame: f32, default: f32) -> f32 {
        let Some(&(first_t, first_v)) = self.keys.first() else {
            return default;
        };
        if self.keys.len() == 1 {
            return first_v;
        }
        let &(last_t, last_v) = self.keys.last().unwrap();
        let span_t = last_t - first_t;
        if span_t <= 1e-4 {
            return last_v;
        }
        let (t, cycle_offset) = match self.bv_post {
            1 => (first_t + (frame - first_t).rem_euclid(span_t), 0.0),
            2 => {
                let rel = (frame - first_t).max(0.0);
                let cycles = (rel / span_t).floor();
                (first_t + (rel - cycles * span_t), cycles * (last_v - first_v))
            }
            _ => (frame.clamp(first_t, last_t), 0.0),
        };
        for w in self.keys.windows(2) {
            let (t0, v0) = w[0];
            let (t1, v1) = w[1];
            if t <= t1 || (t1 - t0).abs() <= 1e-5 {
                let denom = (t1 - t0).max(1e-5);
                let u = ((t - t0) / denom).clamp(0.0, 1.0);
                return v0 + (v1 - v0) * u + cycle_offset;
            }
        }
        last_v + cycle_offset
    }

    pub fn mean_or(&self, default: f32) -> f32 {
        if self.keys.is_empty() {
            return default;
        }
        let sum: f32 = self.keys.iter().map(|&(_, v)| v).sum();
        let m = sum / self.keys.len() as f32;
        if m.is_finite() { m } else { default }
    }
}

/// Linear keyframed RGB curve extracted from an `.avfx` chunk (`Col -> RGB`).
#[derive(Clone, Debug, Default)]
pub struct AvfxCurve3 {
    pub bv_post: i32,
    pub keys: Vec<(f32, [f32; 3])>,
}

impl AvfxCurve3 {
    pub fn eval(&self, frame: f32, default: [f32; 3]) -> [f32; 3] {
        let Some(&(first_t, first_v)) = self.keys.first() else {
            return default;
        };
        if self.keys.len() == 1 {
            return first_v;
        }
        let &(last_t, last_v) = self.keys.last().unwrap();
        let span_t = last_t - first_t;
        if span_t <= 1e-4 {
            return last_v;
        }
        let t = if self.bv_post == 1 {
            first_t + (frame - first_t).rem_euclid(span_t)
        } else {
            frame.clamp(first_t, last_t)
        };
        for w in self.keys.windows(2) {
            let (t0, v0) = w[0];
            let (t1, v1) = w[1];
            if t <= t1 || (t1 - t0).abs() <= 1e-5 {
                let denom = (t1 - t0).max(1e-5);
                let u = ((t - t0) / denom).clamp(0.0, 1.0);
                return [
                    v0[0] + (v1[0] - v0[0]) * u,
                    v0[1] + (v1[1] - v0[1]) * u,
                    v0[2] + (v1[2] - v0[2]) * u,
                ];
            }
        }
        last_v
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AvfxMeshVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv1: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct AvfxModel {
    pub vertices: Vec<AvfxMeshVertex>,
    pub indices: Vec<u16>,
    pub raw_vdrw: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxUvSet {
    pub scale_x: AvfxCurve1,
    pub scale_y: AvfxCurve1,
    pub scroll_x: AvfxCurve1,
    pub scroll_y: AvfxCurve1,
    pub rot: AvfxCurve1,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AvfxTexBinding {
    pub enabled: bool,
    pub use_screen_copy: bool,
    pub tex_index: usize,
    pub uv_set: usize,
    pub color_to_alpha: bool,
    pub color_op: i32,
    pub alpha_op: i32,
    pub wrap_u: u8,
    pub wrap_v: u8,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxDistortionBinding {
    pub enabled: bool,
    pub affect_t1: bool,
    pub affect_t2: bool,
    pub tex_index: usize,
    pub uv_set: usize,
    pub wrap_u: u8,
    pub wrap_v: u8,
    pub power: AvfxCurve1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApricotRenderBucket {
    Pass6PostComposite,
    Pass7SkyLayer,
    Pass8PreWater,
    Pass9PostSsr,
    Pass10PostFog,
    Pass11MainVfx,
    Pass13PostTonemap,
    Pass15Overlay,
}

/// Maps FFXIV `.avfx` Ptcl draw-layer index (`DrLy`/`PrLy`) to the View 30 Apricot pass bucket (`0x1403911B0`).
pub fn bucket_from_avfx_layer(draw_layer: i32) -> ApricotRenderBucket {
    match draw_layer {
        0..=3 => ApricotRenderBucket::Pass11MainVfx,
        4 => ApricotRenderBucket::Pass6PostComposite,
        5..=7 => ApricotRenderBucket::Pass7SkyLayer,
        8 => ApricotRenderBucket::Pass15Overlay,
        9 => ApricotRenderBucket::Pass8PreWater,
        10 => ApricotRenderBucket::Pass9PostSsr,
        11 => ApricotRenderBucket::Pass10PostFog,
        _ => ApricotRenderBucket::Pass11MainVfx,
    }
}

#[derive(Clone, Debug, Default)]
pub struct AvfxFresnel {
    pub fresnel_type: i32,
    pub exp_curve: AvfxCurve1,
    pub col_begin_rgb: AvfxCurve3,
    pub col_begin_a: AvfxCurve1,
    pub col_end_rgb: AvfxCurve3,
    pub col_end_a: AvfxCurve1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvfxBlendMode {
    #[default]
    Alpha,
    Additive,
    Subtract,
    Screen,
    Multiply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvfxParticleKind {
    Billboard,
    Windmill,
    Quad,
    Model {
        model_index: usize,
        is_light_model: bool,
    },
    Decal {
        gbuffer_decal: bool,
        scaling_scale: u32,
    },
}

/// Parsed particle/mesh emitter visual extracted from an FFXIV `.avfx` binary asset.
#[derive(Clone, Debug)]
pub struct AvfxParticleDesc {
    pub kind: AvfxParticleKind,
    pub texture_path: String,
    pub tc2_texture_path: Option<String>,
    pub td_texture_path: Option<String>,
    pub tc1: AvfxTexBinding,
    pub tc2: AvfxTexBinding,
    pub td: AvfxDistortionBinding,
    pub uv_sets: Vec<AvfxUvSet>,
    pub scale: [f32; 2],
    pub offset: [f32; 3],
    pub color: [f32; 3],
    pub brightness: f32,
    pub additive: bool,
    pub apply_tonemap: bool,
    pub soft_particle: bool,
    pub cull_mode: u8,
    pub dir_light_enabled: bool,
    pub point_light_enabled: bool,
    pub depth_offset: f32,
    pub draw_layer: i32,
    pub render_bucket: ApricotRenderBucket,
    pub count: u8,
    pub blend_mode: i32,
    pub blend_kind: AvfxBlendMode,
    pub fresnel: AvfxFresnel,
    pub life_frames: f32,
    pub loop_end_frames: f32,
    pub pos_curves: [AvfxCurve1; 3],
    pub rot_curves: [AvfxCurve1; 3],
    pub scl_curves: [AvfxCurve1; 3],
    pub col_rgb: AvfxCurve3,
    pub col_a: AvfxCurve1,
    pub col_scla: AvfxCurve1,
    pub bri_curve: AvfxCurve1,
    pub emit_count: u8,
    pub emit_offset: [f32; 3],
    pub emit_rot: [f32; 3],
    pub emit_scale: [f32; 3],
    pub emit_override_life: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct ParsedAvfx {
    pub textures: Vec<String>,
    pub models: Vec<AvfxModel>,
    pub particles: Vec<AvfxParticleDesc>,
    pub revised_pos: [f32; 3],
    pub revised_rot: [f32; 3],
    pub revised_scale: [f32; 3],
    pub revised_color: [f32; 3],
}

impl Default for ParsedAvfx {
    fn default() -> Self {
        Self {
            textures: Vec::new(),
            models: Vec::new(),
            particles: Vec::new(),
            revised_pos: [0.0; 3],
            revised_rot: [0.0; 3],
            revised_scale: [1.0, 1.0, 1.0],
            revised_color: [1.0, 1.0, 1.0],
        }
    }
}
