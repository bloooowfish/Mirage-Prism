//! Startup load-time breakdown (`--profile-passes` load report).

use std::sync::Arc;
use std::time::Instant;

/// Per-file `.shpk` read/parse cost inside the parallel `shpk` stage.
///
/// `read_thread_ms`/`parse_thread_ms` are summed across worker threads (CPU time, not wall), so
/// they can exceed the stage wall time; `slowest_ms` bounds the parallel critical path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShpkLoadStats {
    pub files: u32,
    pub bytes: u64,
    pub read_thread_ms: f64,
    pub parse_thread_ms: f64,
    pub slowest_ms: f64,
    pub slowest_bytes: u64,
    pub slowest_path: Option<Arc<str>>,
}

impl ShpkLoadStats {
    pub(crate) fn record(&mut self, path: &str, bytes: u64, read_ms: f64, parse_ms: f64) {
        self.files += 1;
        self.bytes += bytes;
        self.read_thread_ms += read_ms;
        self.parse_thread_ms += parse_ms;
        let total = read_ms + parse_ms;
        if total > self.slowest_ms {
            self.slowest_ms = total;
            self.slowest_bytes = bytes;
            self.slowest_path = Some(Arc::from(path));
        }
    }

    #[must_use]
    pub fn report_line(&self) -> String {
        const MIB: f64 = 1024.0 * 1024.0;
        format!(
            "shpk detail: files={} size={:.1} MiB | thread-sum read={:.1} ms parse={:.1} ms | slowest={:.1} ms ({:.1} MiB) {}",
            self.files,
            self.bytes as f64 / MIB,
            self.read_thread_ms,
            self.parse_thread_ms,
            self.slowest_ms,
            self.slowest_bytes as f64 / MIB,
            self.slowest_path.as_deref().unwrap_or("-"),
        )
    }
}

/// Sub-stage timings of `gpu.batches` (MDL + MTRL + ShPk + shaders + textures + compile).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatchLoadBreakdown {
    /// `prefetch_scene_models`: MDL read/decode + vertex/index buffer creation.
    pub models_ms: f64,
    /// Draw-item grouping into `(mtrl, mdl, mesh)` batch keys.
    pub group_ms: f64,
    /// Wait for (and adoption of) the background scene decode (`SceneAssetPrefetch::take`).
    pub prefetch_wait_ms: f64,
    /// Material (`.mtrl`) read + parse.
    pub mtrl_ms: f64,
    /// Shader package (`.shpk`) read + parse.
    pub shpk_ms: f64,
    /// Pass-resource collection + VS/PS bytecode staging.
    pub shaders_ms: f64,
    /// Texture read/decode + `CreateTexture2D`, overlapped with VS/PS creation.
    pub textures_ms: f64,
    /// Serial per-batch compile loop (material variants, layouts, instance setup).
    pub compile_ms: f64,
    /// Read/parse split of `shpk_ms` (not part of `rows()`/`sum_ms()`).
    pub shpk: ShpkLoadStats,
}

impl BatchLoadBreakdown {
    #[must_use]
    pub fn rows(&self) -> [(&'static str, f64); 8] {
        [
            ("models (mdl read+VB/IB)", self.models_ms),
            ("group draw items", self.group_ms),
            ("scene prefetch wait", self.prefetch_wait_ms),
            ("mtrl read+parse", self.mtrl_ms),
            ("shpk read+parse", self.shpk_ms),
            ("stage shaders (collect)", self.shaders_ms),
            ("textures (read+create)", self.textures_ms),
            ("compile loop", self.compile_ms),
        ]
    }

    #[must_use]
    pub fn sum_ms(&self) -> f64 {
        self.rows().iter().map(|(_, ms)| ms).sum()
    }
}

/// Monotonic lap clock for nested load sub-stages.
pub(crate) struct StageClock {
    last: Instant,
}

impl StageClock {
    pub(crate) fn start() -> Self {
        Self {
            last: Instant::now(),
        }
    }

    pub(crate) fn lap(&mut self) -> f64 {
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        ms
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoadProfile {
    /// Wait for the device-prefetch thread before renderer creation (0 when created inline).
    pub device_join_ms: f64,
    /// `D3D11CreateDevice` time on the device-prefetch thread. It overlaps asset and scene
    /// loading, so it is reported beside the stages rather than added to them.
    pub device_create_ms: Option<f64>,
    pub gpu_device_ms: f64,
    pub shaders_hlsl_ms: f64,
    pub gpu_cache_ms: f64,
    pub native_passes_ms: f64,
    pub gtao_init_ms: f64,
    pub post_init_ms: f64,
    pub states_systex_ms: f64,
    pub cubemap_ms: f64,
    pub ssr_init_ms: f64,
    pub caustics_init_ms: f64,
    pub batches_ms: f64,
    pub batches: BatchLoadBreakdown,
    pub light_gobos_ms: f64,
    pub vfx_prep_ms: f64,
    pub hiz_scratch_ms: f64,
    pub gpu_init_total_ms: f64,
    /// Initial character spawn after `gpu_init` (`finish_initial_characters`).
    pub characters_init_ms: f64,
}

/// One printed row of the load report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadReportRow {
    pub label: &'static str,
    pub ms: f64,
    /// Sub-stage rows are excluded from share totals.
    pub nested: bool,
}

impl LoadProfile {
    pub(crate) fn log_initialization(&self, stats: &crate::renderer::types::RenderStats) {
        tracing::debug!(target: "mirage_prism::renderer::d3d11", operation = "renderer_initialize",
            device_ms = self.gpu_device_ms, shader_ms = self.shaders_hlsl_ms,
            postprocess_ms = self.post_init_ms, characters_ms = self.characters_init_ms,
            vertex_shaders = stats.vs_count, pixel_shaders = stats.ps_count,
            draw_calls = stats.draw_calls, "Renderer initialization timings");
    }

