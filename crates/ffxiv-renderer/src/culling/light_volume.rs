use glam::{Mat4, Vec3, Vec4};

use super::transform_aabb;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::omni_shadow::compute_plane_skew;
use crate::renderer::params::ScissorRect;
use crate::scene::{SceneLight, SceneLightShape};

pub(crate) const CONE_SEGMENTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DepthSideMode {
    Quad,
    Front,
    Back,
}

/// A narrow spotlight uses a +Z unit cone with an outward-wound regular polygonal base.
#[derive(Clone, Copy)]
pub struct SpotVolume {
    pub world: Mat4,
    axis: Vec3,
    length: f32,
    radius: f32,
}

impl SpotVolume {
    pub fn new(
        position: Vec3,
        direction: Vec3,
        range: f32,
        angle_deg: f32,
        falloff_deg: f32,
    ) -> Option<Self> {
        // Match the angular support used by the retail Spot PS parameter packer.
        let inner = angle_deg.clamp(1.0, 170.0);
        let outer = (angle_deg + falloff_deg.max(0.0)).clamp(inner, 175.0);
        if outer >= 144.0 {
            return None;
        }
        let axis = direction.normalize_or(Vec3::NEG_Y);
        let reference = if axis.y.abs() > 0.99 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let right = axis.cross(reference).normalize();
        let up = axis.cross(right);
        let length = range * 1.04;
        let radius = length * (0.5 * outer.to_radians()).tan() * 1.06;
        let world = Mat4::from_cols(
            (right * radius).extend(0.0),
            (up * radius).extend(0.0),
            (axis * length).extend(0.0),
            position.extend(1.0),
        );
        Some(Self {
            world,
            axis,
            length,
            radius,
        })
    }

    pub(crate) fn bounds(&self) -> (Vec3, Vec3, Vec3, f32) {
        let (min, max) = transform_aabb(Vec3::new(-1.0, -1.0, 0.0), Vec3::ONE, self.world, 0.15);
        let half = self.length * 0.5;
        let center = self.world.w_axis.truncate() + self.axis * half;
        (min, max, center, half.hypot(self.radius))
    }

    pub(crate) fn depth_side(&self, camera: Vec3, margin: f32, far: f32) -> DepthSideMode {
        let relative = camera - self.world.w_axis.truncate();
        let z = relative.dot(self.axis);
        let radial = (relative - self.axis * z).length();
        // The circumscribed cone contains every triangle; the inscribed cone fits inside
        // every side face. The annulus stays on the quad even at facet midpoints.
        let side_distance =
            |radius: f32| (radial * self.length - z * radius) / self.length.hypot(radius);
        if z < -margin || z > self.length + margin || side_distance(self.radius) > margin {
            return DepthSideMode::Front;
        }
        let inradius = self.radius * (std::f32::consts::PI / CONE_SEGMENTS as f32).cos();
        if z > margin
            && z < self.length - margin
            && side_distance(inradius) < -margin
            && relative.length() + self.length.hypot(self.radius) < far * 0.92
        {
            return DepthSideMode::Back;
        }
        DepthSideMode::Quad
    }

    pub(crate) fn corners(&self) -> [Vec3; 8] {
        let origin = self.world.w_axis.truncate();
        let ex = self.world.x_axis.truncate();
        let ey = self.world.y_axis.truncate();
        let ez = self.world.z_axis.truncate();
        [
            origin - ex - ey,
            origin + ex - ey,
            origin - ex + ey,
            origin + ex + ey,
            origin - ex - ey + ez,
            origin + ex - ey + ez,
            origin - ex + ey + ez,
            origin + ex + ey + ez,
        ]
    }

    pub(crate) fn contains_bbox(&self, point: Vec3, pad: f32) -> bool {
        let rel = point - self.world.w_axis.truncate();
        let z = rel.dot(self.axis);
        if z < -pad || z > self.length + pad {
            return false;
        }
        let rx = self.world.x_axis.truncate().normalize_or(Vec3::X);
        let ry = self.world.y_axis.truncate().normalize_or(Vec3::Y);
        rel.dot(rx).abs() <= self.radius + pad && rel.dot(ry).abs() <= self.radius + pad
    }
}

