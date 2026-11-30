use super::DAY_SECONDS;
use super::curves::{TimedKey, lerp, sample_cyclic};

#[derive(Clone, Copy, Debug)]
struct GlareKey<const N: usize> {
    time: f32,
    values: [f32; N],
}

impl<const N: usize> TimedKey for GlareKey<N> {
    fn time_sec(&self) -> f32 {
        self.time
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GlareTimeline {
    surface: Vec<GlareKey<3>>,
    sky: Vec<GlareKey<2>>,
}

fn key<const N: usize>(time: f32, values: [f32; N]) -> Option<GlareKey<N>> {
    (time.is_finite() && values.iter().all(|v| v.is_finite())).then_some(GlareKey {
        time: time.rem_euclid(DAY_SECONDS),
        values,
    })
}

fn sample<const N: usize>(keys: &[GlareKey<N>], time: f32) -> [f32; N] {
    if keys.is_empty() {
        return [0.0; N];
    }
    sample_cyclic(keys, time, |a, b, t| GlareKey {
        time,
        values: std::array::from_fn(|i| lerp(a.values[i], b.values[i], t)),
    })
    .values
}

impl GlareTimeline {
    pub(super) fn collect_surface(&mut self, keys: &[physis::envs::Wetness]) {
        // 7.58 loader 0x140081004 rearranges idx8 disk offsets +0x0c, +0x08, +0x10.
        self.surface.extend(keys.iter().filter_map(|v| {
            key(
                v.time,
                [v.character_wetness, v.world_wetness_parameter0, v.unk5],
            )
        }));
    }

    pub(super) fn collect_sky(&mut self, keys: &[physis::envs::Starfield]) {
        // 0x140083950 and 0x1400839c7 populate the two other EnvSimulator::Update inputs.
        self.sky
            .extend(keys.iter().filter_map(|v| key(v.time, [v.unk5, v.unk7])));
    }

    pub(super) fn extend(&mut self, other: Self) {
        self.surface.extend(other.surface);
        self.sky.extend(other.sky);
    }

    pub(super) fn sort(&mut self) {
        self.surface.sort_by(|a, b| a.time.total_cmp(&b.time));
        self.sky.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    pub(super) fn sample(&self, time: f32) -> [f32; 5] {
        let [x, y, z] = sample(&self.surface, time);
        let [a, b] = sample(&self.sky, time);
        [x, y, z, a, b]
    }
}

pub(crate) fn normalized_glare(values: [f32; 5]) -> [f32; 2] {
    let divisor = values.iter().copied().fold(1.0, f32::max);
    [values[0] / divisor, values[1] / divisor]
}

/// Retail `EnvManager` (`0x140070760:1213-1241`, `0x14035E360:2303`) `cMergeWeight.x`:
/// undoes `1 / max(1.0, max_glare)` in `cb_common[2].xy`, or `0.0` when all glare terms are zero.
pub(crate) fn glare_merge_weight_x(values: [f32; 5]) -> f32 {
    let max_glare = values.iter().copied().fold(0.0_f32, f32::max);
    if max_glare <= 0.0 {
        0.0
    } else {
        max_glare.max(1.0)
    }
}
