//! Wall-clock sub-stages of scene construction for the `--profile-passes` load report.

use std::time::Instant;

/// Exclusive time and call count of one leaf asset load kind inside the builder.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeafTiming {
    pub ms: f64,
    pub count: u32,
}

impl LeafTiming {
    /// Adds the wall time elapsed since `started` as one load.
    pub fn add_since(&mut self, started: Instant) {
        self.ms += started.elapsed().as_secs_f64() * 1000.0;
        self.count += 1;
    }

    #[must_use]
    pub fn delta(self, before: Self) -> Self {
        Self {
            ms: (self.ms - before.ms).max(0.0),
            count: self.count.saturating_sub(before.count),
        }
    }
}

/// Leaf asset loads performed while traversing layers (cache misses only).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneLeafTimings {
    /// SGB read + parse + timeline/override extraction.
    pub sgb: LeafTiming,
    /// MDL header read + meta-only parse + material path resolution.
    pub mdl_meta: LeafTiming,
    /// Collision `.pcb` read + parse.
    pub pcb: LeafTiming,
}

impl SceneLeafTimings {
    #[must_use]
    pub fn delta(self, before: Self) -> Self {
        Self {
            sgb: self.sgb.delta(before.sgb),
            mdl_meta: self.mdl_meta.delta(before.mdl_meta),
            pcb: self.pcb.delta(before.pcb),
        }
    }

    fn rows(self) -> [(&'static str, LeafTiming); 3] {
        [
            ("sgb read+parse", self.sgb),
            ("mdl meta read+parse", self.mdl_meta),
            ("pcb collision", self.pcb),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneBuildStage {
    pub label: &'static str,
    pub ms: f64,
    /// Load count for nested leaf rows; `None` for top-level stages.
    pub count: Option<u32>,
}

/// Ordered build stages. Top-level stages are sequential wall-clock laps; nested leaf rows are
/// exclusive time already contained in the preceding top-level stage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneBuildProfile {
    pub stages: Vec<SceneBuildStage>,
}

impl SceneBuildProfile {
    pub fn push(&mut self, label: &'static str, ms: f64) {
        self.stages.push(SceneBuildStage {
            label,
            ms,
            count: None,
        });
    }

    /// Pushes a top-level stage followed by its non-empty leaf-load rows.
    pub fn push_with_leaves(&mut self, label: &'static str, ms: f64, leaves: SceneLeafTimings) {
        self.push(label, ms);
        for (leaf_label, leaf) in leaves.rows() {
            if leaf.count > 0 {
                self.stages.push(SceneBuildStage {
                    label: leaf_label,
                    ms: leaf.ms,
                    count: Some(leaf.count),
                });
            }
        }
    }

    /// Sum of top-level stages (nested leaf rows excluded).
    #[must_use]
    pub fn top_level_ms(&self) -> f64 {
        self.stages
            .iter()
            .filter(|s| s.count.is_none())
            .map(|s| s.ms)
            .sum()
    }

    pub fn print_report(&self, scene_ms: f64) {
        if self.stages.is_empty() {
            return;
        }
        println!(
            "[profile-scene] Scene::build breakdown (scene={scene_ms:.1} ms, staged={:.1} ms):",
            self.top_level_ms()
        );
        for stage in &self.stages {
            match stage.count {
                None => println!("  {:<34} {:>10.2}", stage.label, stage.ms),
                Some(n) => println!("    - {:<30} {:>10.2}  (n={n})", stage.label, stage.ms),
            }
        }
    }
}

/// Monotonic lap clock for sequential build stages.
pub struct LapClock {
    last: Instant,
}

impl LapClock {
    #[must_use]
    pub fn start() -> Self {
        Self {
            last: Instant::now(),
        }
    }

    pub fn lap(&mut self) -> f64 {
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        ms
    }
}
