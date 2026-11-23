use glam::{Mat4, Vec3};

use super::transform_aabb;

#[cfg(test)]
#[path = "../../tests/graphics/spot_volume.rs"]
mod gpu_tests;

pub(crate) const CONE_SEGMENTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DepthSideMode {
    Quad,
    Front,
    Back,
}

/// A narrow spotlight uses a +Z unit cone with an outward-wound regular polygonal base.
pub(crate) struct SpotVolume {
    pub(crate) world: Mat4,
    axis: Vec3,
    length: f32,
    radius: f32,
}

impl SpotVolume {
    pub(crate) fn new(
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
}
