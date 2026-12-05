mod counters;
mod detail;
mod load;

use std::time::Instant;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_QUERY_DATA_PIPELINE_STATISTICS, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC,
    D3D11_QUERY_PIPELINE_STATISTICS, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT,
    ID3D11Device, ID3D11DeviceContext, ID3D11Query,
};

pub(crate) use self::counters::{
    VfxCpuStage, dynamic_upload_count, note_dynamic_upload, note_vfx_cpu_stage,
    vfx_cpu_stage_snapshot,
};
pub(crate) use self::detail::{LocalLightPath, LocalLightPathStats};
pub use self::load::{BatchLoadBreakdown, LoadProfile, LoadReportRow, ShpkLoadStats};
pub(crate) use self::load::{LoadTimer, StageClock};
use super::gpu_wait::read_query_data;

const MAX_TIMESTAMP_SLOTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum ProfilePass {
    FramePrep = 0,
    OmniShadow,
    VfxSim,
    OpaqueCullClear,
    DepthPrepass,
    GBuffer,
    Decals,
    HiZBuild,
    Gtao,
    ViewPos,
    DirShadowLight,
    LocalLights,
    Bank1Water,
    Composite,
    GlareCapture,
    Ssr,
    WaterCaustics,
    WaterHdrCopy,
    WaterSurface,
    Fog,
    Transparent,
    Lightshaft,
    VfxForward,
    PostPreTonemap,
    PostTonemap,
    ToneAdjust,
}

impl ProfilePass {
    pub(super) const COUNT: usize = 26;

    const ALL: [Self; Self::COUNT] = [
        Self::FramePrep,
        Self::OmniShadow,
        Self::VfxSim,
        Self::OpaqueCullClear,
        Self::DepthPrepass,
        Self::GBuffer,
        Self::Decals,
        Self::HiZBuild,
        Self::Gtao,
        Self::ViewPos,
        Self::DirShadowLight,
        Self::LocalLights,
        Self::Bank1Water,
        Self::Composite,
        Self::GlareCapture,
        Self::Ssr,
        Self::WaterCaustics,
        Self::WaterHdrCopy,
        Self::WaterSurface,
        Self::Fog,
        Self::Transparent,
        Self::Lightshaft,
        Self::VfxForward,
        Self::PostPreTonemap,
        Self::PostTonemap,
        Self::ToneAdjust,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::FramePrep => "FramePrep",
            Self::OmniShadow => "OmniShadow",
            Self::VfxSim => "VfxSim",
            Self::OpaqueCullClear => "OpaqueCull+Clear",
            Self::DepthPrepass => "DepthPrepass",
            Self::GBuffer => "GBuffer+DepthCopy",
            Self::Decals => "Decals",
            Self::HiZBuild => "HiZBuild",
            Self::Gtao => "GTAO+Velocity",
            Self::ViewPos => "ViewPos",
            Self::DirShadowLight => "DirShadow+Light",
            Self::LocalLights => "LocalLights",
            Self::Bank1Water => "Bank1Water",
            Self::Composite => "BGComposite",
            Self::GlareCapture => "GlareCapture",
            Self::Ssr => "SSR",
            Self::WaterCaustics => "WaterCaustics",
            Self::WaterHdrCopy => "WaterHdrCopy",
            Self::WaterSurface => "WaterSurf+DepthCopy",
            Self::Fog => "Fog",
            Self::Transparent => "Transparent",
            Self::Lightshaft => "Lightshaft",
            Self::VfxForward => "VFX",
            Self::PostPreTonemap => "PostPreTonemap",
            Self::PostTonemap => "PostTonemap",
            Self::ToneAdjust => "ToneAdjust+PrevZ",
        }
    }
}

struct ActiveSpan {
    pass: ProfilePass,
    slot: usize,
    cpu_start: Instant,
    uploads_start: u64,
}

/// Per-pass sample series accumulated across resolved frames.
struct PassSeries {
    gpu_ms: Vec<f64>,
    cpu_ms: Vec<f64>,
    uploads: Vec<f64>,
    ps_invocations: Vec<f64>,
}

