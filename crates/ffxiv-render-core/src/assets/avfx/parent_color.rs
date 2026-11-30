use super::{AvfxCurve1, AvfxCurve3};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorInheritance {
    None,
    AtBirth,
    Live,
}

impl ColorInheritance {
    pub(crate) fn from_tag(value: i32) -> Self {
        // 0x1403CAB80 maps the ItPr/ItEm PICo values onto the draw dispatch at 0x1403E8317.
        match value {
            1 => Self::AtBirth,
            2 | 8 => Self::Live,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EmitterColor {
    pub(crate) rgb: AvfxCurve3,
    pub(crate) alpha: AvfxCurve1,
    pub(crate) alpha_scale: AvfxCurve1,
    pub(crate) brightness: AvfxCurve1,
}

#[derive(Clone, Debug)]
pub(crate) struct ParentColorSource {
    pub(crate) mode: ColorInheritance,
    pub(crate) color: Arc<EmitterColor>,
    pub(crate) start: f32,
    pub(crate) loop_start: f32,
    pub(crate) loop_end: f32,
}

impl ParentColorSource {
    pub(crate) fn frame_at(&self, elapsed: f32) -> f32 {
        let frame = self.start + elapsed;
        if self.loop_end > self.loop_start && frame >= self.loop_end {
            self.loop_start + (frame - self.loop_end).rem_euclid(self.loop_end - self.loop_start)
        } else {
            frame
        }
    }

    pub(crate) fn modulate(&self, tint: &mut [f32; 4], frame: f32) {
        let rgb = self.color.rgb.eval(frame, [1.; 3]);
        let brightness = self.color.brightness.eval(frame, 1.);
        for (channel, factor) in tint[..3].iter_mut().zip(rgb) {
            *channel *= factor * brightness;
        }
        tint[3] *= self.color.alpha.eval(frame, 1.) * self.color.alpha_scale.eval(frame, 1.);
    }
}