    /// Ordered report rows; the final `unaccounted` row is
    /// `total - (assets + scene + device_join + gpu_init + characters)`.
    #[must_use]
    pub fn report_rows(&self, assets_ms: f64, scene_ms: f64, total_ms: f64) -> Vec<LoadReportRow> {
        let top = |label, ms| LoadReportRow {
            label,
            ms,
            nested: false,
        };
        let mut rows = vec![
            top("assets (GameAssets::open)", assets_ms),
            top("scene (Scene::build)", scene_ms),
            top("device_join (prefetch wait)", self.device_join_ms),
            top("gpu.device_targets", self.gpu_device_ms),
            top("gpu.shaders_hlsl (D3DCompile)", self.shaders_hlsl_ms),
            top("gpu.cache_init", self.gpu_cache_ms),
            top("gpu.native_passes (shpk+PS)", self.native_passes_ms),
            top("gpu.gtao_init", self.gtao_init_ms),
            top("gpu.post_init (D3DCompile+RT)", self.post_init_ms),
            top("gpu.states_systex", self.states_systex_ms),
            top("gpu.cubemap", self.cubemap_ms),
            top("gpu.ssr_init", self.ssr_init_ms),
            top("gpu.caustics_init", self.caustics_init_ms),
            top("gpu.batches (mdl+mtrl+tex)", self.batches_ms),
        ];
        rows.extend(self.batches.rows().map(|(label, ms)| LoadReportRow {
            label,
            ms,
            nested: true,
        }));
        rows.extend([
            top("gpu.light_gobos", self.light_gobos_ms),
            top("gpu.vfx_prep (apricot+avfx)", self.vfx_prep_ms),
            top("gpu.hiz_scratch", self.hiz_scratch_ms),
            top("characters_init (post gpu_init)", self.characters_init_ms),
        ]);
        let accounted = assets_ms
            + scene_ms
            + self.device_join_ms
            + self.gpu_init_total_ms
            + self.characters_init_ms;
        rows.push(top("unaccounted", (total_ms - accounted).max(0.0)));
        rows
    }

    pub fn print_report(
        &self,
        assets_ms: f64,
        scene_ms: f64,
        total_ms: f64,
        warmup_frame0_ms: Option<f64>,
    ) {
        println!(
            "[profile-load] Startup Load Breakdown (total={total_ms:.1} ms, gpu_init={:.1} ms, characters={:.1} ms):",
            self.gpu_init_total_ms, self.characters_init_ms
        );
        println!("  {:<34} {:>10} {:>8}", "Stage", "Time (ms)", "Share");
        let denom = total_ms.max(1e-6);
        for row in self.report_rows(assets_ms, scene_ms, total_ms) {
            if row.nested {
                println!(
                    "    - {:<30} {:>10.2} {:>7.1}%",
                    row.label,
                    row.ms,
                    row.ms * 100.0 / denom
                );
            } else {
                println!(
                    "  {:<34} {:>10.2} {:>7.1}%",
                    row.label,
                    row.ms,
                    row.ms * 100.0 / denom
                );
            }
        }
        if let Some(create_ms) = self.device_create_ms {
            println!(
                "      device: D3D11CreateDevice={create_ms:.1} ms on the prefetch thread, join wait={:.1} ms",
                self.device_join_ms
            );
        }
        if self.batches.shpk.files > 0 {
            println!("      {}", self.batches.shpk.report_line());
        }
        if let Some(f0) = warmup_frame0_ms {
            println!(
                "  {:<34} {:>10.2} {:>8}",
                "frame0_warmup (incl shadow bake)", f0, "-"
            );
        }
    }
}

pub(crate) struct LoadTimer {
    start: Instant,
    clock: StageClock,
    profile: LoadProfile,
}

impl LoadTimer {
    pub(crate) fn start() -> Self {
        Self {
            start: Instant::now(),
            clock: StageClock::start(),
            profile: LoadProfile::default(),
        }
    }

    pub(crate) fn lap(&mut self) -> f64 {
        self.clock.lap()
    }

    pub(crate) fn finish(mut self) -> LoadProfile {
        self.profile.gpu_init_total_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        self.profile
    }

    pub(crate) fn profile_mut(&mut self) -> &mut LoadProfile {
        &mut self.profile
    }
}
