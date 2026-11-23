/// Logical indices come from EnvLocation paths. GPU cube indices are dense after loading.
#[derive(Debug, Default)]
pub(crate) struct EnvSlicePlan {
    physical: Vec<Option<u32>>,
    count: u32,
}

impl EnvSlicePlan {
    pub(crate) fn from_loaded(flags: impl IntoIterator<Item = bool>) -> Self {
        let mut count = 0;
        let physical = flags
            .into_iter()
            .map(|loaded| {
                loaded.then(|| {
                    let index = count;
                    count += 1;
                    index
                })
            })
            .collect();
        Self { physical, count }
    }

    pub(crate) fn has_cubemap(&self) -> bool {
        self.count != 0
    }

    pub(crate) fn physical(&self, logical: u32) -> u32 {
        // Slot zero is the first successful map or the black fallback.
        self.physical
            .get(logical as usize)
            .copied()
            .flatten()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::env::{ZoneEnvSpace, ZoneEnvironment};
    use crate::renderer::params::{pack_ambient_param_array_multi, pack_ambient_param_single};
    use glam::Mat4;

    impl crate::tests::logic::regressions::ProbeSlices {
        pub(crate) fn env_slices_resolve_empty_missing_and_dense_paths() {
            for (flags, expected) in [
                (vec![], vec![]),
                (vec![false, false], vec![0, 0]),
                (vec![false, true], vec![0, 0]),
                (vec![true, false], vec![0, 0]),
                (vec![true, false, true], vec![0, 0, 1]),
                (vec![false, true, true], vec![0, 0, 1]),
                (vec![true; 3], vec![0, 1, 2]),
            ] {
                let plan = EnvSlicePlan::from_loaded(flags.iter().copied());
                assert_eq!(plan.has_cubemap(), flags.contains(&true));
                assert_eq!(plan.physical(999), 0);
                let actual: Vec<_> = (0..flags.len()).map(|i| plan.physical(i as u32)).collect();
                assert_eq!(actual, expected);
            }
        }
        pub(crate) fn env_slices_reach_single_volume_and_global_shader_rows() {
            let zone = ZoneEnvironment {
                env_spaces: vec![ZoneEnvSpace {
                    shape: 1,
                    half_extents: glam::Vec3::splat(2.0),
                    env_map_slice: 2,
                    ..Default::default()
                }],
                ..Default::default()
            };
            let eval = zone.evaluate(12.0);
            let map = EnvSlicePlan::from_loaded([true, false, true]);
            let component = |bytes: &[u8], row: usize, lane: usize| {
                let offset = (row * 4 + lane) * 4;
                f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
            };
            let single =
                pack_ambient_param_single(&zone, &eval, Mat4::IDENTITY, 1., true, map.physical(2));
            assert_eq!(
                (component(&single, 5, 3), component(&single, 9, 1)),
                (1., 1.)
            );
            let array =
                pack_ambient_param_array_multi(&zone, &eval, Mat4::IDENTITY, 1., &map, 1, 12.);
            assert_eq!(u32::from_le_bytes(array[..4].try_into().unwrap()), 2);
            assert_eq!(component(&array, 4 + 5, 3), 1.);
            assert_eq!(component(&array, 4 + 12 + 5, 3), 0.);
        }
    }
}