/// Precomputed orthonormal OBB volume for a `Line` local light (`[-0.5, +0.5]^3` unit cube).
#[derive(Clone, Copy)]
pub struct LineVolume {
    pub(crate) world: Mat4,
    pub(crate) position: Vec3,
    pub ax: Vec3,
    pub(crate) ay: Vec3,
    pub(crate) az: Vec3,
    pub(crate) hx: f32,
    pub(crate) radius: f32,
    pub(crate) bs_radius: f32,
    pub(crate) aabb_min: Vec3,
    pub(crate) aabb_max: Vec3,
}

impl LineVolume {
    pub fn new(l: &SceneLight) -> Self {
        let sx = l.plane_extents[0].max(0.01);
        let radius = l.effective_range * 1.07;
        let hx = 0.5 * sx + radius;
        let ax = l.world.x_axis.truncate().normalize_or(Vec3::X);
        let ay_hint = l.world.y_axis.truncate().normalize_or(Vec3::Y);
        let az = ax
            .cross(ay_hint)
            .normalize_or(l.world.z_axis.truncate().normalize_or(Vec3::Z));
        let ay = az.cross(ax).normalize_or(ay_hint);
        let rot_t = Mat4::from_cols(
            ax.extend(0.0),
            ay.extend(0.0),
            az.extend(0.0),
            l.position.extend(1.0),
        );
        let (aabb_min, aabb_max) = transform_aabb(
            Vec3::new(-hx, -radius, -radius),
            Vec3::new(hx, radius, radius),
            rot_t,
            0.05,
        );
        let world = Mat4::from_cols(
            (ax * (2.0 * hx)).extend(0.0),
            (ay * (2.0 * radius)).extend(0.0),
            (az * (2.0 * radius)).extend(0.0),
            l.position.extend(1.0),
        );
        Self {
            world,
            position: l.position,
            ax,
            ay,
            az,
            hx,
            radius,
            bs_radius: 0.5 * sx + radius,
            aabb_min,
            aabb_max,
        }
    }

    pub(crate) fn depth_side(&self, camera: Vec3, margin: f32, far: f32) -> DepthSideMode {
        let cam_rel = camera - self.position;
        let lx = cam_rel.dot(self.ax).abs();
        let ly = cam_rel.dot(self.ay).abs();
        let lz = cam_rel.dot(self.az).abs();
        if lx > self.hx + margin || ly > self.radius + margin || lz > self.radius + margin {
            DepthSideMode::Front
        } else if lx < self.hx - margin
            && ly < self.radius - margin
            && lz < self.radius - margin
            && cam_rel.length() + self.bs_radius < far * 0.92
        {
            DepthSideMode::Back
        } else {
            DepthSideMode::Quad
        }
    }

    pub fn corners(&self) -> [Vec3; 8] {
        box_corners(
            self.position,
            self.ax * self.hx,
            self.ay * self.radius,
            self.az * self.radius,
        )
    }

    pub(crate) fn contains_camera(&self, camera: Vec3, pad: f32) -> bool {
        let rel = camera - self.position;
        rel.dot(self.ax).abs() <= self.hx + pad
            && rel.dot(self.ay).abs() <= self.radius + pad
            && rel.dot(self.az).abs() <= self.radius + pad
    }
}

/// Exact skewed parallelepiped volume matching `planelighting.shpk` support:
/// `|hit_x| <= 0.5*(sx + 2*f)`, `|hit_y| <= 0.5*(sy + 2*f)`, `0 <= ray_len <= min(range, clip_max_z)`.
#[derive(Clone, Copy)]
pub(crate) struct FlatVolume {
    pub(crate) world: Mat4,
    pub(crate) center: Vec3,
    pub(crate) half_e0: Vec3,
    pub(crate) half_e1: Vec3,
    pub(crate) half_e2: Vec3,
    slab_normals: [Vec3; 3],
    slab_half_thick: [f32; 3],
    pub(crate) aabb_min: Vec3,
    pub(crate) aabb_max: Vec3,
    pub(crate) bs_radius: f32,
    pub(crate) incidence_cos: f32,
    can_use_box: bool,
}

