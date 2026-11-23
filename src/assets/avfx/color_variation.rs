use super::AvfxCurve1;

#[derive(Clone, Debug, Default)]
pub(crate) struct ColorVariation {
    pub(crate) channels: [Option<(u8, AvfxCurve1)>; 4],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ColorSample {
    pub(crate) seed: u32,
    pub(crate) tick: u32,
}

impl ColorVariation {
    pub(crate) fn apply(
        &self,
        rgb: &mut [f32; 3],
        alpha: &mut f32,
        frame: f32,
        sample: ColorSample,
    ) {
        let mut fixed = sample.seed;
        let mut animated = sample.seed ^ sample.tick.wrapping_mul(0x9e37_79b9);
        for (channel, value) in self
            .channels
            .iter()
            .zip(rgb.iter_mut().chain(std::iter::once(alpha)))
        {
            let static_unit = unit(&mut fixed);
            let tick_unit = unit(&mut animated);
            let Some((mode, amplitude)) = channel else {
                continue;
            };
            // 0x1403970E0 quantizes modes 0..2 once at creation. 0x14039A8E0
            // evaluates 3..5 per update and applies the offset before Bri.
            let u = if *mode < 3 { static_unit } else { tick_unit };
            let factor = match mode % 3 {
                0 => 2. * u - 1.,
                1 => u,
                _ => u - 1.,
            };
            let factor = if *mode < 3 {
                (factor * 100.).trunc() * 0.01
            } else {
                factor
            };
            *value += amplitude.eval(frame, 0.) * factor;
        }
    }
}

fn unit(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    f32::from(*state as u16) / 65535.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_and_update_color_ranges_use_their_authored_sampling_modes() {
        let sample = ColorSample { seed: 1, tick: 7 };
        let amplitude = AvfxCurve1 {
            keys: vec![(0., 1.)],
            ..Default::default()
        };
        for mode in 0..6 {
            let mut variation = ColorVariation::default();
            variation.channels[0] = Some((mode, amplitude.clone()));
            let apply = |tick| {
                let mut rgb = [0.; 3];
                let mut alpha = 1.;
                variation.apply(&mut rgb, &mut alpha, 0., ColorSample { tick, ..sample });
                assert_eq!((rgb[1], rgb[2], alpha), (0., 0., 1.));
                rgb[0]
            };
            let value = apply(7);
            let bounds = match mode % 3 {
                0 => -1.0..=1.0,
                1 => 0.0..=1.0,
                _ => -1.0..=0.0,
            };
            assert!(bounds.contains(&value));
            if mode < 3 {
                assert_eq!(value, apply(8));
                assert!((value * 100. - (value * 100.).round()).abs() < 1e-4);
            } else {
                assert_ne!(value, apply(8));
            }
        }
    }
}
