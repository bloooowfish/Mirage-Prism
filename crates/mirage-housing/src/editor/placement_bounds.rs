use glam::Vec3;

use crate::housing_scene::ids::{HouseSize, ZoneScope};
use crate::scene::collision::ShellCollisionData;

const EXTERIOR_HEIGHT: f32 = 7.0;
pub(super) const INTERIOR_SPHERE_RADIUS: f32 = 50.0;
const FALLBACK_EXTERIOR_XZ_MARGIN: f32 = 0.05;

enum BoundsShape<'a> {
    InteriorSphere(f32),
    ExteriorPlot(Option<&'a ShellCollisionData>),
}

pub(super) struct PlacementBounds<'a> {
    pub extents: (Vec3, Vec3),
    shape: BoundsShape<'a>,
}

impl<'a> PlacementBounds<'a> {
    pub fn resolve(
        scope: ZoneScope,
        size: HouseSize,
        shell: Option<&'a ShellCollisionData>,
    ) -> Self {
        match scope {
            ZoneScope::Interior => Self {
                extents: (
                    Vec3::splat(-INTERIOR_SPHERE_RADIUS),
                    Vec3::splat(INTERIOR_SPHERE_RADIUS),
                ),
                shape: BoundsShape::InteriorSphere(INTERIOR_SPHERE_RADIUS),
            },
            ZoneScope::Exterior => {
                let measured = shell
                    .filter(|s| s.has_placeable_bounds)
                    .map(|s| (s.placeable_bounds_min, s.placeable_bounds_max));
                let mut plot = None;
                let (mut min, mut max) =
                    if let Some(bounds) = shell.and_then(|s| s.plot_range_bounds()) {
                        plot = shell;
                        bounds
                    } else if let Some((min, max)) = measured {
                        (
                            min - Vec3::splat(FALLBACK_EXTERIOR_XZ_MARGIN),
                            max + Vec3::splat(FALLBACK_EXTERIOR_XZ_MARGIN),
                        )
                    } else {
                        let half = match size {
                            HouseSize::Small => Vec3::new(12.0, 0.0, 12.0),
                            HouseSize::Medium => Vec3::new(16.0, 0.0, 16.0),
                            HouseSize::Large => Vec3::new(20.0, 0.0, 24.0),
                            HouseSize::Apartment | HouseSize::FcRoom => Vec3::ZERO,
                        };
                        (-half, half)
                    };
                min.y = -EXTERIOR_HEIGHT;
                max.y = EXTERIOR_HEIGHT;
                Self {
                    extents: (min, max),
                    shape: BoundsShape::ExteriorPlot(plot),
                }
            }
        }
    }

    pub fn contains(&self, pos: Vec3) -> bool {
        if !pos.is_finite() {
            return false;
        }
        match self.shape {
            BoundsShape::InteriorSphere(radius) => pos.length_squared() <= radius * radius,
            BoundsShape::ExteriorPlot(plot) => {
                let (min, max) = self.extents;
                pos.cmpge(min).all()
                    && pos.cmple(max).all()
                    && plot.is_none_or(|shell| shell.contains_in_plot_range(pos))
            }
        }
    }
}

pub(super) fn clamp_to_interior_sphere(pos: Vec3) -> Vec3 {
    if !pos.is_finite() {
        return Vec3::ZERO;
    }
    let r_sq = INTERIOR_SPHERE_RADIUS * INTERIOR_SPHERE_RADIUS;
    let len_sq = pos.length_squared();
    if len_sq <= r_sq {
        return pos;
    }
    let mut clamped = pos * (INTERIOR_SPHERE_RADIUS / len_sq.sqrt());
    if clamped.length_squared() > r_sq {
        clamped *= 1.0 - 1e-6;
    }
    clamped
}