impl PassSeries {
    const fn new() -> Self {
        Self {
            gpu_ms: Vec::new(),
            cpu_ms: Vec::new(),
            uploads: Vec::new(),
            ps_invocations: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.gpu_ms.clear();
        self.cpu_ms.clear();
        self.uploads.clear();
        self.ps_invocations.clear();
    }
}

/// Query objects owned by one profiler slot: start/end timestamps + pipeline statistics.
struct SlotQueries {
    ts_start: ID3D11Query,
    ts_end: ID3D11Query,
    stats: ID3D11Query,
}

pub(super) struct PassProfiler {
    disjoint: ID3D11Query,
    frame_start: ID3D11Query,
    frame_end: ID3D11Query,
    slots: Vec<SlotQueries>,
    frame_open: bool,
    pending_resolve: bool,
    next_slot: usize,
    active_span: Option<ActiveSpan>,
    frame_cpu_start: Option<Instant>,
    frame_uploads_start: u64,
    frame_cpu_total_ms: f64,
    frame_uploads_total: u64,
    frame_cpu_ms: [f64; ProfilePass::COUNT],
    frame_uploads: [u64; ProfilePass::COUNT],
    frame_records: Vec<(ProfilePass, usize)>,
    gpu_total_samples: Vec<f64>,
    cpu_total_samples: Vec<f64>,
    upload_total_samples: Vec<f64>,
    passes: [PassSeries; ProfilePass::COUNT],
    disjoint_frames: usize,
    frame_substage_start: [u64; VfxCpuStage::COUNT],
    frame_substage_ms: [f64; VfxCpuStage::COUNT],
    substage_samples: Vec<[f64; VfxCpuStage::COUNT]>,
    frame_lights: Option<LocalLightPathStats>,
    light_samples: Vec<LocalLightPathStats>,
}

fn create_query(
    device: &ID3D11Device,
    kind: windows::Win32::Graphics::Direct3D11::D3D11_QUERY,
) -> Result<ID3D11Query> {
    let mut query = None;
    let desc = D3D11_QUERY_DESC {
        Query: kind,
        MiscFlags: 0,
    };
    // SAFETY: `desc` is initialized and `query` points to live local COM out-storage.
    unsafe {
        device.CreateQuery(&desc, Some(&mut query))?;
    }
    query.context("CreateQuery returned null")
}

impl PassProfiler {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let disjoint = create_query(device, D3D11_QUERY_TIMESTAMP_DISJOINT)?;
        let frame_start = create_query(device, D3D11_QUERY_TIMESTAMP)?;
        let frame_end = create_query(device, D3D11_QUERY_TIMESTAMP)?;
        let mut slots = Vec::with_capacity(MAX_TIMESTAMP_SLOTS);
        for _ in 0..MAX_TIMESTAMP_SLOTS {
            slots.push(SlotQueries {
                ts_start: create_query(device, D3D11_QUERY_TIMESTAMP)?,
                ts_end: create_query(device, D3D11_QUERY_TIMESTAMP)?,
                stats: create_query(device, D3D11_QUERY_PIPELINE_STATISTICS)?,
            });
        }
        Ok(Self {
            disjoint,
            frame_start,
            frame_end,
            slots,
            frame_open: false,
            pending_resolve: false,
            next_slot: 0,
            active_span: None,
            frame_cpu_start: None,
            frame_uploads_start: 0,
            frame_cpu_total_ms: 0.0,
            frame_uploads_total: 0,
            frame_cpu_ms: [0.0; ProfilePass::COUNT],
            frame_uploads: [0; ProfilePass::COUNT],
            frame_records: Vec::with_capacity(MAX_TIMESTAMP_SLOTS),
            gpu_total_samples: Vec::new(),
            cpu_total_samples: Vec::new(),
            upload_total_samples: Vec::new(),
            passes: std::array::from_fn(|_| PassSeries::new()),
            disjoint_frames: 0,
            frame_substage_start: [0; VfxCpuStage::COUNT],
            frame_substage_ms: [0.0; VfxCpuStage::COUNT],
            substage_samples: Vec::new(),
            frame_lights: None,
            light_samples: Vec::new(),
        })
    }

    pub(super) fn reset_stats(&mut self) {
        self.gpu_total_samples.clear();
        self.cpu_total_samples.clear();
        self.upload_total_samples.clear();
        for series in &mut self.passes {
            series.clear();
        }
        self.substage_samples.clear();
        self.light_samples.clear();
        self.disjoint_frames = 0;
    }

    /// Records the main-bank local-light path breakdown for the open frame.
    pub(super) fn note_local_lights(&mut self, stats: LocalLightPathStats) {
        if self.frame_open {
            self.frame_lights = Some(stats);
        }
    }

