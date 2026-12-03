mod color_variation;
mod model;
mod parent_color;
pub use color_variation::{ColorSample, ColorVariation};
mod parser;
pub use parent_color::{ColorInheritance, EmitterColor, ParentColorSource};
mod resolve;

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
                (
                    first_t + (rel - cycles * span_t),
                    cycles * (last_v - first_v),
                )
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
    pub emit_vertices: Vec<[f32; 3]>,
    pub emit_normals: Vec<[f32; 3]>,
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
    pub affect_t3: bool,
    pub affect_t4: bool,
    pub tex_index: usize,
    pub uv_set: usize,
    pub wrap_u: u8,
    pub wrap_v: u8,
    pub power: AvfxCurve1,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxNormalBinding {
    pub enabled: bool,
    pub tex_index: usize,
    pub uv_set: usize,
    pub wrap_u: u8,
    pub wrap_v: u8,
    pub power: AvfxCurve1,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxReflectionBinding {
    pub enabled: bool,
    pub use_screen_copy: bool,
    pub tex_index: usize,
    pub color_op: i32,
    pub rate: AvfxCurve1,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxPaletteBinding {
    pub enabled: bool,
    pub tex_index: usize,
    pub border_type: u8,
    pub offset: AvfxCurve1,
}

#[derive(Clone, Debug)]
pub struct AvfxEmitterParams {
    pub emitter_variety: i32,
    pub life_frames: f32,
    pub loop_start: f32,
    pub loop_end: f32,
    pub create_count: AvfxCurve1,
    pub create_count_rand: AvfxCurve1,
    pub create_interval: AvfxCurve1,
    pub create_interval_rand: AvfxCurve1,
    pub gravity: AvfxCurve1,
    pub air_resistance: AvfxCurve1,
    pub air_resistance_rand: AvfxCurve1,
    pub inject_speed: AvfxCurve1,
    pub inject_speed_rand: AvfxCurve1,
    pub inject_angle: AvfxCurve1,
    pub radius: AvfxCurve1,
    pub length: AvfxCurve1,
    pub angle_z: AvfxCurve1,
    pub div_x: i32,
    pub div_y: i32,
    pub pos_curves: [AvfxCurve1; 3],
    pub rot_curves: [AvfxCurve1; 3],
    pub scl_curves: [AvfxCurve1; 3],
    pub(crate) color: std::sync::Arc<EmitterColor>,
    pub start_frame: f32,
    pub create_prob: f32,
    pub model_index: i32,
    pub model_positions: Vec<[f32; 3]>,
    pub model_normals: Vec<[f32; 3]>,
    pub timeline_start_frame: f32,
    pub timeline_end_frame: Option<f32>,
}

impl Default for AvfxEmitterParams {
    fn default() -> Self {
        Self {
            emitter_variety: 0,
            life_frames: -1.0,
            loop_start: 0.0,
            loop_end: 0.0,
            create_count: AvfxCurve1::default(),
            create_count_rand: AvfxCurve1::default(),
            create_interval: AvfxCurve1::default(),
            create_interval_rand: AvfxCurve1::default(),
            gravity: AvfxCurve1::default(),
            air_resistance: AvfxCurve1::default(),
            air_resistance_rand: AvfxCurve1::default(),
            inject_speed: AvfxCurve1::default(),
            inject_speed_rand: AvfxCurve1::default(),
            inject_angle: AvfxCurve1::default(),
            radius: AvfxCurve1::default(),
            length: AvfxCurve1::default(),
            angle_z: AvfxCurve1::default(),
            div_x: 1,
            div_y: 1,
            pos_curves: Default::default(),
            rot_curves: Default::default(),
            scl_curves: Default::default(),
            color: Default::default(),
            start_frame: 0.0,
            create_prob: 100.0,
            model_index: -1,
            model_positions: Vec::new(),
            model_normals: Vec::new(),
            timeline_start_frame: 0.0,
            timeline_end_frame: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AvfxGeomData {
    pub point_count: u16,
    pub spline: bool,
    pub local: bool,
    pub width: AvfxCurve1,
    pub width_begin: AvfxCurve1,
    pub width_center: AvfxCurve1,
    pub width_end: AvfxCurve1,
    pub length: AvfxCurve1,
    pub soft_random: AvfxCurve1,
    pub col_begin_rgb: AvfxCurve3,
    pub col_begin_a: AvfxCurve1,
    pub col_end_rgb: AvfxCurve3,
    pub col_end_a: AvfxCurve1,
    pub disc_parts_u: u16,
    pub disc_parts_v: u16,
    pub disc_angle: AvfxCurve1,
    pub disc_radius_begin: AvfxCurve1,
    pub disc_radius_end: AvfxCurve1,
    pub disc_hbi: AvfxCurve1,
    pub disc_hei: AvfxCurve1,
    pub disc_hbo: AvfxCurve1,
}

impl Default for AvfxGeomData {
    fn default() -> Self {
        Self {
            point_count: 16,
            spline: false,
            local: true,
            width: AvfxCurve1::default(),
            width_begin: AvfxCurve1::default(),
            width_center: AvfxCurve1::default(),
            width_end: AvfxCurve1::default(),
            length: AvfxCurve1::default(),
            soft_random: AvfxCurve1::default(),
            col_begin_rgb: AvfxCurve3::default(),
            col_begin_a: AvfxCurve1::default(),
            col_end_rgb: AvfxCurve3::default(),
            col_end_a: AvfxCurve1::default(),
            disc_parts_u: 1,
            disc_parts_v: 24,
            disc_angle: AvfxCurve1::default(),
            disc_radius_begin: AvfxCurve1::default(),
            disc_radius_end: AvfxCurve1::default(),
            disc_hbi: AvfxCurve1::default(),
            disc_hei: AvfxCurve1::default(),
            disc_hbo: AvfxCurve1::default(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AvfxBinder {
    pub variety: i32,
    pub bind_point_id: i32,
    pub position: [f32; 3],
    pub pos_curves: [AvfxCurve1; 3],
    pub follow_target: bool,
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
        12 => ApricotRenderBucket::Pass13PostTonemap,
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

/// FFXIV `.avfx` `Ptcl.bSCt` + `Smpl` fixed simple-particle emitter descriptor.
#[derive(Clone, Debug)]
pub struct AvfxSimpleParticle {
    pub create_count: u16,
    pub create_interval: f32,
    pub create_interval_rand: f32,
    pub create_interval_count: u8,
    pub create_new: bool,
    pub life_frames: f32,
    pub area: [f32; 3],
    pub vel_damp: [f32; 3],
    pub gravity: [f32; 3],
    pub scale_begin: [f32; 2],
    pub scale_end: [f32; 2],
    pub scale_curve: f32,
    pub scale_rand_x: [f32; 2],
    pub scale_rand_y: [f32; 2],
    /// `bSRL`: link Y random scale multiplier to X random scale multiplier.
    pub scale_rand_link: bool,
    /// `bBnP`: bind simple-particle positions to parent (`Ptcl`) world transform.
    pub bind_parent: bool,
    /// `bSnP`: inherit parent world scale instead of applying only `Ptcl.Scl`.
    pub scale_on_parent: bool,
    /// `bRUV`: randomly mirror U horizontally per particle.
    pub random_uv_flip: bool,
    /// `PvtX`/`PvtY`: quad pivot offset in half-extent units (`0.0` = centered).
    pub pivot: [f32; 2],
    pub rot_init_z: f32,
    pub rot_begin_z: f32,
    pub rot_add_z: f32,
    pub rot_vel_z: f32,
    pub vel_min: f32,
    pub vel_max: f32,
    pub inject_pos_type: i32,
    pub inject_dir_type: i32,
    pub inject_rad: [f32; 2],
    pub inject_model_index: i32,
    pub inject_positions: Vec<[f32; 3]>,
    pub inject_normals: Vec<[f32; 3]>,
    pub uv_cell_u: u8,
    pub uv_cell_v: u8,
    pub uv_interval: f32,
    pub colors: [[f32; 4]; 4],
    pub frames: [f32; 4],
}

impl Default for AvfxSimpleParticle {
    fn default() -> Self {
        Self {
            create_count: 16,
            create_interval: 2.0,
            create_interval_rand: 0.0,
            create_interval_count: 1,
            create_new: true,
            life_frames: 30.0,
            area: [0.0; 3],
            vel_damp: [1.0; 3],
            gravity: [0.0; 3],
            scale_begin: [0.1, 0.1],
            scale_end: [0.2, 0.2],
            scale_curve: 0.5,
            scale_rand_x: [1.0, 1.0],
            scale_rand_y: [1.0, 1.0],
            scale_rand_link: false,
            bind_parent: true,
            scale_on_parent: true,
            random_uv_flip: false,
            pivot: [0.0, 0.0],
            rot_init_z: 0.0,
            rot_begin_z: 0.0,
            rot_add_z: 0.0,
            rot_vel_z: 0.0,
            vel_min: 0.0,
            vel_max: 0.0,
            inject_pos_type: 0,
            inject_dir_type: 0,
            inject_rad: [0.0, 0.0],
            inject_model_index: -1,
            inject_positions: Vec::new(),
            inject_normals: Vec::new(),
            uv_cell_u: 1,
            uv_cell_v: 1,
            uv_interval: 1.0,
            colors: [[1.0; 4]; 4],
            frames: [0.0, 10.0, 20.0, 30.0],
        }
    }
}

impl AvfxSimpleParticle {
    /// Piecewise-linear RGBA evaluation across the 4 `Frms`/`Cols` keyframes.
    pub fn eval_color(&self, frame: f32) -> [f32; 4] {
        if frame <= self.frames[0] {
            return self.colors[0];
        }
        for i in 0..3 {
            let t0 = self.frames[i];
            let t1 = self.frames[i + 1];
            if frame <= t1 || (t1 - t0).abs() <= 1e-4 && i == 2 {
                let u = if t1 > t0 + 1e-4 {
                    ((frame - t0) / (t1 - t0)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let c0 = self.colors[i];
                let c1 = self.colors[i + 1];
                return [
                    c0[0] + (c1[0] - c0[0]) * u,
                    c0[1] + (c1[1] - c0[1]) * u,
                    c0[2] + (c1[2] - c0[2]) * u,
                    c0[3] + (c1[3] - c0[3]) * u,
                ];
            }
        }
        self.colors[3]
    }

    /// Interpolates simple-particle extent `[SBX/Y] -> [SEX/Y]` with `frac.powf(SC)` (`sub_1403F99B0`).
    pub fn eval_scale(&self, frac: f32) -> [f32; 2] {
        let clamped = frac.clamp(0.0, 1.0);
        let u = clamped.powf(self.scale_curve.max(0.0));
        [
            self.scale_begin[0] + (self.scale_end[0] - self.scale_begin[0]) * u,
            self.scale_begin[1] + (self.scale_end[1] - self.scale_begin[1]) * u,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvfxBlendMode {
    #[default]
    Alpha,
    Additive,
    Subtract,
    Screen,
    Multiply,
    InverseDestination,
    Min,
    Max,
    Opaque,
}

impl AvfxBlendMode {
    pub(crate) fn from_rmt(rmt: i32) -> Self {
        match rmt {
            1 | 9 => Self::Multiply,
            2 | 10 => Self::Additive,
            3 | 11 => Self::Subtract,
            4 | 12 => Self::Screen,
            5 => Self::InverseDestination,
            6 => Self::Min,
            7 => Self::Max,
            8 => Self::Opaque,
            _ => Self::Alpha,
        }
    }

    pub fn shader_key(self) -> u8 {
        match self {
            Self::Screen => 1,
            Self::Multiply => 2,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvfxParticleKind {
    #[default]
    Billboard,
    Windmill,
    Line,
    Laser,
    Polyline,
    Quad,
    Disc,
    Model {
        model_index: usize,
        is_light_model: bool,
    },
    Decal {
        gbuffer_decal: bool,
        scaling_scale: u32,
    },
    DecalRing {
        scaling_scale: u32,
        ring_fan: u32,
    },
}

#[derive(Clone, Debug, Default)]
pub struct AvfxTextureSlot<B> {
    pub path: Option<String>,
    pub binding: B,
}

#[derive(Clone, Debug, Default)]
pub struct AvfxTextureBindings {
    pub tc: [AvfxTextureSlot<AvfxTexBinding>; 4],
    pub td: AvfxTextureSlot<AvfxDistortionBinding>,
    pub tn: AvfxTextureSlot<AvfxNormalBinding>,
    pub tr: AvfxTextureSlot<AvfxReflectionBinding>,
    pub tp: AvfxTextureSlot<AvfxPaletteBinding>,
    pub uv_sets: Vec<AvfxUvSet>,
    /// Authored `Ptcl.UvSN` UV set count (`0..=4`), falling back to `uv_sets.len().min(4)`.
    pub uv_set_count: u8,
}

impl AvfxTextureBindings {
    pub fn primary_path(&self) -> &str {
        self.tc[0].path.as_deref().unwrap_or("")
    }

    pub fn tc2_path(&self) -> Option<&str> {
        self.tc[1].path.as_deref()
    }

    pub fn tc3_path(&self) -> Option<&str> {
        self.tc[2].path.as_deref()
    }

    pub fn tc4_path(&self) -> Option<&str> {
        self.tc[3].path.as_deref()
    }

    pub fn td_path(&self) -> Option<&str> {
        self.td.path.as_deref()
    }

    pub fn tn_path(&self) -> Option<&str> {
        self.tn.path.as_deref()
    }

    pub fn tr_path(&self) -> Option<&str> {
        self.tr.path.as_deref()
    }

    pub fn tp_path(&self) -> Option<&str> {
        self.tp.path.as_deref()
    }

    /// Iterates all non-empty 2D texture paths (excluding cubemap reflection `tr`).
    pub fn all_2d_paths(&self) -> impl Iterator<Item = &str> {
        [
            self.tc[0].path.as_deref(),
            self.tc[1].path.as_deref(),
            self.tc[2].path.as_deref(),
            self.tc[3].path.as_deref(),
            self.td.path.as_deref(),
            self.tn.path.as_deref(),
            self.tp.path.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
    }

    /// Iterates all non-empty texture paths across all slots (including reflection `tr`).
    pub fn all_paths(&self) -> impl Iterator<Item = &str> {
        self.all_2d_paths()
            .chain(self.tr.path.as_deref().filter(|p| !p.is_empty()))
    }
}

#[derive(Clone, Debug)]
pub struct AvfxRenderState {
    pub scale: [f32; 2],
    pub offset: [f32; 3],
    pub color: [f32; 3],
    pub brightness: f32,
    pub additive: bool,
    pub apply_tonemap: bool,
    pub soft_particle: bool,
    pub soft_particle_fade_range: f32,
    pub cull_mode: u8,
    pub dir_light_enabled: bool,
    pub point_light_enabled: bool,
    pub dir_light_source_type: u8,
    pub point_light1_source: u8,
    pub point_light2_source: u8,
    pub depth_offset: f32,
    pub depth_test: bool,
    pub depth_write: bool,
    pub draw_layer: i32,
    pub render_bucket: ApricotRenderBucket,
    pub rot_base_dir: i32,
    pub windmill_uv_type: i32,
    pub count: u8,
    pub blend_mode: i32,
    pub blend_kind: AvfxBlendMode,
    pub fresnel: AvfxFresnel,
}

impl Default for AvfxRenderState {
    fn default() -> Self {
        Self {
            scale: [0.25, 0.25],
            offset: [0.0; 3],
            color: [1.0, 1.0, 1.0],
            brightness: 1.0,
            additive: false,
            apply_tonemap: false,
            soft_particle: false,
            soft_particle_fade_range: 0.25,
            cull_mode: 0,
            dir_light_enabled: false,
            point_light_enabled: false,
            dir_light_source_type: 0,
            point_light1_source: 0,
            point_light2_source: 0,
            depth_offset: 0.0,
            depth_test: true,
            depth_write: false,
            draw_layer: 0,
            render_bucket: ApricotRenderBucket::Pass11MainVfx,
            rot_base_dir: 0,
            windmill_uv_type: 0,
            count: 1,
            blend_mode: 0,
            blend_kind: AvfxBlendMode::Alpha,
            fresnel: AvfxFresnel::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AvfxParticleCurves {
    /// `Data.MdNo` multi-target model indices for `PrVT=5` mesh morphing (`0x1403A2FAB`).
    pub morph_model_indices: Vec<usize>,
    /// `Data.Moph` morph-target interpolation curve (`0x1403F04D3..0x1403F0553`).
    pub morph_curve: AvfxCurve1,
    pub life_frames: f32,
    pub loop_start_frames: f32,
    pub loop_end_frames: f32,
    pub gravity: AvfxCurve1,
    pub air_resistance: AvfxCurve1,
    pub pos: [AvfxCurve1; 3],
    pub rot: [AvfxCurve1; 3],
    pub scl: [AvfxCurve1; 3],
    pub col_rgb: AvfxCurve3,
    pub col_a: AvfxCurve1,
    pub col_scla: AvfxCurve1,
    pub bri: AvfxCurve1,
    pub color_variation: Option<Box<ColorVariation>>,
}

impl Default for AvfxParticleCurves {
    fn default() -> Self {
        Self {
            morph_model_indices: Vec::new(),
            morph_curve: AvfxCurve1::default(),
            life_frames: -1.0,
            loop_start_frames: 0.0,
            loop_end_frames: 0.0,
            gravity: AvfxCurve1::default(),
            air_resistance: AvfxCurve1::default(),
            pos: Default::default(),
            rot: Default::default(),
            scl: Default::default(),
            col_rgb: AvfxCurve3::default(),
            col_a: AvfxCurve1::default(),
            col_scla: AvfxCurve1::default(),
            bri: AvfxCurve1::default(),
            color_variation: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AvfxResolvedInstance {
    pub emit_count: u8,
    pub parent_colors: Vec<ParentColorSource>,
    pub spawn_on_start: bool,
    pub initial_age_frames: f32,
    pub emit_parent: glam::Mat4,
    pub emit_offset: [f32; 3],
    pub emit_rot: [f32; 3],
    pub emit_scale: [f32; 3],
    pub emit_override_life: Option<f32>,
    pub emit_override_variation: u32,
    pub emit: AvfxEmitterParams,
    pub binder_index: Option<usize>,
    pub binder_offset: [f32; 3],
    pub timeline_mask: u32,
}

impl Default for AvfxResolvedInstance {
    fn default() -> Self {
        Self {
            emit_count: 1,
            parent_colors: Vec::new(),
            spawn_on_start: false,
            initial_age_frames: 0.0,
            emit_parent: glam::Mat4::IDENTITY,
            emit_offset: [0.0; 3],
            emit_rot: [0.0; 3],
            emit_scale: [1.0, 1.0, 1.0],
            emit_override_life: None,
            emit_override_variation: 0,
            emit: AvfxEmitterParams::default(),
            binder_index: None,
            binder_offset: [0.0; 3],
            timeline_mask: 0,
        }
    }
}

/// Parsed particle/mesh emitter visual extracted from an FFXIV `.avfx` binary asset.
#[derive(Clone, Debug, Default)]
pub struct AvfxParticleDesc {
    pub kind: AvfxParticleKind,
    pub textures: AvfxTextureBindings,
    pub render: AvfxRenderState,
    pub curves: AvfxParticleCurves,
    pub resolved: AvfxResolvedInstance,
    pub geom: AvfxGeomData,
    pub simple: Option<AvfxSimpleParticle>,
}

#[derive(Clone, Debug)]
pub struct ParsedAvfx {
    pub textures: Vec<String>,
    pub models: Vec<AvfxModel>,
    pub particles: Vec<AvfxParticleDesc>,
    pub binders: Vec<AvfxBinder>,
    pub timeline_binders: Vec<i32>,
    pub trigger_timelines: Vec<Option<usize>>,
    pub timeline_is_kill: Vec<bool>,
    pub sub_emitter_links: usize,
    pub link_warnings: Vec<String>,
    pub revised_pos: [f32; 3],
    pub revised_rot: [f32; 3],
    pub revised_scale: [f32; 3],
    pub revised_color: [f32; 3],
    /// Root `SPFR`: soft-particle fade distance in meters (default 0.25 m).
    pub soft_particle_fade_range: f32,
    /// Root `DLST`: directional light source type (`0` = global/flat ambient, `1` = doc, `2` = env).
    pub dir_light_source_type: u8,
    /// Root `PL1S`: point light 1 source type (`0` = off, `1..=4` = enabled).
    pub point_light1_source: u8,
    /// Root `PL2S`: point light 2 source type (`0` = off, `1..=4` = enabled).
    pub point_light2_source: u8,
}

impl Default for ParsedAvfx {
    fn default() -> Self {
        Self {
            textures: Vec::new(),
            models: Vec::new(),
            particles: Vec::new(),
            binders: Vec::new(),
            timeline_binders: Vec::new(),
            trigger_timelines: Vec::new(),
            timeline_is_kill: Vec::new(),
            sub_emitter_links: 0,
            link_warnings: Vec::new(),
            revised_pos: [0.0; 3],
            revised_rot: [0.0; 3],
            revised_scale: [1.0, 1.0, 1.0],
            revised_color: [1.0, 1.0, 1.0],
            soft_particle_fade_range: 0.25,
            dir_light_source_type: 0,
            point_light1_source: 0,
            point_light2_source: 0,
        }
    }
}

impl ParsedAvfx {
    pub fn prepared_particles(&self) -> impl Iterator<Item = &AvfxParticleDesc> {
        self.particles.iter().take(64)
    }

    #[must_use]
    pub fn particles_for_trigger(&self, trigger: Option<u8>) -> Vec<&AvfxParticleDesc> {
        let Some(tr) = trigger else {
            return self.prepared_particles().collect();
        };
        if tr <= 1 {
            return Vec::new();
        }
        let Some(tl_idx) = self
            .trigger_timelines
            .get(usize::from(tr))
            .copied()
            .flatten()
        else {
            return self.prepared_particles().collect();
        };
        if self.timeline_is_kill.get(tl_idx).copied().unwrap_or(false) {
            return Vec::new();
        }
        if tl_idx >= 32 || self.particles.iter().all(|p| p.resolved.timeline_mask == 0) {
            return self.prepared_particles().collect();
        }
        let bit = 1u32 << tl_idx;
        self.particles
            .iter()
            .filter(|p| (p.resolved.timeline_mask & bit) != 0)
            .take(64)
            .collect()
    }
}
