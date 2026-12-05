//! Per-frame breakdown records that complement the pass timing table.

use super::counters::VfxCpuStage;

/// Draw path a visible local light takes in the main `LocalLights` bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalLightPath {
    /// Camera-inside fallback: scissored full-screen quad.
    Quad,
    SphereFront,
    SphereBack,
    Cone,
    Box,
}

/// Visible local-light counts and scissor coverage for one frame (or a per-frame mean).
///
/// Scissor coverage is in pixels; `Quad` lights shade every scissored pixel, while volume lights
/// shade at most their scissor area, so `quad_scissor_px / (w*h)` lower-bounds the quad share of
/// `LocalLights` PS/px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LocalLightPathStats {
    pub(crate) quad: f64,
    pub(crate) sphere_front: f64,
    pub(crate) sphere_back: f64,
    pub(crate) cone: f64,
    pub(crate) boxes: f64,
    pub(crate) quad_scissor_px: f64,
    pub(crate) volume_scissor_px: f64,
}

impl LocalLightPathStats {
    pub(crate) fn record(&mut self, path: LocalLightPath, scissor_px: f64) {
        match path {
            LocalLightPath::Quad => self.quad += 1.0,
            LocalLightPath::SphereFront => self.sphere_front += 1.0,
            LocalLightPath::SphereBack => self.sphere_back += 1.0,
            LocalLightPath::Cone => self.cone += 1.0,
            LocalLightPath::Box => self.boxes += 1.0,
        }
        if path == LocalLightPath::Quad {
            self.quad_scissor_px += scissor_px;
        } else {
            self.volume_scissor_px += scissor_px;
        }
    }

    pub(crate) fn total(&self) -> f64 {
        self.quad + self.sphere_front + self.sphere_back + self.cone + self.boxes
    }

    /// Field-wise mean over frames.
    pub(crate) fn mean(samples: &[Self]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut acc = Self::default();
        for s in samples {
            acc.quad += s.quad;
            acc.sphere_front += s.sphere_front;
            acc.sphere_back += s.sphere_back;
            acc.cone += s.cone;
            acc.boxes += s.boxes;
            acc.quad_scissor_px += s.quad_scissor_px;
            acc.volume_scissor_px += s.volume_scissor_px;
        }
        let n = samples.len() as f64;
        Self {
            quad: acc.quad / n,
            sphere_front: acc.sphere_front / n,
            sphere_back: acc.sphere_back / n,
            cone: acc.cone / n,
            boxes: acc.boxes / n,
            quad_scissor_px: acc.quad_scissor_px / n,
            volume_scissor_px: acc.volume_scissor_px / n,
        }
    }

    pub(crate) fn report_line(&self, width: u32, height: u32) -> String {
        let screen = (f64::from(width) * f64::from(height)).max(1.0);
        format!(
            "LocalLights paths/frame: total={:.1} quad={:.1} sphere_front={:.1} sphere_back={:.1} cone={:.1} box={:.1} | scissor screens: quad={:.2} volume={:.2}",
            self.total(),
            self.quad,
            self.sphere_front,
            self.sphere_back,
            self.cone,
            self.boxes,
            self.quad_scissor_px / screen,
            self.volume_scissor_px / screen,
        )
    }
}

/// Converts a per-frame nanosecond delta array into milliseconds.
pub(crate) fn substage_delta_ms(
    start: &[u64; VfxCpuStage::COUNT],
    end: &[u64; VfxCpuStage::COUNT],
) -> [f64; VfxCpuStage::COUNT] {
    std::array::from_fn(|i| end[i].saturating_sub(start[i]) as f64 / 1_000_000.0)
}