    /// Whether a frame is being recorded (callers skip detail work otherwise).
    pub(super) fn is_recording(&self) -> bool {
        self.frame_open
    }

    pub(super) fn begin_frame(&mut self, ctx: &ID3D11DeviceContext) {
        self.frame_records.clear();
        self.frame_cpu_ms.fill(0.0);
        self.frame_uploads.fill(0);
        self.next_slot = 0;
        self.active_span = None;
        self.pending_resolve = false;
        self.frame_open = true;
        self.frame_cpu_start = Some(Instant::now());
        self.frame_uploads_start = dynamic_upload_count();
        self.frame_substage_start = vfx_cpu_stage_snapshot();
        self.frame_lights = None;
        // SAFETY: `disjoint` and `frame_start` are retained queries created on `ctx`'s device.
        unsafe {
            ctx.Begin(&self.disjoint);
            ctx.End(&self.frame_start);
        }
    }

    pub(super) fn begin_pass(&mut self, ctx: &ID3D11DeviceContext, pass: ProfilePass) {
        if !self.frame_open || self.active_span.is_some() || self.next_slot >= self.slots.len() {
            return;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        // SAFETY: Slot queries are live TIMESTAMP/PIPELINE_STATISTICS queries created on `ctx`'s
        // device; the statistics query is not active because spans never overlap.
        unsafe {
            ctx.End(&self.slots[slot].ts_start);
            ctx.Begin(&self.slots[slot].stats);
        }
        self.active_span = Some(ActiveSpan {
            pass,
            slot,
            cpu_start: Instant::now(),
            uploads_start: dynamic_upload_count(),
        });
    }

    pub(super) fn end_pass(&mut self, ctx: &ID3D11DeviceContext, pass: ProfilePass) {
        let Some(span) = self.active_span.take() else {
            return;
        };
        if span.pass != pass {
            self.active_span = Some(span);
            return;
        }
        self.close_span(ctx, &span);
    }

    fn close_span(&mut self, ctx: &ID3D11DeviceContext, span: &ActiveSpan) {
        // SAFETY: The span's statistics query was begun in `begin_pass` on this context; the end
        // timestamp is a live TIMESTAMP query created on the same device.
        unsafe {
            ctx.End(&self.slots[span.slot].stats);
            ctx.End(&self.slots[span.slot].ts_end);
        }
        let idx = span.pass as usize;
        self.frame_cpu_ms[idx] += span.cpu_start.elapsed().as_secs_f64() * 1000.0;
        self.frame_uploads[idx] += dynamic_upload_count().saturating_sub(span.uploads_start);
        self.frame_records.push((span.pass, span.slot));
    }

    pub(super) fn end_frame(&mut self, ctx: &ID3D11DeviceContext) {
        if !self.frame_open {
            return;
        }
        if let Some(span) = self.active_span.take() {
            self.close_span(ctx, &span);
        }
        self.frame_cpu_total_ms = self
            .frame_cpu_start
            .take()
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        self.frame_uploads_total = dynamic_upload_count().saturating_sub(self.frame_uploads_start);
        self.frame_substage_ms =
            detail::substage_delta_ms(&self.frame_substage_start, &vfx_cpu_stage_snapshot());
        // SAFETY: `frame_end` and `disjoint` match the active `begin_frame` scope on `ctx`.
        unsafe {
            ctx.End(&self.frame_end);
            ctx.End(&self.disjoint);
        }
        self.frame_open = false;
        self.pending_resolve = true;
    }

    pub(super) fn abort_frame(&mut self, ctx: &ID3D11DeviceContext) {
        if !self.frame_open {
            return;
        }
        let open_stats = self.active_span.take().map(|s| s.slot);
        self.frame_cpu_start = None;
        // SAFETY: Closing the open statistics query (if any) and `disjoint` leaves the immediate
        // context without an active query after errors.
        unsafe {
            if let Some(slot) = open_stats {
                ctx.End(&self.slots[slot].stats);
            }
            ctx.End(&self.disjoint);
        }
        self.frame_open = false;
        self.pending_resolve = false;
    }

    pub(super) fn resolve_frame(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
    ) -> Result<()> {
        if !self.pending_resolve {
            return Ok(());
        }
        self.pending_resolve = false;
        self.cpu_total_samples.push(self.frame_cpu_total_ms);
        self.upload_total_samples
            .push(self.frame_uploads_total as f64);
        self.substage_samples.push(self.frame_substage_ms);
        if let Some(lights) = self.frame_lights.take() {
            self.light_samples.push(lights);
        }
        for pass in ProfilePass::ALL {
            let idx = pass as usize;
            self.passes[idx].cpu_ms.push(self.frame_cpu_ms[idx]);
            self.passes[idx]
                .uploads
                .push(self.frame_uploads[idx] as f64);
        }

        let disjoint: D3D11_QUERY_DATA_TIMESTAMP_DISJOINT =
            read_query_data(device, ctx, &self.disjoint)?;
        if disjoint.Disjoint.as_bool() || disjoint.Frequency == 0 {
            self.disjoint_frames += 1;
            return Ok(());
        }
        let start_tick: u64 = read_query_data(device, ctx, &self.frame_start)?;
        let end_tick: u64 = read_query_data(device, ctx, &self.frame_end)?;
        let freq = disjoint.Frequency;

        let mut pass_gpu_ms = [0.0f64; ProfilePass::COUNT];
        let mut pass_ps = [0.0f64; ProfilePass::COUNT];
        for &(pass, slot) in &self.frame_records {
            let q = &self.slots[slot];
            let t0: u64 = read_query_data(device, ctx, &q.ts_start)?;
            let t1: u64 = read_query_data(device, ctx, &q.ts_end)?;
            let stats: D3D11_QUERY_DATA_PIPELINE_STATISTICS =
                read_query_data(device, ctx, &q.stats)?;
            pass_gpu_ms[pass as usize] += ticks_to_ms(t0, t1, freq);
            pass_ps[pass as usize] += stats.PSInvocations as f64;
        }

        self.gpu_total_samples
            .push(ticks_to_ms(start_tick, end_tick, freq));
        for pass in ProfilePass::ALL {
            let idx = pass as usize;
            self.passes[idx].gpu_ms.push(pass_gpu_ms[idx]);
            self.passes[idx].ps_invocations.push(pass_ps[idx]);
        }
        Ok(())
    }

    pub(super) fn print_report(&self, width: u32, height: u32) {
        let gpu_frames = self.gpu_total_samples.len();
        let cpu_frames = self.cpu_total_samples.len();
        if cpu_frames == 0 {
            return;
        }
        let (gpu_mean, gpu_p95) = summarize_samples(&self.gpu_total_samples);
        let (cpu_mean, cpu_p95) = summarize_samples(&self.cpu_total_samples);
        let (uploads_mean, _) = summarize_samples(&self.upload_total_samples);

        println!(
            "[profile-passes] {width}x{height} | gpu_frames={gpu_frames} (disjoint={}) cpu_frames={cpu_frames}",
            self.disjoint_frames
        );
        println!(
            "  {:<22} {:>10} {:>10} {:>7} {:>10} {:>10} {:>8} {:>7}",
            "Pass", "GPU mean", "GPU p95", "GPU %", "CPU mean", "CPU p95", "Uploads", "PS/px"
        );
        let denom = gpu_mean.max(1e-6);
        let mut gpu_sum = 0.0;
        for pass in ProfilePass::ALL {
            let row = PassRow::summarize(&self.passes[pass as usize], width, height);
            gpu_sum += row.gpu_mean;
            if row.is_idle() {
                continue;
            }
            println!(
                "  {:<22} {:>8.3}ms {:>8.3}ms {:>6.1}% {:>8.3}ms {:>8.3}ms {:>8.1} {:>7.2}",
                pass.label(),
                row.gpu_mean,
                row.gpu_p95,
                row.gpu_mean * 100.0 / denom,
                row.cpu_mean,
                row.cpu_p95,
                row.uploads_mean,
                row.ps_per_px,
            );
        }
        let unaccounted = (gpu_mean - gpu_sum).max(0.0);
        println!("  {}", "-".repeat(92));
        println!(
            "  {:<22} {:>8.3}ms {:>10} {:>6.1}%",
            "GPU Pass Sum",
            gpu_sum,
            "-",
            gpu_sum * 100.0 / denom
        );
        println!(
            "  {:<22} {:>8.3}ms {:>10} {:>6.1}%",
            "GPU Unaccounted",
            unaccounted,
            "-",
            unaccounted * 100.0 / denom
        );
        println!(
            "  {:<22} {:>8.3}ms {:>8.3}ms {:>6.1}% {:>8.3}ms {:>8.3}ms {:>8.1}",
            "Frame Total", gpu_mean, gpu_p95, 100.0, cpu_mean, cpu_p95, uploads_mean,
        );
        self.print_detail_lines(width, height);
    }

    fn print_detail_lines(&self, width: u32, height: u32) {
        if !self.light_samples.is_empty() {
            let lights = LocalLightPathStats::mean(&self.light_samples);
            println!("  {}", lights.report_line(width, height));
        }
        if !self.substage_samples.is_empty() {
            let n = self.substage_samples.len() as f64;
            let parts: Vec<String> = VfxCpuStage::ALL
                .iter()
                .map(|stage| {
                    let mean = self
                        .substage_samples
                        .iter()
                        .map(|s| s[*stage as usize])
                        .sum::<f64>()
                        / n;
                    format!("{}={mean:.3}ms", stage.label())
                })
                .collect();
            println!("  VFX native CPU/frame: {}", parts.join(" "));
        }
    }
}

/// Summarized statistics of one pass for the report table.
struct PassRow {
    gpu_mean: f64,
    gpu_p95: f64,
    cpu_mean: f64,
    cpu_p95: f64,
    uploads_mean: f64,
    ps_per_px: f64,
}

impl PassRow {
    fn summarize(series: &PassSeries, width: u32, height: u32) -> Self {
        let (gpu_mean, gpu_p95) = summarize_samples(&series.gpu_ms);
        let (cpu_mean, cpu_p95) = summarize_samples(&series.cpu_ms);
        let (uploads_mean, _) = summarize_samples(&series.uploads);
        let (ps_mean, _) = summarize_samples(&series.ps_invocations);
        Self {
            gpu_mean,
            gpu_p95,
            cpu_mean,
            cpu_p95,
            uploads_mean,
            ps_per_px: invocations_per_pixel(ps_mean, width, height),
        }
    }