impl FlatVolume {
    pub(crate) fn new(l: &SceneLight, eval_env: &EvaluatedEnv) -> Self {
        let px = l.world.x_axis.truncate().normalize_or(Vec3::X);
        let py = l.world.y_axis.truncate().normalize_or(Vec3::Y);
        let pz = l.world.z_axis.truncate().normalize_or(Vec3::Z);
        let (_, world_dir, incidence_cos, _) = compute_plane_skew(l, eval_env);

        let sx = l.plane_extents[0].max(0.01);
        let sy = l.plane_extents[1].max(0.01);
        let f = (l.spot_cone_falloff_deg / 50.0).max(0.0001);
        let hx = 0.5 * (sx + 2.0 * f) * 1.02 + 0.05;
        let hy = 0.5 * (sy + 2.0 * f) * 1.02 + 0.05;
        let max_len = l.effective_range.min(l.clip_bounds.max.z).max(0.05);
        let len_pad = max_len * 1.02 + 0.05;
        let z_back = 0.05;

        let mut e0 = px * (2.0 * hx);
        let e1 = py * (2.0 * hy);
        let e2 = world_dir * (len_pad + z_back);
        if e0.cross(e1).dot(e2) < 0.0 {
            e0 = -e0;
        }
        let center = l.position + world_dir * (0.5 * (len_pad - z_back));
        let half_e0 = e0 * 0.5;
        let half_e1 = e1 * 0.5;
        let half_e2 = e2 * 0.5;

        let n0 = e1.cross(e2).normalize_or(px);
        let n1 = e2.cross(e0).normalize_or(py);
        let n2 = e0.cross(e1).normalize_or(pz);
        let t0 = half_e0.dot(n0).abs();
        let t1 = half_e1.dot(n1).abs();
        let t2 = half_e2.dot(n2).abs();

        let corners = box_corners(center, half_e0, half_e1, half_e2);
        let mut aabb_min = Vec3::splat(f32::INFINITY);
        let mut aabb_max = Vec3::splat(f32::NEG_INFINITY);
        let mut bs_radius_sq = 0.0f32;
        for c in corners {
            aabb_min = aabb_min.min(c);
            aabb_max = aabb_max.max(c);
            bs_radius_sq = bs_radius_sq.max(c.distance_squared(center));
        }
        let world = Mat4::from_cols(
            e0.extend(0.0),
            e1.extend(0.0),
            e2.extend(0.0),
            center.extend(1.0),
        );
        let can_use_box = incidence_cos > 0.05 && t0 > 0.02 && t1 > 0.02 && t2 > 0.02;

        Self {
            world,
            center,
            half_e0,
            half_e1,
            half_e2,
            slab_normals: [n0, n1, n2],
            slab_half_thick: [t0, t1, t2],
            aabb_min,
            aabb_max,
            bs_radius: bs_radius_sq.sqrt(),
            incidence_cos,
            can_use_box,
        }
    }

    fn signed_slab_distance(&self, point: Vec3) -> f32 {
        let d = point - self.center;
        let sd0 = d.dot(self.slab_normals[0]).abs() - self.slab_half_thick[0];
        let sd1 = d.dot(self.slab_normals[1]).abs() - self.slab_half_thick[1];
        let sd2 = d.dot(self.slab_normals[2]).abs() - self.slab_half_thick[2];
        sd0.max(sd1).max(sd2)
    }

    pub(crate) fn depth_side(&self, camera: Vec3, margin: f32, far: f32) -> DepthSideMode {
        if !self.can_use_box {
            return DepthSideMode::Quad;
        }
        let sd = self.signed_slab_distance(camera);
        if sd > margin {
            DepthSideMode::Front
        } else if sd < -margin && camera.distance(self.center) + self.bs_radius < far * 0.92 {
            DepthSideMode::Back
        } else {
            DepthSideMode::Quad
        }
    }

    pub(crate) fn contains_camera(&self, camera: Vec3, pad: f32) -> bool {
        !self.can_use_box || self.signed_slab_distance(camera) <= pad
    }

