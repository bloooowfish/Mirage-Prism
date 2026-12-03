use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct FrameTiming {
    previous: Option<Instant>,
    elapsed: Duration,
    samples: u32,
}

impl FrameTiming {
    pub(super) fn begin(&mut self, now: Instant) -> f32 {
        let Some(previous) = self.previous.replace(now) else {
            return 0.0;
        };
        let interval = now.duration_since(previous);
        self.elapsed += interval;
        self.samples += 1;
        interval.min(Duration::from_millis(100)).as_secs_f32()
    }

    pub(super) fn reset_idle_gap(&mut self) {
        self.previous = None;
    }

    pub(super) fn take_display(&mut self) -> Option<(f64, f64)> {
        if self.elapsed < Duration::from_millis(250) || self.samples == 0 {
            return None;
        }
        let mean = self.elapsed.as_secs_f64() / f64::from(self.samples);
        self.elapsed = Duration::ZERO;
        self.samples = 0;
        Some((1.0 / mean, 1000.0 * mean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn measure(intervals: &[u64]) -> (Vec<f32>, (f64, f64)) {
        let mut stats = FrameTiming::default();
        let mut at = Instant::now();
        assert_eq!(stats.begin(at), 0.0);
        assert_eq!(stats.take_display(), None);
        let mut movement = Vec::new();
        for &ms in intervals {
            at += Duration::from_millis(ms);
            movement.push(stats.begin(at));
        }
        let display = stats.take_display().unwrap();
        assert_eq!(stats.take_display(), None);
        (movement, display)
    }
    impl crate::tests::logic::regressions::FrameTiming {
        pub(crate) fn five_fps_keeps_real_time_and_caps_camera_steps() {
            let (steps, (fps, ms)) = measure(&[200; 5]);
            assert_eq!(steps, [0.1; 5]);
            assert!((fps - 5.0).abs() < 1e-6 && (ms - 200.0).abs() < 1e-6);
        }
        pub(crate) fn a_long_frame_counts_fully_towards_the_mean() {
            let (steps, (fps, ms)) = measure(&[16, 16, 268]);
            assert_eq!(steps, [0.016, 0.016, 0.1]);
            assert!((fps - 10.0).abs() < 1e-6 && (ms - 100.0).abs() < 1e-6);
        }
    }
}
