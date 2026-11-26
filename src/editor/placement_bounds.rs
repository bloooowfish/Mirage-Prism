use glam::Vec3;

use crate::scene::collision::ShellCollisionData;
use crate::scene::ids::{HouseSize, ZoneScope};

const EXTERIOR_HEIGHT: f32 = 7.0;

#[derive(Clone, Copy)]
pub(super) struct BoundsTolerance {
    xz: f32,
    y: f32,
}

pub(super) const PLACEMENT: BoundsTolerance = BoundsTolerance { xz: 0.05, y: 0.05 };
// Existing documents get more leeway at the room's edge before validation reports an error.
pub(super) const VALIDATION: BoundsTolerance = BoundsTolerance { xz: 0.35, y: 0.50 };

pub(super) struct PlacementBounds<'a> {
    pub extents: (Vec3, Vec3),
    plot: Option<&'a ShellCollisionData>,
}

impl<'a> PlacementBounds<'a> {
    pub fn resolve(
        scope: ZoneScope,
        size: HouseSize,
        shell: Option<&'a ShellCollisionData>,
        tolerance: BoundsTolerance,
    ) -> Self {
        let measured = shell
            .filter(|s| s.has_placeable_bounds)
            .map(|s| (s.placeable_bounds_min, s.placeable_bounds_max));
        let mut plot = None;
        let extents = match scope {
            ZoneScope::Interior => {
                let (min, max) = measured.unwrap_or_else(|| match size {
                    HouseSize::Apartment | HouseSize::FcRoom => {
                        (Vec3::new(-6.5, -1.0, -8.5), Vec3::new(6.5, 6.5, 8.5))
                    }
                    HouseSize::Small => (Vec3::new(-10.0, -7.5, -10.0), Vec3::new(10.0, 6.5, 14.5)),
                    HouseSize::Medium => {
                        (Vec3::new(-14.5, -8.5, -10.0), Vec3::new(14.5, 12.5, 10.0))
                    }
                    HouseSize::Large => {
                        (Vec3::new(-22.0, -9.5, -18.0), Vec3::new(22.0, 14.5, 16.0))
                    }
                });
                let margin = Vec3::new(tolerance.xz, tolerance.y, tolerance.xz);
                (min - margin, max + margin)
            }
            ZoneScope::Exterior => {
                let (mut min, mut max) =
                    if let Some(bounds) = shell.and_then(|s| s.plot_range_bounds()) {
                        plot = shell;
                        bounds
                    } else if let Some((min, max)) = measured {
                        (
                            min - Vec3::splat(tolerance.xz),
                            max + Vec3::splat(tolerance.xz),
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
                (min, max)
            }
        };
        Self { extents, plot }
    }

    pub fn contains(&self, pos: Vec3) -> bool {
        let (min, max) = self.extents;
        pos.cmpge(min).all()
            && pos.cmple(max).all()
            && self
                .plot
                .is_none_or(|shell| shell.contains_in_plot_range(pos))
    }
}