    pub(crate) fn corners(&self) -> [Vec3; 8] {
        box_corners(self.center, self.half_e0, self.half_e1, self.half_e2)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CachedLightGeom {
    Point {
        pos: Vec3,
        radius: f32,
        aabb_min: Vec3,
        aabb_max: Vec3,
        world: Mat4,
    },
    Spot {
        cone: Option<SpotVolume>,
        fallback_radius: f32,
        fallback_world: Mat4,
        aabb_min: Vec3,
        aabb_max: Vec3,
        bs_center: Vec3,
        bs_radius: f32,
    },
    Line {
        vol: LineVolume,
    },
    Flat {
        vol: FlatVolume,
        follows_dir: bool,
    },
}

impl CachedLightGeom {
    pub(crate) fn build(l: &SceneLight, eval_env: &EvaluatedEnv) -> Self {
        match l.shape {
            SceneLightShape::Point => {
                let radius = l.effective_range * 1.07;
                Self::Point {
                    pos: l.position,
                    radius,
                    aabb_min: l.position - Vec3::splat(radius),
                    aabb_max: l.position + Vec3::splat(radius),
                    world: Mat4::from_translation(l.position)
                        * Mat4::from_scale(Vec3::splat(radius)),
                }
            }
            SceneLightShape::Spot => {
                let cone = SpotVolume::new(
                    l.position,
                    l.direction,
                    l.effective_range,
                    l.spot_angle_deg,
                    l.spot_cone_falloff_deg,
                );
                let fallback_radius = l.effective_range * 1.07;
                let fallback_world = Mat4::from_translation(l.position)
                    * Mat4::from_scale(Vec3::splat(fallback_radius));
                let (aabb_min, aabb_max, bs_center, bs_radius) = if let Some(c) = &cone {
                    c.bounds()
                } else {
                    (
                        l.position - Vec3::splat(fallback_radius),
                        l.position + Vec3::splat(fallback_radius),
                        l.position,
                        fallback_radius,
                    )
                };
                Self::Spot {
                    cone,
                    fallback_radius,
                    fallback_world,
                    aabb_min,
                    aabb_max,
                    bs_center,
                    bs_radius,
                }
            }
            SceneLightShape::Line => Self::Line {
                vol: LineVolume::new(l),
            },
            SceneLightShape::Flat => Self::Flat {
                vol: FlatVolume::new(l, eval_env),
                follows_dir: l.follows_directional_light,
            },
        }
    }

    pub(crate) fn bounds(&self) -> (Vec3, Vec3, Vec3, f32) {
        match *self {
            Self::Point {
                pos,
                radius,
                aabb_min,
                aabb_max,
                ..
            } => (aabb_min, aabb_max, pos, radius),
            Self::Spot {
                aabb_min,
                aabb_max,
                bs_center,
                bs_radius,
                ..
            } => (aabb_min, aabb_max, bs_center, bs_radius),
            Self::Line { vol } => (vol.aabb_min, vol.aabb_max, vol.position, vol.bs_radius),
            Self::Flat { vol, .. } => (vol.aabb_min, vol.aabb_max, vol.center, vol.bs_radius),
        }
    }
}

#[derive(Default)]
pub(crate) struct Bank1WaterBounds {
    pub(crate) scissor: Option<ScissorRect>,
    pub(crate) fullscreen: bool,
    pub(crate) union_min: Vec3,
    pub(crate) union_max: Vec3,
    pub(crate) inst_aabbs: Vec<(Vec3, Vec3)>,
}

impl Bank1WaterBounds {
    pub(crate) fn clear(&mut self) {
        self.scissor = None;
        self.fullscreen = false;
        self.union_min = Vec3::splat(f32::INFINITY);
        self.union_max = Vec3::splat(f32::NEG_INFINITY);
        self.inst_aabbs.clear();
    }

    pub(crate) fn overlaps_aabb(&self, min: Vec3, max: Vec3) -> bool {
        if self.fullscreen {
            return true;
        }
        if self.inst_aabbs.is_empty() || !aabbs_overlap(min, max, self.union_min, self.union_max) {
            return false;
        }
        self.inst_aabbs
            .iter()
            .any(|&(wmin, wmax)| aabbs_overlap(min, max, wmin, wmax))
    }
}

#[derive(Default)]
pub(crate) struct LocalLightGeomCache {
    entries: Vec<CachedLightGeom>,
    dirty_lights: Vec<usize>,
    anim_epoch: u64,
    sun_dir: Vec3,
    initialized: bool,
    pub(crate) bank1_water: Bank1WaterBounds,
}

impl LocalLightGeomCache {
    pub(crate) fn mark_dirty(&mut self, li: usize) {
        if self.initialized && !self.dirty_lights.contains(&li) {
            self.dirty_lights.push(li);
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.initialized = false;
        self.dirty_lights.clear();
    }

    pub(crate) fn sync(
        &mut self,
        lights: &[SceneLight],
        animated_lights: &[usize],
        anim_epoch: u64,
        eval_env: &EvaluatedEnv,
    ) {
        if !self.initialized || self.entries.len() != lights.len() {
            self.entries.clear();
            self.entries.reserve(lights.len());
            for l in lights {
                self.entries.push(CachedLightGeom::build(l, eval_env));
            }
            self.dirty_lights.clear();
            self.anim_epoch = anim_epoch;
            self.sun_dir = eval_env.sun_dir;
            self.initialized = true;
            return;
        }
        if !self.dirty_lights.is_empty() {
            for li in self.dirty_lights.drain(..) {
                if let Some(l) = lights.get(li) {
                    self.entries[li] = CachedLightGeom::build(l, eval_env);
                }
            }
        }
        if self.anim_epoch != anim_epoch {
            for &li in animated_lights {
                if let Some(l) = lights.get(li) {
                    self.entries[li] = CachedLightGeom::build(l, eval_env);
                }
            }
            self.anim_epoch = anim_epoch;
        }
        if !self.sun_dir.abs_diff_eq(eval_env.sun_dir, 1e-6) {
            for (li, entry) in self.entries.iter_mut().enumerate() {
                if matches!(
                    entry,
                    CachedLightGeom::Flat {
                        follows_dir: true,
                        ..
                    }
                ) {
                    *entry = CachedLightGeom::build(&lights[li], eval_env);
                }
            }
            self.sun_dir = eval_env.sun_dir;
        }
    }

    pub(crate) fn get(&self, index: usize) -> &CachedLightGeom {
        &self.entries[index]
    }
}

fn box_corners(center: Vec3, hx: Vec3, hy: Vec3, hz: Vec3) -> [Vec3; 8] {
    [
        center - hx - hy - hz,
        center + hx - hy - hz,
        center - hx + hy - hz,
        center + hx + hy - hz,
        center - hx - hy + hz,
        center + hx - hy + hz,
        center - hx + hy + hz,
        center + hx + hy + hz,
    ]
}

const BOX_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

#[derive(Clone, Copy)]
pub(crate) struct ScissorProjection {
    pub(crate) view: Mat4,
    pub(crate) proj: Mat4,
    pub(crate) near: f32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Projects an 8-corner hexahedron (AABB or OBB/parallelepiped) into a conservative screen-space
/// scissor rect, clipping straddling edges against `z_view = -near` instead of falling back to
/// fullscreen whenever a corner crosses behind the near plane.
pub(crate) fn project_obb_scissor(
    corners: &[Vec3; 8],
    sp: ScissorProjection,
    camera_inside: bool,
) -> Option<ScissorRect> {
    if camera_inside {
        return Some(ScissorRect {
            left: 0,
            top: 0,
            right: sp.width as i32,
            bottom: sp.height as i32,
        });
    }
    let z_clip = -(sp.near + 1e-3);
    let mut v = [Vec3::ZERO; 8];
    let mut any_in_front = false;
    for i in 0..8 {
        v[i] = (sp.view * corners[i].extend(1.0)).truncate();
        if v[i].z < z_clip {
            any_in_front = true;
        }
    }
    if !any_in_front {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut push_view_point = |p: Vec3| {
        let clip = sp.proj * Vec4::from((p, 1.0));
        if clip.w > 1e-4 {
            let inv_w = 1.0 / clip.w;
            let nx = clip.x * inv_w;
            let ny = clip.y * inv_w;
            min_x = min_x.min(nx);
            max_x = max_x.max(nx);
            min_y = min_y.min(ny);
            max_y = max_y.max(ny);
        }
    };

    for &p in &v {
        if p.z < z_clip {
            push_view_point(p);
        }
    }
    for &(a, b) in &BOX_EDGES {
        let za = v[a].z;
        let zb = v[b].z;
        if (za < z_clip) != (zb < z_clip) {
            let t = ((z_clip - za) / (zb - za)).clamp(0.0, 1.0);
            push_view_point(v[a].lerp(v[b], t));
        }
    }

    if !min_x.is_finite() || max_x < -1.0 || min_x > 1.0 || max_y < -1.0 || min_y > 1.0 {
        return None;
    }
    let w = sp.width as f32;
    let h = sp.height as f32;
    let left = (((min_x * 0.5 + 0.5) * w).floor() - 1.0).clamp(0.0, w) as i32;
    let right = (((max_x * 0.5 + 0.5) * w).ceil() + 1.0).clamp(0.0, w) as i32;
    let top = (((0.5 - max_y * 0.5) * h).floor() - 1.0).clamp(0.0, h) as i32;
    let bottom = (((0.5 - min_y * 0.5) * h).ceil() + 1.0).clamp(0.0, h) as i32;
    if right <= left || bottom <= top {
        return None;
    }
    Some(ScissorRect {
        left,
        top,
        right,
        bottom,
    })
}

pub(crate) fn project_aabb_scissor(
    min: Vec3,
    max: Vec3,
    sp: ScissorProjection,
    cam_pos: Vec3,
) -> Option<ScissorRect> {
    let pad = sp.near * 2.0 + 0.05;
    let inside = cam_pos.x >= min.x - pad
        && cam_pos.x <= max.x + pad
        && cam_pos.y >= min.y - pad
        && cam_pos.y <= max.y + pad
        && cam_pos.z >= min.z - pad
        && cam_pos.z <= max.z + pad;
    let corners = [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ];
    project_obb_scissor(&corners, sp, inside)
}

pub(crate) fn union_rects(a: ScissorRect, b: ScissorRect) -> ScissorRect {
    ScissorRect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

pub(crate) fn intersect_rects(a: ScissorRect, b: ScissorRect) -> Option<ScissorRect> {
    let left = a.left.max(b.left);
    let top = a.top.max(b.top);
    let right = a.right.min(b.right);
    let bottom = a.bottom.min(b.bottom);
    (right > left && bottom > top).then_some(ScissorRect {
        left,
        top,
        right,
        bottom,
    })
}

pub(crate) fn aabbs_overlap(a_min: Vec3, a_max: Vec3, b_min: Vec3, b_max: Vec3) -> bool {
    a_min.x <= b_max.x
        && a_max.x >= b_min.x
        && a_min.y <= b_max.y
        && a_max.y >= b_min.y
        && a_min.z <= b_max.z
        && a_max.z >= b_min.z
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::camera::Camera;

    fn sample_flat_light() -> SceneLight {
        let pos = Vec3::new(-9.0, 6.0, -6.0);
        // Pointing straight down (-Y) with +X and +Z plane axes.
        let world = Mat4::from_cols(
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.0, -1.0, 0.0, 0.0),
            pos.extend(1.0),
        );
        SceneLight {
            shape: SceneLightShape::Flat,
            position: pos,
            direction: Vec3::NEG_Y,
            world,
            root_world: world,
            world_scale: 1.0,
            base_color_linear: [1.0; 3],
            color_linear: [1.0; 3],
            intensity: 1.0,
            falloff_type: crate::scene::LightFalloffType::Linear,
            range_rate: 1.0,
            effective_range: 7.5,
            attenuation_scale: 1.0,
            spot_angle_deg: 60.0,
            spot_cone_falloff_deg: 0.5,
            flat_skew_rad: [0.0; 2],
            specular_enabled: true,
            bg_shadow_enabled: false,
            char_shadow_enabled: false,
            from_furniture: true,
            owner_furniture_id: None,
            owner: crate::scene::OwnerTag::WORLD,
            is_chandelier: false,
            base_visible: true,
            base_light_active: true,
            editor_hidden: false,
            visible: true,
            anim_seed: 0,
            anim_chain: Vec::new(),
            texture_path: None,
            follows_directional_light: false,
            ssao_omnishadows: false,
            shadow_plane_near: 0.1,
            plane_extents: [3.5, 3.5],
            clip_bounds: Default::default(),
        }
    }

    #[test]
    fn flat_volume_classifies_outside_inside_and_boundary() {
        let env = ZoneEnvironment::default().evaluate(12.0);
        let l = sample_flat_light();
        let vol = FlatVolume::new(&l, &env);
        assert_eq!(
            vol.depth_side(Vec3::new(-4.0, 1.5, 0.0), 0.45, 500.0),
            DepthSideMode::Front
        );
        assert_eq!(
            vol.depth_side(Vec3::new(-9.0, 2.5, -6.0), 0.45, 500.0),
            DepthSideMode::Back
        );
        assert_eq!(
            vol.depth_side(Vec3::new(-9.0, 6.0, -6.0), 0.45, 500.0),
            DepthSideMode::Quad
        );
    }

    #[test]
    fn obb_scissor_clips_straddling_near_plane_tightly() {
        let cam = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
        let view = cam.view_matrix();
        let proj = cam.projection_matrix(16.0 / 9.0);
        // Box strictly on the right side (x in [2, 4]) crossing the near plane (z in [-5, +1]).
        let sp = ScissorProjection {
            view,
            proj,
            near: cam.near,
            width: 1920,
            height: 1080,
        };
        let sc = project_aabb_scissor(
            Vec3::new(2.0, -1.0, -5.0),
            Vec3::new(4.0, 1.0, 1.0),
            sp,
            cam.pos,
        )
        .expect("right-side straddling box should remain visible");
        assert!(sc.left > 960, "left edge should stay on right half: {sc:?}");
        assert_eq!(sc.right, 1920);
    }
}