    fn is_idle(&self) -> bool {
        self.gpu_mean < 0.0005 && self.cpu_mean < 0.0005 && self.uploads_mean < 0.05
    }
}

fn ticks_to_ms(start: u64, end: u64, frequency: u64) -> f64 {
    if frequency == 0 {
        return 0.0;
    }
    end.saturating_sub(start) as f64 * 1000.0 / frequency as f64
}

/// Pixel-shader invocations normalized by the back-buffer pixel count (≈ full-res overdraw).
fn invocations_per_pixel(invocations: f64, width: u32, height: u32) -> f64 {
    let pixels = f64::from(width) * f64::from(height);
    if pixels <= 0.0 {
        return 0.0;
    }
    invocations / pixels
}

fn summarize_samples(samples: &[f64]) -> (f64, f64) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    let p95_idx = ((sorted.len() as f64) * 0.95).ceil() as usize;
    let p95 = sorted[p95_idx.min(sorted.len()).saturating_sub(1)];
    (mean, p95)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_to_ms_handles_wrap_and_zero_frequency() {
        assert_eq!(ticks_to_ms(100, 200, 0), 0.0);
        assert_eq!(ticks_to_ms(200, 100, 1_000_000), 0.0);
        assert!((ticks_to_ms(1_000, 2_500, 1_000_000) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn summarize_samples_computes_mean_and_p95() {
        assert_eq!(summarize_samples(&[]), (0.0, 0.0));
        let data: Vec<f64> = (1..=20).map(|v| v as f64).collect();
        let (mean, p95) = summarize_samples(&data);
        assert!((mean - 10.5).abs() < 1e-9);
        assert!((p95 - 19.0).abs() < 1e-9);
    }

    #[test]
    fn invocations_per_pixel_normalizes_and_guards_zero_area() {
        assert_eq!(invocations_per_pixel(1_000.0, 0, 720), 0.0);
        assert!((invocations_per_pixel(1920.0 * 1080.0 * 2.5, 1920, 1080) - 2.5).abs() < 1e-9);
    }

    #[test]
    fn pass_labels_are_unique_and_cover_all_passes() {
        let mut labels: Vec<&str> = ProfilePass::ALL.iter().map(|p| p.label()).collect();
        assert_eq!(labels.len(), ProfilePass::COUNT);
        for (i, pass) in ProfilePass::ALL.iter().enumerate() {
            assert_eq!(*pass as usize, i);
        }
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), ProfilePass::COUNT);
    }

    #[test]
    fn local_light_path_stats_record_and_mean() {
        let mut a = LocalLightPathStats::default();
        a.record(LocalLightPath::Quad, 100.0);
        a.record(LocalLightPath::Quad, 50.0);
        a.record(LocalLightPath::SphereBack, 30.0);
        a.record(LocalLightPath::Cone, 10.0);
        assert!((a.total() - 4.0).abs() < 1e-9);
        assert!((a.quad_scissor_px - 150.0).abs() < 1e-9);
        assert!((a.volume_scissor_px - 40.0).abs() < 1e-9);
        let mean = LocalLightPathStats::mean(&[a, LocalLightPathStats::default()]);
        assert!((mean.quad - 1.0).abs() < 1e-9);
        assert!((mean.quad_scissor_px - 75.0).abs() < 1e-9);
        assert_eq!(
            LocalLightPathStats::mean(&[]),
            LocalLightPathStats::default()
        );
        assert!(a.report_line(10, 10).contains("quad=1.50"));
    }

    #[test]
    fn substage_delta_converts_ns_and_saturates() {
        let start = [1_000_000, 5_000_000, 0];
        let end = [3_500_000, 4_000_000, 250_000];
        let ms = detail::substage_delta_ms(&start, &end);
        assert!((ms[0] - 2.5).abs() < 1e-9);
        assert_eq!(ms[1], 0.0);
        assert!((ms[2] - 0.25).abs() < 1e-9);
    }

    #[test]
    fn shpk_stats_track_totals_and_slowest_file() {
        let mut stats = ShpkLoadStats::default();
        stats.record("a.shpk", 1024, 2.0, 1.0);
        stats.record("b.shpk", 4096, 1.0, 6.0);
        stats.record("c.shpk", 512, 0.5, 0.5);
        assert_eq!(stats.files, 3);
        assert_eq!(stats.bytes, 5632);
        assert!((stats.read_thread_ms - 3.5).abs() < 1e-9);
        assert!((stats.parse_thread_ms - 7.5).abs() < 1e-9);
        assert!((stats.slowest_ms - 7.0).abs() < 1e-9);
        assert_eq!(stats.slowest_bytes, 4096);
        assert_eq!(stats.slowest_path.as_deref(), Some("b.shpk"));
        assert!(stats.report_line().contains("b.shpk"));
    }

    #[test]
    fn load_report_accounts_characters_and_residual() {
        let profile = LoadProfile {
            batches_ms: 10.0,
            batches: BatchLoadBreakdown {
                models_ms: 4.0,
                compile_ms: 6.0,
                ..BatchLoadBreakdown::default()
            },
            gpu_init_total_ms: 100.0,
            characters_init_ms: 30.0,
            ..LoadProfile::default()
        };
        let rows = profile.report_rows(2.0, 20.0, 160.0);
        let last = rows.last().copied().expect("rows");
        assert_eq!(last.label, "unaccounted");
        assert!((last.ms - 8.0).abs() < 1e-9);
        assert!((profile.batches.sum_ms() - 10.0).abs() < 1e-9);
        let nested: f64 = rows.iter().filter(|r| r.nested).map(|r| r.ms).sum();
        assert!((nested - profile.batches_ms).abs() < 1e-9);
        assert!(
            rows.iter()
                .any(|r| r.label.starts_with("characters_init") && !r.nested)
        );
    }

    #[test]
    fn load_report_accounts_device_join_and_prefetch_wait() {
        let profile = LoadProfile {
            device_join_ms: 50.0,
            device_create_ms: Some(140.0),
            batches_ms: 30.0,
            batches: BatchLoadBreakdown {
                group_ms: 10.0,
                prefetch_wait_ms: 20.0,
                ..BatchLoadBreakdown::default()
            },
            gpu_init_total_ms: 100.0,
            ..LoadProfile::default()
        };
        let rows = profile.report_rows(2.0, 20.0, 180.0);
        // The join wait is a top-level stage; the off-thread creation time is not added.
        let last = rows.last().copied().expect("rows");
        assert_eq!(last.label, "unaccounted");
        assert!((last.ms - 8.0).abs() < 1e-9);
        assert!(rows.iter().any(|r| r.label.starts_with("device_join")
            && !r.nested
            && (r.ms - 50.0).abs() < 1e-9));
        // The prefetch wait closes the gap between the batch total and its sub-stages.
        let nested: f64 = rows.iter().filter(|r| r.nested).map(|r| r.ms).sum();
        assert!((nested - profile.batches_ms).abs() < 1e-9);
    }
}
